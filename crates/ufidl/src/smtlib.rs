//! Incremental SMT-LIB2 (`QF_UFLIA`) session driver.
//!
//! Supports `set-logic`, `set-option`, `set-info`, `declare-sort` (arity 0),
//! `declare-const`, `declare-fun`, `define-fun`, `assert`, `push`, `pop`,
//! `check-sat`, `get-model`, and `exit`, with the `:global-declarations`
//! option. Scripts are read by [`reader::Reader`] and lowered iteratively by
//! the `lower` module; names resolve through the session's `symbols`
//! table.

use crate::cdcl::{
    check_vc_cdcl_portfolio, check_vc_cdcl_race, check_vc_cdcl_wide, check_vc_cdcl_with,
    CdclOptions, RaceReport, WideError,
};
use crate::contract::{
    Atom, CheckResult, CheckStats, Formula, FormulaSize, ModelCertificate, RefinementVc, TermDef,
    UfidlError, UnsatProof,
};
use crate::solver::SolveLimits;
use crate::verify::{verify_result_by, Verdict};
use census::Census;
pub use finite::FiniteRefusal;
use lower::{is_reserved, LinearExpr, Lowering, Sort, TemplateKey, Value};
use reader::{NodeKind, Reader, NONE};
pub use refusal::{Refusal, SmtError};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::time::Instant;
use symbols::{Meaning, Symbols, Templates};

mod census;
mod distinct;
mod finite;
mod lower;
mod plan;
mod wide;
// Public for the reader benchmark example only; not a stable interface.
#[doc(hidden)]
pub mod reader;
mod refusal;
mod symbols;
mod tabled;

/// An incremental SMT-LIB2 session over `QF_UFLIA`.
///
/// Declarations, definitions and assertions persist across
/// [`SmtSession::run_script`] calls and are scoped by `push` and `pop`.
pub struct SmtSession {
    terms: Vec<TermDef>,
    /// Interned applications by function symbol and argument terms.
    app_ids: BTreeMap<(u32, Vec<u32>), u32>,
    /// Integer `ite` terms by condition literal and branch forms. Their
    /// definitions outlive `pop`, so a term stays valid in every scope.
    ite_ids: HashMap<(Formula, LinearExpr, LinearExpr), u32>,
    /// A result depends only on its template, argument values and global
    /// symbol meanings: the barrier hides caller bindings. Declarations add
    /// meanings and redeclaration is refused, so only a symbol-restoring
    /// `pop` changes one and clears the table. `Templates::macros` is
    /// append-only: indices are never reused, even after redefinition.
    /// Compound Boolean results become proxies immediately, except an `and`
    /// with a literal false item becomes `False`. Failed commands keep pending
    /// proxy definitions, like `ite` definitions, so cached proxies stay defined.
    template_values: HashMap<TemplateKey, (Value, u32)>,
    wide: wide::Wide,
    syms: Symbols,
    templates: Templates,
    /// Definitions of the fresh terms lowering introduces. Each defines a new
    /// term from existing ones, so it is satisfiable whatever the rest of the
    /// script asserts and stays asserted after `pop`.
    definitions: Vec<Formula>,
    assertions: Vec<Formula>,
    last_model: Option<ModelCertificate>,
    /// What lowering has seen of the assertions in scope.
    census: Census,
    options: SmtOptions,
    /// The number of `check-sat` commands run so far.
    checks: u64,
}

/// How a session decides each `check-sat`, fixed when it is made.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct SmtOptions {
    /// The limits each check is solved within; the formulas of each check
    /// are charged to their memory budget first.
    pub limits: SolveLimits,
    /// When the search runs congruence closure, and the seed of its
    /// decision order. The congruence modes give the same answers by
    /// different search paths; two seeds never give different answers, but
    /// one can reach a limit and answer `unknown` where another answers.
    pub search: CdclOptions,
    /// Whether each check is decided by [`check_vc_cdcl_race`] instead of
    /// one search; off by default. Each of a race's two searches gets half
    /// the memory budget and its own decision and pivot limits.
    pub race: bool,
    /// Whether each answer's certificate is checked before it is reported;
    /// on by default. Turning it off reports unchecked answers and is meant
    /// only for timing the solver alone.
    pub checking: bool,
    /// Whether each check reads the clock for [`SmtCheck::times`]; off by
    /// default, because browser WebAssembly has no clock.
    pub timing: bool,
    /// Whether each check takes its search settings from the class the
    /// census assigns its assertions; on by default. A class sets only how
    /// the search runs, never what it answers. Off, every check runs with
    /// `search` and `race` as given.
    pub routing: bool,
    /// Whether lowering shares template applications and integer `ite`
    /// terms and folds comparisons whose sides differ by a constant; on
    /// by default. Off, lowering builds each application, `ite` and
    /// comparison as written.
    pub simplify: bool,
    /// Whether `search.congruence` is the caller's choice for every check,
    /// so that no class changes it; off by default.
    pub pinned_congruence: bool,
    /// Whether a class may run a check on a second thread; off by default.
    /// [`SmtOptions::race`] runs two threads whatever this says.
    pub parallel: bool,
}

impl Default for SmtOptions {
    fn default() -> Self {
        Self::new(SolveLimits::default())
    }
}

impl SmtOptions {
    /// The default options with `limits`.
    pub fn new(limits: SolveLimits) -> Self {
        Self {
            limits,
            search: CdclOptions::default(),
            race: false,
            checking: true,
            timing: false,
            routing: true,
            simplify: true,
            pinned_congruence: false,
            parallel: false,
        }
    }
}

/// An answer `check-sat` prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtAnswer {
    /// The assertions have a model, whose certificate was checked unless
    /// checking is off.
    Sat,
    /// The assertions have no model, by a refutation checked the same way.
    Unsat,
    /// The solver reached a limit, or the certificate check ran out of
    /// time before it decided.
    Unknown,
}

impl SmtAnswer {
    /// The answer as SMT-LIB2 prints it.
    pub fn as_str(self) -> &'static str {
        match self {
            SmtAnswer::Sat => "sat",
            SmtAnswer::Unsat => "unsat",
            SmtAnswer::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for SmtAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What one `check-sat` did, given to the caller of
/// [`SmtSession::run_script_with`] once the check is over, after its
/// certificate was checked.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct SmtCheck<'a> {
    /// The check's position among the session's checks, from zero.
    pub index: u64,
    /// The check as the solver received it. A CDCL(T) refutation in
    /// [`SmtCheck::result`] numbers its literals by this input's clause
    /// encoding, so reading the proof needs it.
    pub vc: &'a RefinementVc,
    /// The answer printed, or why the check was refused.
    pub answer: Result<SmtAnswer, &'a Refusal>,
    /// The solver's result, with its certificate and statistics; `None`
    /// when the check was refused before the solver answered. Present for
    /// an answer whose certificate was rejected, and for one reported as
    /// `unknown` because its check ran out of time.
    pub result: Option<&'a CheckResult>,
    /// What the race did, whenever the check was a race whose searches
    /// ran, including when the answer's certificate was then rejected.
    /// Whether to report a race behind a rejected answer is the caller's
    /// choice.
    pub race: Option<RaceReport>,
    /// Zero unless [`SmtOptions::timing`] is on.
    pub times: SmtTimes,
    /// The class the census assigned the check's assertions.
    pub plan: SmtPlan,
}

/// The class the census assigned a check's assertions, and the signature it
/// was chosen from. A diagnostic, not a stable interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmtPlan {
    /// What the class recognizes.
    pub class: &'static str,
    /// The census signature, one bit per structural trait.
    pub signature: u16,
    /// Whether the class's settings were applied ([`SmtOptions::routing`]).
    pub applied: bool,
    /// How the check's route decided it.
    pub outcome: SmtRouteOutcome,
}

/// How a check's route decided it. A diagnostic, not a stable interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtRouteOutcome {
    /// The CDCL(T) search.
    Search,
    /// Refuted at lowering: a top-level conjunct is the constant false.
    Refuted,
    /// A kernel decided the check.
    Kernel(SmtKernel),
    /// A kernel refused the check, and the search decided it.
    Refused(SmtKernelRefusal),
    /// The check's formulas did not fit the memory budget, so the search
    /// or kernel that would have decided it did not run.
    OverBudget,
}

/// A kernel a class's checks are routed to. A diagnostic, not a stable
/// interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtKernel {
    /// Enumeration of finite domains through function tables.
    Tabled,
    /// Search over variable intervals and function table cells.
    Distinct,
}

/// Why a kernel left a check to the search. A diagnostic, not a stable
/// interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtKernelRefusal {
    Tabled(FiniteRefusal),
    Distinct(FiniteRefusal),
}

impl SmtKernel {
    pub fn as_str(self) -> &'static str {
        match self {
            SmtKernel::Tabled => "tabled",
            SmtKernel::Distinct => "distinct",
        }
    }
}

impl SmtKernelRefusal {
    /// The kernel that refused.
    pub fn kernel(self) -> SmtKernel {
        match self {
            SmtKernelRefusal::Tabled(_) => SmtKernel::Tabled,
            SmtKernelRefusal::Distinct(_) => SmtKernel::Distinct,
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            SmtKernelRefusal::Tabled(r) | SmtKernelRefusal::Distinct(r) => r.as_str(),
        }
    }
}

impl std::fmt::Display for SmtRouteOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SmtRouteOutcome::Search => f.write_str("search"),
            SmtRouteOutcome::Refuted => f.write_str("refuted"),
            SmtRouteOutcome::OverBudget => f.write_str("over-budget"),
            SmtRouteOutcome::Kernel(k) => write!(f, "kernel:{}", k.as_str()),
            SmtRouteOutcome::Refused(r) => {
                write!(f, "refused:{}:{}", r.kernel().as_str(), r.reason())
            }
        }
    }
}

/// Nanoseconds spent in `check-sat`: building the check and solving it, and
/// independently checking the answer's certificate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmtTimes {
    pub solve_ns: u64,
    pub check_ns: u64,
}

/// The answer `check-sat` reports for the solver's outcome `res`, with the
/// result kept for the check's record. `verify` checks the certificate of
/// a `sat` or `unsat` answer, or returns `None` when certificates are not
/// checked.
fn settle(
    res: Result<CheckResult, Refusal>,
    verify: impl FnOnce(&CheckResult) -> Option<Result<Verdict, UfidlError>>,
) -> (Result<SmtAnswer, Refusal>, Option<CheckResult>) {
    let res = match res {
        Ok(res) => res,
        Err(e) => return (Err(e), None),
    };
    let answer = match res {
        // `assertions => False` is valid, so `assertions` is UNSAT.
        CheckResult::Valid { .. } => SmtAnswer::Unsat,
        CheckResult::Invalid { .. } => SmtAnswer::Sat,
        CheckResult::BudgetExceeded { .. } => return (Ok(SmtAnswer::Unknown), Some(res)),
    };
    let answer = match verify(&res) {
        None | Some(Ok(Verdict::Verified)) => Ok(answer),
        // An answer whose check ran out of time is not reported.
        Some(Ok(Verdict::DeadlinePassed)) => Ok(SmtAnswer::Unknown),
        Some(Err(e)) => Err(Refusal::CertificateRejected(e)),
    };
    (answer, Some(res))
}

fn elapsed_ns(start: Option<Instant>) -> u64 {
    start.map_or(0, |s| {
        u64::try_from(s.elapsed().as_nanos()).unwrap_or(u64::MAX)
    })
}

/// Bytes one formula node holds in a boxed tree, rounded up for the vector
/// slack of `And` and `Or` items.
const NODE_BYTES: usize = 2 * std::mem::size_of::<Formula>();
/// Bytes the clause conversion adds per formula node: its atom stored and
/// indexed, or its Tseitin definition clauses, and watch lists.
const CLAUSE_BYTES_PER_NODE: usize =
    2 * std::mem::size_of::<Atom>() + 4 * std::mem::size_of::<Vec<u32>>() + 64;
/// Bytes of one `LinearLe` term entry.
const ENTRY_BYTES: usize = std::mem::size_of::<(u32, i64)>();

/// Estimated bytes a `check-sat` with `searches` searches holds for its
/// formulas: the session's assertions and the checked copy, each a tree
/// with its linear entries, and both copies of the terms, held once; and
/// for each search its own negation normal form, another such tree, and
/// its clause conversion, whose atoms keep two more copies of the entries.
fn formula_bytes(size: FormulaSize, n_terms: usize, searches: usize) -> u64 {
    let tree = size.nodes * NODE_BYTES + size.linear_entries * ENTRY_BYTES;
    let clauses = size.nodes * CLAUSE_BYTES_PER_NODE + 2 * size.linear_entries * ENTRY_BYTES;
    let terms = 2 * n_terms * std::mem::size_of::<TermDef>();
    (2 * tree + terms + searches * (tree + clauses)) as u64
}

impl Default for SmtSession {
    fn default() -> Self {
        Self::new(SmtOptions::default())
    }
}

/// What the search of one `check-sat` did, for comparing two builds or
/// strategies on the same input: equal work with an equal fingerprint means
/// the searches took the same path to the same certificate. A diagnostic,
/// not a stable interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmtWork {
    pub stats: CheckStats,
    /// Theory lemmas and learned clauses of an `unsat` proof: its theory
    /// and Boolean conflicts. Zero for other answers.
    pub lemmas: u64,
    pub learned_clauses: u64,
    /// Hash of the answer with its model or proof, without `stats`. It
    /// comes from the standard library's default hasher, whose algorithm
    /// may change between compiler releases, so it compares only builds
    /// made by one release.
    pub fingerprint: u64,
}

impl SmtWork {
    /// The work of the search that returned `res`. It hashes the whole
    /// answer, so a caller records it outside any timing.
    pub fn of(res: &CheckResult) -> Self {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        let (lemmas, learned_clauses) = match res {
            CheckResult::Valid { proof, .. } => {
                (0u8, proof).hash(&mut hash);
                match proof {
                    UnsatProof::CdclTheory {
                        lemmas,
                        rup_clauses,
                        ..
                    } => (lemmas.len() as u64, rup_clauses.len() as u64),
                    _ => (0, 0),
                }
            }
            CheckResult::Invalid { model, .. } => {
                (1u8, model).hash(&mut hash);
                (0, 0)
            }
            CheckResult::BudgetExceeded { .. } => {
                2u8.hash(&mut hash);
                (0, 0)
            }
        };
        Self {
            stats: res.stats(),
            lemmas,
            learned_clauses,
            fingerprint: hash.finish(),
        }
    }
}

impl SmtSession {
    pub fn new(options: SmtOptions) -> Self {
        Self {
            terms: vec![TermDef::Zero],
            app_ids: BTreeMap::new(),
            ite_ids: HashMap::new(),
            template_values: HashMap::new(),
            wide: wide::Wide::default(),
            syms: Symbols::new(),
            templates: Templates::default(),
            definitions: Vec::new(),
            assertions: Vec::new(),
            last_model: None,
            census: Census::default(),
            options,
            checks: 0,
        }
    }

    /// Execute an SMT-LIB2 script and return all output lines (`sat`, `unsat`, `unknown`, model).
    pub fn run_script(&mut self, script: &str) -> Result<Vec<String>, SmtError> {
        self.run_script_with(script, &mut |_| {})
    }

    /// [`SmtSession::run_script`], calling `on_check` once for each
    /// `check-sat` with what it did, the refused one included.
    pub fn run_script_with(
        &mut self,
        script: &str,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<Vec<String>, SmtError> {
        let src = script.as_bytes();
        if src.len() >= symbols::POOL as usize {
            return Err(reader::ReadError {
                code: reader::ReadErrorCode::SourceTooLarge,
                offset: 0,
            }
            .into());
        }
        let mut rd = Reader::with_capacity(src.len());
        if let Err(e) = rd.read(src) {
            if e.code != reader::ReadErrorCode::SymbolCapacity {
                return Err(e.into());
            }
            // Mostly distinct short names: retry with the table sized for
            // the most spellings the input can hold.
            rd = Reader::with_capacities(src.len(), src.len() / 2 + 1);
            rd.read(src)?;
        }
        if self
            .options
            .limits
            .deadline
            .is_some_and(|d| std::time::Instant::now() >= d)
        {
            return Err(Refusal::Deadline.into());
        }
        let templates = std::mem::take(&mut self.templates);
        let mut low = Lowering::new(
            &rd,
            src,
            templates,
            self.options.limits.deadline,
            self.options.simplify,
        );
        let mut out = Vec::new();
        let res = self.run_commands(&rd, &mut low, &mut out, on_check);
        // A failed command may have defined fresh terms that the session
        // remembers, such as a shared `ite` term. Each definition only
        // defines a new term, so keeping them is sound and keeps every
        // remembered term defined.
        let pending = low.take_pending();
        self.definitions.extend(pending);
        self.templates = low.finish();
        match res {
            Ok(()) => Ok(out),
            Err(mut e) => {
                e.output = out;
                Err(e)
            }
        }
    }

    fn run_commands(
        &mut self,
        rd: &Reader,
        low: &mut Lowering,
        out: &mut Vec<String>,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<(), SmtError> {
        let mut cmd_node = rd.first();
        while cmd_node != NONE {
            let id = cmd_node;
            cmd_node = rd.node(id).next;
            // A failed command leaves no trace in the census.
            let mark = self.census.mark();
            match self.command(rd, low, out, on_check, id) {
                Ok(go_on) => {
                    self.census.commit();
                    if !go_on {
                        break;
                    }
                }
                Err(e) => {
                    self.census.fail(mark);
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Run the command at node `id`; `false` when it is `exit`.
    fn command(
        &mut self,
        rd: &Reader,
        low: &mut Lowering,
        out: &mut Vec<String>,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
        id: u32,
    ) -> Result<bool, SmtError> {
        let node = rd.node(id);
        if rd.kind(id) != NodeKind::List {
            return Err(low.at(Refusal::Malformed("command"), id));
        }
        let args = low.children(node.data);
        let Some((&head, args)) = args.split_first() else {
            return Ok(true);
        };
        let cmd = low.symbol_text(head)?;
        match cmd {
            "set-logic" | "set-info" => {}
            "set-option" => {
                if let [key, value] = args {
                    if rd.kind(*key) == NodeKind::Keyword
                        && low.keyword_text(*key) == b":global-declarations"
                    {
                        let global = low.symbol_text(*value)? == "true";
                        self.syms.set_global(global);
                        self.census.set_global(global);
                    }
                }
            }
            "exit" => return Ok(false),
            "declare-sort" => {
                let [name, arity] = args else {
                    return Err(low.at(Refusal::Malformed("declare-sort"), id));
                };
                let text = low.symbol_text(*name)?;
                if low.numeral(*arity)? != 0 {
                    return Err(low.at(Refusal::UnsupportedSort(text.into()), id));
                }
                if is_reserved(text) {
                    return Err(low.at(Refusal::Redeclared(text.into()), *name));
                }
                let sym = low.symbol(&mut self.syms, *name)?;
                self.syms.declare_sort(sym).map_err(|r| low.at(r, *name))?;
                self.census.declare_sort();
            }
            "declare-const" => {
                let [name, sort] = args else {
                    return Err(low.at(Refusal::Malformed("declare-const"), id));
                };
                let sort = self.sort(low, *sort)?;
                self.declare_const(low, *name, sort)?;
            }
            "declare-fun" => {
                let [name, arg_sorts, sort] = args else {
                    return Err(low.at(Refusal::Malformed("declare-fun"), id));
                };
                let arg_sorts = low.list_children(*arg_sorts)?;
                for &s in &arg_sorts {
                    self.sort(low, s)?;
                }
                let sort = self.sort(low, *sort)?;
                if arg_sorts.is_empty() {
                    self.declare_const(low, *name, sort)?;
                } else {
                    let arity = arg_sorts.len() as u32;
                    let slot = self.census.next_slot();
                    self.declare(low, *name, Meaning::Func { arity, sort, slot })?;
                    self.census.declare_func(arity, sort);
                }
            }
            "define-fun" => {
                let [name, params, sort, body] = args else {
                    return Err(low.at(Refusal::Malformed("define-fun"), id));
                };
                let sort = self.sort(low, *sort)?;
                let params = low.list_children(*params)?;
                let meaning = if params.is_empty() {
                    let value = low.lower(self, *body)?;
                    if value.sort() != sort {
                        return Err(low.at(Refusal::SortMismatch("define-fun body"), id));
                    }
                    let value = low.share(self, value);
                    let pending = low.take_pending();
                    self.definitions.extend(pending);
                    Meaning::Def(value)
                } else {
                    let mut syms = Vec::with_capacity(params.len());
                    for p in params {
                        let [sym, psort] = low.list_children(p)?[..] else {
                            return Err(low.at(Refusal::Malformed("define-fun parameter"), p));
                        };
                        let psort = self.sort(low, psort)?;
                        syms.push((low.symbol(&mut self.syms, sym)?, psort));
                    }
                    let sym = low.symbol(&mut self.syms, *name)?;
                    Meaning::Macro(
                        low.define_macro(&mut self.syms, sym, syms, sort, *body)
                            .map_err(|e| SmtError {
                                offset: Some(rd.node(id).start),
                                ..e
                            })?,
                    )
                };
                self.declare(low, *name, meaning)?;
                self.census.declare_macro();
            }
            "assert" => {
                let [f] = args else {
                    return Err(low.at(Refusal::Malformed("assert"), id));
                };
                let Value::B(f) = low.lower(self, *f)? else {
                    return Err(low.at(Refusal::SortMismatch("assert"), id));
                };
                let pending = low.take_pending();
                self.definitions.extend(pending);
                self.census.assert(&f);
                self.assertions.push(f);
            }
            "push" | "pop" => {
                let count = match args {
                    [] => 1,
                    [n] => low.numeral(*n)? as u64,
                    _ => return Err(low.at(Refusal::Malformed("push or pop"), id)),
                };
                if cmd == "push" {
                    let len = self.assertions.len();
                    self.syms.push(count, len).map_err(|r| low.at(r, id))?;
                    self.census.push(count);
                } else {
                    let (len, restored) = self.syms.pop(count).map_err(|r| low.at(r, id))?;
                    if restored {
                        self.template_values.clear();
                    }
                    self.assertions.truncate(len);
                    self.census.pop(count);
                }
                self.last_model = None;
            }
            "check-sat" => {
                let answer = self.check_sat(on_check).map_err(|r| low.at(r, id))?;
                out.push(answer.as_str().into());
            }
            "get-model" => out.push(self.model().map_err(|r| low.at(r, id))?),
            other => {
                return Err(low.at(Refusal::UnsupportedCommand(other.into()), id));
            }
        }
        Ok(true)
    }

    /// The solve limits left after charging `bytes` of formulas to the
    /// governed memory budget, or a capacity error when they do not fit.
    fn limits_after(&self, bytes: u64, race: bool) -> Result<SolveLimits, UfidlError> {
        let limits = self.options.limits;
        let budget = limits.max_learned_bytes;
        let rest = budget.checked_sub(bytes).ok_or_else(|| {
            let whose = if race {
                "formulas, with a copy for each search of a race,"
            } else {
                "formulas"
            };
            UfidlError(format!(
                "{whose} need about {bytes} bytes, past the memory budget of {budget} bytes"
            ))
        })?;
        Ok(SolveLimits {
            max_learned_bytes: rest,
            ..limits
        })
    }

    /// Decide `vc` as `routed` says, with the race's report when it raced
    /// and how the route decided. A kernel that refuses leaves the check to
    /// the search with the class's settings.
    fn decide(
        &self,
        vc: &RefinementVc,
        routed: plan::Routed,
    ) -> (
        Result<CheckResult, UfidlError>,
        Option<RaceReport>,
        SmtRouteOutcome,
    ) {
        match routed.route {
            // A top-level conjunct is the constant false; the verifier
            // checks that it is.
            plan::Route::Refuted => (
                Ok(CheckResult::Valid {
                    proof: UnsatProof::DirectFalse,
                    stats: CheckStats::default(),
                }),
                None,
                SmtRouteOutcome::Refuted,
            ),
            plan::Route::Search => self.search(vc, routed, SmtRouteOutcome::Search),
            plan::Route::Tabled | plan::Route::Distinct => {
                // The kernel builds at most one normal form, as one search
                // does. Formulas past the budget stop the check before any
                // route runs, as they would stop the search.
                let (limits, size) = match self.limits(vc, 1) {
                    Ok(charged) => charged,
                    Err(e) => return (Err(e), None, SmtRouteOutcome::OverBudget),
                };
                let (kernel, decided) = match routed.route {
                    plan::Route::Tabled => (SmtKernel::Tabled, tabled::decide(vc, limits, size)),
                    _ => (SmtKernel::Distinct, distinct::decide(vc, limits, size)),
                };
                match decided {
                    Ok(res) => (Ok(res), None, SmtRouteOutcome::Kernel(kernel)),
                    Err(reason) => {
                        let refused = match kernel {
                            SmtKernel::Tabled => SmtKernelRefusal::Tabled(reason),
                            SmtKernel::Distinct => SmtKernelRefusal::Distinct(reason),
                        };
                        self.search(vc, routed, SmtRouteOutcome::Refused(refused))
                    }
                }
            }
        }
    }

    /// The solve limits left after charging the formulas of a check by
    /// `searches` searches, or a capacity error when they do not fit.
    /// The formulas' size is returned with them.
    fn limits(
        &self,
        vc: &RefinementVc,
        searches: usize,
    ) -> Result<(SolveLimits, FormulaSize), UfidlError> {
        let size = vc.validated_size()?;
        let limits =
            self.limits_after(formula_bytes(size, vc.terms.len(), searches), searches > 1)?;
        Ok((limits, size))
    }

    /// Decide `vc` by the search with `routed`'s settings, reporting
    /// `outcome`, or [`SmtRouteOutcome::OverBudget`] when the formulas do not
    /// fit the memory budget.
    fn search(
        &self,
        vc: &RefinementVc,
        routed: plan::Routed,
        outcome: SmtRouteOutcome,
    ) -> (
        Result<CheckResult, UfidlError>,
        Option<RaceReport>,
        SmtRouteOutcome,
    ) {
        // Each search of a race builds its own normal form and clauses.
        let limits = match self.limits(vc, if routed.race { 2 } else { 1 }) {
            Ok((limits, _)) => limits,
            Err(e) => return (Err(e), None, SmtRouteOutcome::OverBudget),
        };
        let (res, race) = match limits {
            // The portfolio's second search builds its normal form only at
            // its first turn and runs under the same learned-memory ceiling,
            // so it is charged there.
            limits if routed.portfolio => {
                match check_vc_cdcl_portfolio(vc, limits, routed.search) {
                    Ok((res, report)) => (Ok(res), Some(report)),
                    Err(e) => (Err(e), None),
                }
            }
            limits if !routed.race => (check_vc_cdcl_with(vc, limits, routed.search), None),
            limits => match check_vc_cdcl_race(vc, limits, routed.search) {
                Ok((res, report)) => (Ok(res), Some(report)),
                Err(e) => (Err(e), None),
            },
        };
        (res, race, outcome)
    }

    fn check_sat(&mut self, on_check: &mut dyn FnMut(&SmtCheck<'_>)) -> Result<SmtAnswer, Refusal> {
        let (index, options) = (self.checks, self.options);
        self.checks += 1;
        let start = options.timing.then(Instant::now);
        let vc = RefinementVc {
            terms: self.terms.clone(),
            assumptions: self
                .definitions
                .iter()
                .chain(&self.assertions)
                .cloned()
                .collect(),
            // Checking satisfiability of `assertions` is checking `assertions => False`.
            goal: Formula::False,
        };
        let mut sig = self.census.signature();
        if self.is_wide() {
            sig.0 |= census::bit::WIDE;
        }
        let class = plan::class(sig);
        let (res, race, outcome) = if self.is_wide() {
            let (res, outcome) = if options.race {
                (Err(Refusal::WideThreads), SmtRouteOutcome::Search)
            } else {
                match self.limits(&vc, 1) {
                    Ok((limits, _)) => (
                        check_vc_cdcl_wide(&vc, limits, options.search).map_err(|e| match e {
                            WideError::Model => {
                                self.last_model = None;
                                Refusal::WideModel
                            }
                            WideError::Capacity(e) => Refusal::SolverCapacity(e),
                        }),
                        SmtRouteOutcome::Search,
                    ),
                    Err(e) => (Err(Refusal::SolverCapacity(e)), SmtRouteOutcome::OverBudget),
                }
            };
            (res, None, outcome)
        } else {
            let (res, race, outcome) = self.decide(&vc, plan::route(class, &options));
            (res.map_err(Refusal::SolverCapacity), race, outcome)
        };
        let mut times = SmtTimes {
            solve_ns: elapsed_ns(start),
            check_ns: 0,
        };
        let (answer, res) = settle(res, |res| {
            options.checking.then(|| {
                let start = options.timing.then(Instant::now);
                let verdict = verify_result_by(&vc, res, options.limits.deadline);
                times.check_ns = elapsed_ns(start);
                verdict
            })
        });
        on_check(&SmtCheck {
            index,
            vc: &vc,
            answer: answer.as_ref().copied(),
            result: res.as_ref(),
            race,
            times,
            plan: SmtPlan {
                class: class.name,
                signature: sig.0,
                applied: options.routing,
                outcome,
            },
        });
        // A refusal before a solver answer keeps the previous model; an
        // answered check replaces or clears it. Wide models clear it above.
        if let Some(res) = &res {
            self.last_model = match (&answer, res) {
                (Ok(SmtAnswer::Sat), CheckResult::Invalid { model, .. }) => Some(model.clone()),
                _ => None,
            };
        }
        answer
    }

    fn model(&self) -> Result<String, Refusal> {
        let Some(ref model) = self.last_model else {
            return Err(Refusal::NoModel);
        };
        let mut defs = Vec::new();
        for (name, id, sort) in self.syms.constants() {
            let v = model.values[id as usize];
            let (sort_name, val) = match sort {
                Sort::Bool => ("Bool", (v >= 1).to_string()),
                Sort::Int if v < 0 => ("Int", format!("(- {})", v.unsigned_abs())),
                Sort::Int => ("Int", v.to_string()),
            };
            defs.push(format!("  (define-fun {name} () {sort_name} {val})"));
        }
        Ok(format!("(model\n{}\n)", defs.join("\n")))
    }

    fn sort(&mut self, low: &mut Lowering, node: u32) -> Result<Sort, SmtError> {
        let text = low.symbol_text(node)?;
        match text {
            "Int" => Ok(Sort::Int),
            "Bool" => Ok(Sort::Bool),
            _ => {
                let sym = low.symbol(&mut self.syms, node)?;
                if self.syms.is_sort(sym) {
                    Ok(Sort::Int)
                } else {
                    Err(low.at(Refusal::UnsupportedSort(text.into()), node))
                }
            }
        }
    }

    /// Give the symbol at `name` its meaning in the current scope.
    fn declare(&mut self, low: &mut Lowering, name: u32, meaning: Meaning) -> Result<(), SmtError> {
        let text = low.symbol_text(name)?;
        if is_reserved(text) {
            return Err(low.at(Refusal::Redeclared(text.into()), name));
        }
        let sym = low.symbol(&mut self.syms, name)?;
        self.syms.declare(sym, meaning).map_err(|r| low.at(r, name))
    }

    fn declare_const(&mut self, low: &mut Lowering, name: u32, sort: Sort) -> Result<(), SmtError> {
        let term = self.fresh_term(low.symbol_text(name)?.to_string());
        self.declare(low, name, Meaning::Const { term, sort })?;
        self.census.declare_const(term, sort);
        Ok(())
    }

    /// Add a term that no declaration names, or a declared constant.
    fn fresh_term(&mut self, name: String) -> u32 {
        let id = self.terms.len() as u32;
        self.terms.push(TermDef::Var { name });
        id
    }

    fn intern_app(&mut self, func: u32, args: Vec<u32>) -> u32 {
        let key = (func, args);
        if let Some(&id) = self.app_ids.get(&key) {
            return id;
        }
        let func = self.syms.name(func).to_string();
        // Arguments are named by term id, so a name's length does not grow
        // with the nesting of the application.
        let args: Vec<String> = key.1.iter().map(|a| format!("#{a}")).collect();
        let id = self.terms.len() as u32;
        self.terms.push(TermDef::App {
            name: format!("{func}({})", args.join(", ")),
            func,
            args: key.1.clone(),
        });
        self.app_ids.insert(key, id);
        id
    }
}

#[cfg(test)]
mod tests;
