//! Incremental SMT-LIB2 (`QF_UFLIA`) session driver.
//!
//! Supports `set-logic`, `set-option`, `set-info`, `declare-sort` (arity 0),
//! `declare-const`, `declare-fun`, `define-fun`, `assert`, `push`, `pop`,
//! `check-sat`, `get-model`, and `exit`, with the `:global-declarations`
//! option. Scripts are read by [`reader::Reader`] and lowered iteratively by
//! the `lower` module; names resolve through the session's `symbols`
//! table.

use crate::cdcl::{
    check_vc_cdcl_portfolio, check_vc_cdcl_wide, elapsed_ns, race, single, CdclOptions, Ended,
    RaceReport, WideUnits,
};
use crate::contract::{
    validated_parts, Atom, CheckResult, CheckStats, Formula, FormulaSize, ModelCertificate,
    RefinementVc, TermDef, UfidlError, UnknownReason, UnsatProof, MAX_FORMULA_NODES, MAX_TERMS,
};
use crate::solver::SolveLimits;
use crate::verify::{verify_result_by, Verdict};
use answers::Constant;
pub use answers::{ModelValue, SmtOutcome, SmtResult};
use census::Census;
pub use finite::FiniteRefusal;
use lower::{is_reserved, Carry, LinearExpr, Lowering, Sort, TemplateKey, Value};
use needed::{Definition, Needed};
use num_traits::Signed;
use print::Symbol;
use reader::{NodeKind, Reader, NONE};
use refusal::Refused;
pub use refusal::{AppliedFunction, ArityMismatch, MemoryNeed, Refusal, SmtError, SortMismatch};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::Instant;
pub use stream::{SmtFlow, SmtStream};
use symbols::{Meaning, Symbols, Templates};

mod answers;
mod census;
mod distinct;
mod explain;
mod finite;
mod lower;
mod mistakes;
mod needed;
mod plan;
mod print;
mod wide;
// Public for the reader benchmark example only; not a stable interface.
#[doc(hidden)]
pub mod reader;
mod refusal;
mod stream;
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
    /// script asserts and stays valid after `pop`.
    definitions: Vec<Definition>,
    /// The terms that stand for declared constants, in order.
    #[cfg(debug_assertions)]
    declared: Vec<u32>,
    assertions: Vec<Formula>,
    last_model: LastModel,
    /// What lowering has seen of the assertions in scope.
    census: Census,
    options: SmtOptions,
    /// The number of `check-sat` commands run so far.
    checks: u64,
}

/// The commands one call of `SmtSession::run_commands` runs.
#[derive(Clone, Copy)]
struct Commands {
    /// The first command.
    from: u32,
    /// The command to stop before; node ids grow along the text.
    stop: u32,
    /// Whether each command adds its share of the expansion allowance as it
    /// runs; otherwise the caller added the whole script's.
    shares: bool,
    /// Whether the time had ended before the first of them.
    late: bool,
}

/// How a script goes on after a command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Next,
    /// With the next command, past the deadline: [`SmtSession::runs_late`]
    /// says which commands still run.
    Late,
    /// The command was `exit`.
    Exit,
}

/// The commands one call of `SmtSession::run_commands` ran.
#[derive(Clone, Copy)]
struct Ran {
    /// The last command run, or [`NONE`] when none was.
    last: u32,
    /// Whether that command was `exit`.
    exited: bool,
    /// Whether the caller's `print` asked to stop.
    stopped: bool,
}

/// What `get-model` can print.
enum LastModel {
    /// No check has run, or the last one did not answer `sat`. Holds that
    /// check's answer, if it gave one.
    Missing(Option<SmtAnswer>),
    /// The session changed after the last check, so its answer no longer
    /// describes the assertions and declarations in scope.
    Stale,
    /// The model of the last check, with a value for every declared constant.
    Current(ModelCertificate),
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
    /// encoding, so reading the proof needs it. A check that started past
    /// the deadline, or whose formulas were refused for their size, was never
    /// built, and carries an empty one.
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
    /// The names [`SmtCheck::outcome`] gives a model's values.
    symbols: &'a Symbols,
    checking: bool,
    /// Why the answer is `unknown`, when it is.
    unknown: Option<UnknownReason>,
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
    /// The check started past the deadline, so nothing ran.
    PastDeadline,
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
            SmtRouteOutcome::PastDeadline => f.write_str("past-deadline"),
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
    res: Result<Ended, Refusal>,
    verify: impl FnOnce(&CheckResult) -> Option<Result<Verdict, UfidlError>>,
) -> (Result<SmtAnswer, Refusal>, Option<Ended>) {
    let mut res = match res {
        Ok(res) => res,
        Err(e) => return (Err(e), None),
    };
    let answer = match res.result {
        // `assertions => False` is valid, so `assertions` is UNSAT.
        CheckResult::Valid { .. } => SmtAnswer::Unsat,
        CheckResult::Invalid { .. } => SmtAnswer::Sat,
        CheckResult::BudgetExceeded { .. } => return (Ok(SmtAnswer::Unknown), Some(res)),
    };
    let answer = match verify(&res.result) {
        None | Some(Ok(Verdict::Verified)) => Ok(answer),
        // An answer whose check ran out of time is not reported.
        Some(Ok(Verdict::DeadlinePassed)) => {
            res.unknown = Some(UnknownReason::Timeout);
            Ok(SmtAnswer::Unknown)
        }
        Some(Err(e)) => Err(Refusal::CertificateRejected(e)),
    };
    (answer, Some(res))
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

/// The input of a check that ended before it was built.
fn unbuilt() -> RefinementVc {
    RefinementVc {
        terms: Vec::new(),
        assumptions: Vec::new(),
        goal: Formula::False,
    }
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
            #[cfg(debug_assertions)]
            declared: Vec::new(),
            assertions: Vec::new(),
            last_model: LastModel::Missing(None),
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
            let e = reader::ReadError {
                code: reader::ReadErrorCode::SourceTooLarge,
                offset: 0,
            };
            return Err(SmtError::unread(&Reader::with_capacity(0), script, e));
        }
        let (rd, read) = Reader::of(src);
        read.map_err(|e| SmtError::unread(&rd, script, e))?;
        if self.is_late() {
            return Err(SmtError::late(src.len()));
        }
        self.syms.begin_script();
        let carry = Carry::new(std::mem::take(&mut self.templates));
        let deadline = self.options.limits.deadline;
        let mut low = Lowering::new(&rd, src, carry, deadline, self.options.simplify);
        // The whole script is here, so its expansion allowance is known.
        low.allow(rd.node_count());
        let mut out = Vec::new();
        let mut print = |line: &str| {
            out.push(line.to_owned());
            true
        };
        let commands = Commands {
            from: rd.first(),
            stop: NONE,
            shares: false,
            late: false,
        };
        let res = self.run_commands(&rd, &mut low, commands, &mut print, on_check);
        let res = res.map_err(|stop| {
            let output = out.iter().flat_map(|line| [line, "\n"]).collect();
            self.refused(&rd, script, &mut low, stop, output, true)
        });
        // A failed command may have defined fresh terms that the session
        // remembers, such as a shared `ite` term. Each definition only
        // defines a new term, so keeping them is sound and keeps every
        // remembered term defined.
        let pending = low.take_pending();
        self.definitions.extend(pending);
        self.templates = low.finish().templates();
        res.map(|_| out)
    }

    /// The error of a script that printed `output` and stopped at `command`,
    /// refused for `error`. With `all`, it also has the mistakes of the
    /// commands after it. Nothing can be lowered with `low` afterwards.
    #[cold]
    fn refused(
        &mut self,
        rd: &Reader,
        script: &str,
        low: &mut Lowering,
        (command, error): (u32, Refused),
        output: String,
        all: bool,
    ) -> SmtError {
        let mut report = explain::refused(rd, script, self, low, command, &error);
        report.output = output;
        let offset = Some(low.offset(low.marked(error.node)));
        let last = match all {
            true => self.add_later_mistakes(rd, script, low, command, &error, &mut report),
            false => command,
        };
        SmtError {
            reason: error.reason,
            offset,
            report,
            excerpt_end: explain::range(rd, script, last).end as u32,
        }
    }

    /// Run the commands from node `from` until node `stop`, or the last one
    /// read, printing each response with `print`; or stop at one that is
    /// refused and return its node. `print` returns `false` to stop after
    /// the command that printed. With `shares`, each command adds its share
    /// of the expansion allowance as it runs; without, the caller added the
    /// whole script's. Returns the last command run, and why it stopped.
    ///
    /// Once the deadline has passed, each `check-sat` left answers `unknown`
    /// at once and the commands that only change the session are skipped, so the
    /// answers do not depend on how long the rest of the script is.
    fn run_commands(
        &mut self,
        rd: &Reader,
        low: &mut Lowering,
        Commands {
            from,
            stop,
            shares,
            mut late,
        }: Commands,
        print: &mut dyn FnMut(&str) -> bool,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<Ran, (u32, Refused)> {
        let (mut last, mut exited) = (NONE, false);
        let stopped = std::cell::Cell::new(false);
        let mut print = |line: &str| {
            if !print(line) {
                stopped.set(true);
            }
        };
        let mut cmd_node = from;
        // Node ids grow along the text, so every command before `stop` has
        // a smaller id.
        while cmd_node < stop {
            let id = cmd_node;
            cmd_node = rd.node(id).next;
            // A command's nodes run up to the next command's, or to the
            // last node read.
            let end = match cmd_node {
                NONE => rd.node_count() as u32,
                next => next,
            };
            if shares {
                low.allow((end - id) as usize);
            }
            if late && !self.runs_late(rd, low, id) {
                last = id;
                continue;
            }
            // A failed command leaves no trace in the census.
            let mark = self.census.mark();
            match self.command::<false>(rd, low, &mut print, on_check, id) {
                Ok(after) => {
                    self.census.commit();
                    last = id;
                    if after != After::Next {
                        if after == After::Exit {
                            exited = true;
                            break;
                        }
                        late = true;
                    }
                    if stopped.get() {
                        break;
                    }
                }
                // The time ended in this command, which had no effect.
                Err(e) if e.reason == Refusal::Deadline => {
                    self.census.fail(mark);
                    self.outdate_model();
                    (last, late) = (id, true);
                }
                Err(e) => {
                    self.census.fail(mark);
                    return Err((id, e));
                }
            }
        }
        Ok(Ran {
            last,
            exited,
            stopped: stopped.get(),
        })
    }

    /// Whether the command at node `id` still runs past the deadline: any but a
    /// declaration, a definition, an assertion, `push` or `pop`, which can take
    /// long and change no answer left. An earlier model no longer describes the
    /// script after one of those.
    #[cold]
    #[inline(never)]
    fn runs_late(&mut self, rd: &Reader, low: &Lowering, id: u32) -> bool {
        let head = rd.node(id).data;
        let list = rd.kind(id) == NodeKind::List && head != NONE;
        let name = list.then(|| low.symbol_text(head).ok()).flatten();
        let skipped = matches!(
            name,
            Some(
                "assert"
                    | "declare-const"
                    | "declare-fun"
                    | "declare-sort"
                    | "define-fun"
                    | "pop"
                    | "push"
            )
        );
        if skipped {
            self.outdate_model();
        }
        !skipped
    }

    /// Note that the assertions, declarations or scopes changed after the
    /// last check.
    #[inline(always)]
    fn outdate_model(&mut self) {
        if self.checks > 0 {
            self.last_model = LastModel::Stale;
        }
    }

    /// Run the command at node `id`. With `CHECK`, only look for a mistake in
    /// it: no check is solved, nothing is printed, and only the names and
    /// levels of the session and the templates of `low` change.
    fn command<const CHECK: bool>(
        &mut self,
        rd: &Reader,
        low: &mut Lowering,
        print: &mut dyn FnMut(&str),
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
        id: u32,
    ) -> Result<After, Refused> {
        let node = rd.node(id);
        if rd.kind(id) != NodeKind::List {
            return Err(low.at(Refusal::Malformed("command"), id));
        }
        let args = low.children(node.data);
        let Some((&head, args)) = args.split_first() else {
            return Err(low.at(Refusal::Malformed("command name"), id));
        };
        let cmd = low.symbol_text(head)?;
        match cmd {
            // The solver does not read the name of the logic.
            "set-logic" => {
                let [_] = args else {
                    return Err(low.at(Refusal::Malformed("set-logic"), id));
                };
                return Ok(After::Next);
            }
            "set-info" | "set-option" => {
                let (&[key] | &[key, _]) = args else {
                    return Err(low.at(Refusal::Malformed("attribute"), id));
                };
                if rd.kind(key) != NodeKind::Keyword {
                    return Err(low.at(Refusal::Malformed("keyword"), key));
                }
                if cmd == "set-option" && low.keyword_text(key) == b":global-declarations" {
                    let &[_, value] = args else {
                        return Err(low.at(Refusal::Malformed("attribute"), id));
                    };
                    let global = low.symbol_text(value)? == "true";
                    if self.syms.has_started() {
                        return Err(low.at(Refusal::LateGlobalDeclarations, id));
                    }
                    self.syms.set_global(global);
                    if !CHECK {
                        self.census.set_global(global);
                    }
                }
                return Ok(After::Next);
            }
            "check-sat" | "get-model" | "exit" if !args.is_empty() => {
                return Err(low.at(Refusal::Malformed("arguments"), id));
            }
            "exit" => return Ok(After::Exit),
            "check-sat" | "get-model" if CHECK => return Ok(After::Next),
            "declare-sort" => {
                let [name, arity] = args else {
                    return Err(low.at(Refusal::Malformed("declare-sort"), id));
                };
                let text = low.symbol_text(*name)?;
                // A number too large to read is not 0 either.
                let count = low.numeral(*arity);
                let many = |e: &Refused| e.reason == Refusal::LiteralRange;
                if count.as_ref().is_err_and(many) || count? != 0 {
                    return Err(low.at(Refusal::UnsupportedSort(text.into()), *arity));
                }
                if is_reserved(text) {
                    return Err(low.at(Refusal::Redeclared(text.into()), *name));
                }
                let sym = low.symbol(&mut self.syms, *name)?;
                self.syms
                    .declare_sort(sym, low.offset(*name))
                    .map_err(|r| low.at(r, *name))?;
                if CHECK {
                    return Ok(After::Next);
                }
                self.census.declare_sort();
            }
            "declare-const" => {
                let [name, sort] = args else {
                    return Err(low.at(Refusal::Malformed("declare-const"), id));
                };
                let sort = self.sort(low, *sort)?;
                self.declare_const::<CHECK>(low, *name, sort)?;
            }
            "declare-fun" => {
                let [name, arg_sorts, sort] = args else {
                    return Err(low.at(Refusal::Malformed("declare-fun"), id));
                };
                let arg_sorts = low
                    .list_children(*arg_sorts)?
                    .into_iter()
                    .map(|s| self.sort(low, s))
                    .collect::<Result<Vec<_>, _>>()?;
                let sort = self.sort(low, *sort)?;
                if arg_sorts.is_empty() {
                    self.declare_const::<CHECK>(low, *name, sort)?;
                } else {
                    let arity = arg_sorts.len() as u32;
                    let meaning = Meaning::Func {
                        signature: self.syms.add_signature(arg_sorts),
                        sort,
                        slot: self.census.next_slot(),
                    };
                    self.declare(low, *name, meaning)?;
                    if !CHECK {
                        self.census.declare_func(arity, sort);
                    }
                }
            }
            "define-fun" => {
                let [name, params, sort, body] = args else {
                    return Err(low.at(Refusal::Malformed("define-fun"), id));
                };
                let sort = self.sort(low, *sort)?;
                let list = params;
                let params = low.list_children(*list)?;
                let meaning = if params.is_empty() {
                    let value = low.lower::<CHECK>(self, *body).map_err(|e| {
                        let own = low.symbol_text(*name).unwrap_or_default();
                        low.own_use(&self.syms, own, e)
                    })?;
                    low.expect_sort(&self.syms, &value, sort, "define-fun body", *body)?;
                    if CHECK {
                        Meaning::Def(value)
                    } else {
                        let value = low.share(self, value);
                        let pending = low.take_pending();
                        self.definitions.extend(pending);
                        Meaning::Def(value)
                    }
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
                    low.check_template(self, sym, &syms, sort, *body)
                        .map_err(|e| low.repeated_parameter(*list, e))?;
                    Meaning::Macro(match CHECK {
                        true => low.add_signature(&mut self.syms, sym, syms, sort, *body),
                        false => low.add_template(&mut self.syms, sym, syms, sort, *body),
                    })
                };
                let labels = self.new_labels(low, Some(*name))?;
                self.declare(low, *name, meaning)?;
                self.declare_labels(low, labels)?;
                if CHECK {
                    return Ok(After::Next);
                }
                self.census.declare_macro();
            }
            "assert" => {
                let [f] = args else {
                    return Err(low.at(Refusal::Malformed("assert"), id));
                };
                let value = low.lower::<CHECK>(self, *f)?;
                low.expect_sort(&self.syms, &value, Sort::Bool, "assert", *f)?;
                let labels = self.new_labels(low, None)?;
                self.declare_labels(low, labels)?;
                self.syms.start();
                if CHECK {
                    return Ok(After::Next);
                }
                let f = value.formula();
                let pending = low.take_pending();
                self.definitions.extend(pending);
                self.census.assert(&f);
                self.assertions.push(f);
            }
            "push" | "pop" => {
                let count = match args {
                    [] => 1,
                    [n] => match low.numeral(*n) {
                        // No session holds this many levels.
                        Err(e) if e.reason == Refusal::LiteralRange => u64::MAX,
                        count => count? as u64,
                    },
                    _ => return Err(low.at(Refusal::Malformed("push or pop"), id)),
                };
                if cmd == "push" {
                    let len = self.assertions.len();
                    let part = *args.first().unwrap_or(&id);
                    self.syms.push(count, len).map_err(|r| low.at(r, part))?;
                    if count > 0 {
                        self.syms.start();
                    }
                    if CHECK {
                        return Ok(After::Next);
                    }
                    self.census.push(count);
                } else {
                    let (len, restored) = self.syms.pop(count).map_err(|r| low.at(r, id))?;
                    if CHECK {
                        return Ok(After::Next);
                    }
                    if restored {
                        self.template_values.clear();
                    }
                    self.assertions.truncate(len);
                    self.census.pop(count);
                }
                if count == 0 {
                    return Ok(After::Next);
                }
            }
            "check-sat" => {
                let answer = self.check_sat(on_check).map_err(|r| low.at(r, id))?;
                print(answer.as_str());
                // Any other answer leaves the next check, or the next long
                // command, to find that the time has ended.
                return Ok(match answer == SmtAnswer::Unknown && self.is_late() {
                    true => After::Late,
                    false => After::Next,
                });
            }
            "get-model" => {
                print(&self.model().map_err(|r| low.at(r, id))?);
                return Ok(After::Next);
            }
            other => {
                return Err(low.at(Refusal::UnsupportedCommand(other.into()), head));
            }
        }
        // The command changed the assertions, declarations or scopes.
        if !CHECK {
            self.outdate_model();
        }
        Ok(After::Next)
    }

    /// Whether the deadline has passed; without one the clock is not read.
    fn is_late(&self) -> bool {
        let deadline = self.options.limits.deadline;
        deadline.is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// The solve limits left after charging `bytes` of formulas to the
    /// governed memory budget, or a refusal when they do not fit.
    fn limits_after(&self, bytes: u64, race: bool) -> Result<SolveLimits, Refusal> {
        let limits = self.options.limits;
        let budget = limits.max_learned_bytes;
        let rest = budget.checked_sub(bytes).ok_or_else(|| {
            Refusal::Memory(Box::new(MemoryNeed {
                needed: bytes,
                budget,
                race,
            }))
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
        size: Result<FormulaSize, Refusal>,
        routed: plan::Routed,
    ) -> (Result<Ended, Refusal>, Option<RaceReport>, SmtRouteOutcome) {
        let refuted = matches!(routed.route, plan::Route::Refuted);
        let size = match size {
            Ok(size) => size,
            Err(e) => {
                let outcome = match refuted {
                    true => SmtRouteOutcome::Refuted,
                    false => SmtRouteOutcome::OverBudget,
                };
                return (Err(e), None, outcome);
            }
        };
        match routed.route {
            // A top-level conjunct is the constant false; the verifier
            // checks that it is.
            plan::Route::Refuted => (
                Ok(Ended {
                    result: CheckResult::Valid {
                        proof: UnsatProof::DirectFalse,
                        stats: CheckStats::default(),
                    },
                    unknown: None,
                }),
                None,
                SmtRouteOutcome::Refuted,
            ),
            plan::Route::Search => self.search(vc, size, routed, SmtRouteOutcome::Search),
            plan::Route::Tabled | plan::Route::Distinct => {
                // The kernel builds at most one normal form, as one search
                // does. Formulas past the budget stop the check before any
                // route runs, as they would stop the search.
                let limits = match self.limits(size, 1) {
                    Ok(limits) => limits,
                    Err(e) => return (Err(e), None, SmtRouteOutcome::OverBudget),
                };
                let (kernel, decided) = match routed.route {
                    plan::Route::Tabled => (SmtKernel::Tabled, tabled::decide(vc, limits, size)),
                    _ => (SmtKernel::Distinct, distinct::decide(vc, limits, size)),
                };
                match decided {
                    Ok(res) => {
                        // A kernel stops undecided only at the deadline.
                        let res = Ended::new(res, UnknownReason::Timeout);
                        (Ok(res), None, SmtRouteOutcome::Kernel(kernel))
                    }
                    Err(reason) => {
                        let refused = match kernel {
                            SmtKernel::Tabled => SmtKernelRefusal::Tabled(reason),
                            SmtKernel::Distinct => SmtKernelRefusal::Distinct(reason),
                        };
                        self.search(vc, size, routed, SmtRouteOutcome::Refused(refused))
                    }
                }
            }
        }
    }

    /// The solve limits left after charging formulas of `size` to a check
    /// by `searches` searches, or a refusal when they do not fit.
    fn limits(&self, size: FormulaSize, searches: usize) -> Result<SolveLimits, Refusal> {
        let bytes = formula_bytes(size, self.terms.len(), searches);
        self.limits_after(bytes, searches > 1)
    }

    /// Decide `vc` by the search with `routed`'s settings, reporting
    /// `outcome`, or [`SmtRouteOutcome::OverBudget`] when the formulas do not
    /// fit the memory budget.
    fn search(
        &self,
        vc: &RefinementVc,
        size: FormulaSize,
        routed: plan::Routed,
        outcome: SmtRouteOutcome,
    ) -> (Result<Ended, Refusal>, Option<RaceReport>, SmtRouteOutcome) {
        // Each search of a race builds its own normal form and clauses.
        let limits = match self.limits(size, routed.searches()) {
            Ok(limits) => limits,
            Err(e) => return (Err(e), None, SmtRouteOutcome::OverBudget),
        };
        // The check is within its limits, so an error of a search is a fault.
        let (res, race) = match limits {
            // The portfolio's second search builds its normal form only at
            // its first turn and runs under the same learned-memory ceiling,
            // so it is charged there.
            limits if routed.portfolio => {
                match check_vc_cdcl_portfolio(vc, limits, routed.search, self.options.timing) {
                    Ok((res, report)) => (Ok(res), Some(report)),
                    Err(e) => (Err(Refusal::Internal(e)), None),
                }
            }
            limits if !routed.race => {
                let res = single(vc, limits, routed.search);
                (res.map_err(Refusal::Internal), None)
            }
            limits => match race(vc, limits, routed.search) {
                Ok((res, report)) => (Ok(res), Some(report)),
                Err(e) => (Err(Refusal::Internal(e)), None),
            },
        };
        (res, race, outcome)
    }

    /// The definitions that a check reads, or all of them without `needed`,
    /// and the assertions. Definitions outlive the assertions they were made
    /// for; a check without wide terms can take them all.
    fn assumptions<'a>(&'a self, needed: Option<&'a Needed>) -> impl Iterator<Item = &'a Formula> {
        let kept = move |i: usize| needed.is_none_or(|n| n.definitions[i]);
        let definitions = self.definitions.iter().enumerate();
        definitions
            .filter_map(move |(i, d)| kept(i).then_some(&d.formula))
            .chain(&self.assertions)
    }

    fn check_sat(&mut self, on_check: &mut dyn FnMut(&SmtCheck<'_>)) -> Result<SmtAnswer, Refusal> {
        let (index, options) = (self.checks, self.options);
        self.checks += 1;
        let start = options.timing.then(Instant::now);
        // A check that starts past the deadline answers unknown at once,
        // before it copies the script.
        if self.is_late() {
            return self.check_past_deadline(index, start, on_check);
        }
        let needed = if self.is_wide() {
            self.make_wide_units()?;
            Some(self.needed())
        } else {
            None
        };
        // Lowering always builds the form the contract asks for, with depths,
        // numbers and argument counts within its limits.
        // Checking satisfiability of `assertions` is checking `assertions => False`.
        let goal = Formula::False;
        let size = validated_parts(
            &self.terms,
            self.assumptions(needed.as_ref()).chain([&goal]),
            MAX_TERMS,
            MAX_FORMULA_NODES,
        )
        .map_err(Refusal::from);
        let wide = needed.as_ref().filter(|n| n.wide);
        let mut sig = self.census.signature();
        if wide.is_some() {
            sig.0 |= census::bit::WIDE;
        }
        let class = plan::class(sig);
        let routed = plan::route(class, &options);
        // Formulas that the check will refuse for their size are not copied,
        // since the copy itself can take more memory than there is.
        let fits = size.as_ref().is_ok_and(|&size| match routed.route {
            plan::Route::Refuted if wide.is_none() => true,
            plan::Route::Search if wide.is_none() => self.limits(size, routed.searches()).is_ok(),
            _ => self.limits(size, 1).is_ok(),
        });
        let vc = if fits {
            let most = self.definitions.len() + self.assertions.len();
            let mut assumptions = Vec::with_capacity(most);
            assumptions.extend(self.assumptions(needed.as_ref()).cloned());
            RefinementVc {
                terms: self.terms.clone(),
                assumptions,
                goal,
            }
        } else {
            unbuilt()
        };
        // A check that ends past the deadline frees its copy of the script on
        // a background thread, so the answer does not wait for it.
        let vc = crate::late_free::LateFree::new(vc, options.limits.deadline);
        #[cfg(debug_assertions)]
        if fits {
            self.assert_defined(&vc, needed.as_ref());
        }
        let (res, race, outcome) = if let Some(needed) = wide {
            let (res, outcome) = if options.race {
                (Err(Refusal::WideThreads), SmtRouteOutcome::Search)
            } else {
                match size.and_then(|size| self.limits(size, 1)) {
                    Ok(limits) => (
                        check_vc_cdcl_wide(
                            &vc,
                            limits,
                            options.search,
                            WideUnits {
                                powers: &needed.powers,
                            },
                        )
                        .map_err(Refusal::Internal),
                        SmtRouteOutcome::Search,
                    ),
                    Err(e) => (Err(e), SmtRouteOutcome::OverBudget),
                }
            };
            (res, None, outcome)
        } else {
            self.decide(&vc, size, routed)
        };
        debug_assert!(
            fits || res.is_err(),
            "an input that was not copied was solved"
        );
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
            result: res.as_ref().map(|res| &res.result),
            race,
            times,
            plan: SmtPlan {
                class: class.name,
                signature: sig.0,
                applied: options.routing,
                outcome,
            },
            symbols: &self.syms,
            checking: options.checking,
            unknown: res.as_ref().and_then(|res| res.unknown),
        });
        // A refusal before a solver answer keeps the model of an earlier check
        // of the same assertions; an answered check replaces or clears it.
        if let Some(res) = &res {
            self.last_model = match (&answer, &res.result) {
                (Ok(SmtAnswer::Sat), CheckResult::Invalid { model, .. }) => {
                    LastModel::Current(model.clone())
                }
                _ => LastModel::Missing(answer.as_ref().ok().copied()),
            };
        } else if matches!(self.last_model, LastModel::Stale) {
            self.last_model = LastModel::Missing(None);
        }
        answer
    }

    /// The answer of check `index`, which started past the deadline:
    /// unknown for the timeout, with nothing searched.
    #[cold]
    fn check_past_deadline(
        &mut self,
        index: u64,
        start: Option<Instant>,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<SmtAnswer, Refusal> {
        let vc = unbuilt();
        let stats = Default::default();
        let res = Ended::new(
            CheckResult::BudgetExceeded { stats },
            UnknownReason::Timeout,
        );
        let sig = self.census.signature();
        let class = plan::class(sig);
        on_check(&SmtCheck {
            index,
            vc: &vc,
            answer: Ok(SmtAnswer::Unknown),
            result: Some(&res.result),
            race: None,
            times: SmtTimes {
                solve_ns: elapsed_ns(start),
                check_ns: 0,
            },
            plan: SmtPlan {
                class: class.name,
                signature: sig.0,
                applied: self.options.routing,
                outcome: SmtRouteOutcome::PastDeadline,
            },
            symbols: &self.syms,
            checking: self.options.checking,
            unknown: res.unknown,
        });
        self.last_model = LastModel::Missing(Some(SmtAnswer::Unknown));
        Ok(SmtAnswer::Unknown)
    }

    fn model(&self) -> Result<String, Refusal> {
        let model = match &self.last_model {
            LastModel::Missing(_) => return Err(Refusal::NoModel),
            LastModel::Stale => return Err(Refusal::StaleModel),
            LastModel::Current(model) => model,
        };
        let mut defs = Vec::new();
        for (name, sort, value) in answers::constants(&self.syms, model) {
            let (name, sort_name) = (Symbol(name), self.syms.sort_name(sort));
            let val = match value {
                Constant::Boolean(v) => v.to_string(),
                Constant::Integer(v) if v < 0 => format!("(- {})", v.unsigned_abs()),
                Constant::Integer(v) => v.to_string(),
                Constant::Wide(v) if v.is_negative() => format!("(- {})", v.magnitude()),
                Constant::Wide(v) => v.to_string(),
                Constant::Element { within, .. } => format!("(as @{within} {sort_name})"),
            };
            defs.push(format!("  (define-fun {name} () {sort_name} {val})"));
        }
        Ok(format!("(model\n{}\n)", defs.join("\n")))
    }

    fn sort(&mut self, low: &mut Lowering, node: u32) -> Result<Sort, Refused> {
        if let Some(name) = low.applied_sort(&self.syms, node) {
            return Err(low.at(Refusal::UnsupportedSort(name.into()), node));
        }
        let no_name = |_| low.at(Refusal::Malformed("type"), node);
        let text = low.symbol_text(node).map_err(no_name)?;
        match text {
            "Int" => Ok(Sort::Int),
            "Bool" => Ok(Sort::Bool),
            _ => {
                let sym = low.symbol(&mut self.syms, node)?;
                self.syms
                    .sort(sym)
                    .ok_or_else(|| low.at(Refusal::UnsupportedSort(text.into()), node))
            }
        }
    }

    /// Give the symbol at `name` its meaning in the current scope.
    fn declare(&mut self, low: &mut Lowering, name: u32, meaning: Meaning) -> Result<(), Refused> {
        let text = low.symbol_text(name)?;
        if is_reserved(text) {
            return Err(low.at(Refusal::Redeclared(text.into()), name));
        }
        let sym = low.symbol(&mut self.syms, name)?;
        self.syms
            .declare(sym, meaning, low.offset(name))
            .map_err(|r| low.at(r, name))
    }

    /// The labels of the term lowered last, whose names must all be free and
    /// different, also from the `own` name of the command.
    #[inline(always)]
    fn new_labels(&mut self, low: &mut Lowering, own: Option<u32>) -> Result<Vec<u32>, Refused> {
        let mut labels = low.take_labels();
        if !labels.is_empty() {
            // Lowering meets an outer label before one inside its formula.
            // Node ids grow along the text.
            labels.sort_unstable();
            self.check_labels(low, &labels, own)?;
        }
        Ok(labels)
    }

    #[cold]
    #[inline(never)]
    fn check_labels(
        &mut self,
        low: &mut Lowering,
        labels: &[u32],
        own: Option<u32>,
    ) -> Result<(), Refused> {
        let mut names = HashSet::with_capacity(labels.len() + 1);
        if let Some(own) = own {
            names.insert(low.symbol(&mut self.syms, own)?);
        }
        for &label in labels {
            let text = low.symbol_text(label)?;
            let sym = low.symbol(&mut self.syms, label)?;
            let free = matches!(self.syms.meaning(sym), Meaning::Free);
            if is_reserved(text) || !free || !names.insert(sym) {
                return Err(low.at(Refusal::Redeclared(text.into()), label));
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn declare_labels(&mut self, low: &mut Lowering, labels: Vec<u32>) -> Result<(), Refused> {
        for label in labels {
            self.declare(low, label, Meaning::Label)?;
        }
        Ok(())
    }

    fn declare_const<const CHECK: bool>(
        &mut self,
        low: &mut Lowering,
        name: u32,
        sort: Sort,
    ) -> Result<(), Refused> {
        if CHECK {
            let term = self.unknown_term();
            return self.declare(low, name, Meaning::Const { term, sort });
        }
        let term = self.fresh_term(low.symbol_text(name)?.to_string());
        #[cfg(debug_assertions)]
        self.declared.push(term);
        self.declare(low, name, Meaning::Const { term, sort })?;
        self.census.declare_const(term, sort);
        Ok(())
    }

    /// A term that the session does not have, for a value that a formula which
    /// is only checked does not fix.
    fn unknown_term(&self) -> u32 {
        self.terms.len() as u32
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
        // The solver's input has no empty names. A script cannot write this one.
        let func = match self.syms.name(func) {
            "" => "||",
            name => name,
        };
        let func = func.to_string();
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
