//! Incremental SMT-LIB2 (`QF_UFLIA`) session driver.
//!
//! Supports `set-logic`, `set-option`, `set-info`, `declare-sort` (arity 0),
//! `declare-const`, `declare-fun`, `define-fun`, `assert`, `push`, `pop`,
//! `check-sat`, `get-model`, and `exit`, with the `:global-declarations`
//! option. Scripts are read by [`reader::Reader`] and lowered iteratively by
//! the `lower` module; names resolve through the session's `symbols`
//! table.

use crate::cdcl::{
    check_vc_cdcl_race, check_vc_cdcl_with, CdclOptions, CongruenceMode, RaceReport,
};
use crate::contract::{
    Atom, CheckResult, CheckStats, Formula, FormulaSize, ModelCertificate, RefinementVc, TermDef,
    UfidlError, UnsatProof,
};
use crate::solver::SolveLimits;
use crate::verify::{verify_result_by, Verdict};
use lower::{is_reserved, Lowering, Sort, Value};
use reader::{NodeKind, Reader, NONE};
pub use refusal::{Refusal, SmtError};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;
use symbols::{Meaning, Symbols, Templates};

mod lower;
// Public for the reader benchmark example only; not a stable interface.
#[doc(hidden)]
pub mod reader;
mod refusal;
mod symbols;

/// An incremental SMT-LIB2 session over `QF_UFLIA`.
///
/// Declarations, definitions and assertions persist across
/// [`SmtSession::run_script`] calls and are scoped by `push` and `pop`.
pub struct SmtSession {
    terms: Vec<TermDef>,
    /// Interned applications by function symbol and argument terms.
    app_ids: BTreeMap<(u32, Vec<u32>), u32>,
    syms: Symbols,
    templates: Templates,
    /// Definitions of the fresh terms lowering introduces. Each defines a new
    /// term from existing ones, so it is satisfiable whatever the rest of the
    /// script asserts and stays asserted after `pop`.
    definitions: Vec<Formula>,
    assertions: Vec<Formula>,
    last_model: Option<ModelCertificate>,
    limits: SolveLimits,
    options: CdclOptions,
    /// Whether each check is a race, and what the latest one did.
    racing: bool,
    race_report: Option<RaceReport>,
    checking: bool,
    /// Whether `check-sat` reads the clock. Off by default, because the
    /// clock is unavailable on some targets, such as browser WebAssembly.
    timing: bool,
    times: SmtTimes,
    /// Whether `check-sat` records its work.
    working: bool,
    work: Option<SmtWork>,
}

/// Nanoseconds a session has spent in `check-sat`: building the check and
/// solving it, and independently checking the answers' certificates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmtTimes {
    pub solve_ns: u64,
    pub check_ns: u64,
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
        Self::new(SolveLimits::default())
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
    fn of(res: &CheckResult) -> Self {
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
    pub fn new(limits: SolveLimits) -> Self {
        Self {
            terms: vec![TermDef::Zero],
            app_ids: BTreeMap::new(),
            syms: Symbols::new(),
            templates: Templates::default(),
            definitions: Vec::new(),
            assertions: Vec::new(),
            last_model: None,
            limits,
            options: CdclOptions::default(),
            racing: false,
            race_report: None,
            checking: true,
            timing: false,
            times: SmtTimes::default(),
            working: false,
            work: None,
        }
    }

    /// Execute an SMT-LIB2 script and return all output lines (`sat`, `unsat`, `unknown`, model).
    pub fn run_script(&mut self, script: &str) -> Result<Vec<String>, SmtError> {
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
            .limits
            .deadline
            .is_some_and(|d| std::time::Instant::now() >= d)
        {
            return Err(Refusal::Deadline.into());
        }
        let templates = std::mem::take(&mut self.templates);
        let mut low = Lowering::new(&rd, src, templates, self.limits.deadline);
        let mut out = Vec::new();
        let res = self.run_commands(&rd, &mut low, &mut out);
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
    ) -> Result<(), SmtError> {
        let mut cmd_node = rd.first();
        while cmd_node != NONE {
            let id = cmd_node;
            let node = rd.node(id);
            cmd_node = node.next;
            if rd.kind(id) != NodeKind::List {
                return Err(low.at(Refusal::Malformed("command"), id));
            }
            let args = low.children(node.data);
            let Some((&head, args)) = args.split_first() else {
                continue;
            };
            let cmd = low.symbol_text(head)?;
            match cmd {
                "set-logic" | "set-info" => {}
                "set-option" => {
                    if let [key, value] = args {
                        if rd.kind(*key) == NodeKind::Keyword
                            && low.keyword_text(*key) == b":global-declarations"
                        {
                            self.syms.set_global(low.symbol_text(*value)? == "true");
                        }
                    }
                }
                "exit" => break,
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
                        self.declare(low, *name, Meaning::Func { arity, sort })?;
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
                    } else {
                        let len = self.syms.pop(count).map_err(|r| low.at(r, id))?;
                        self.assertions.truncate(len);
                    }
                    self.last_model = None;
                }
                "check-sat" => out.push(self.check_sat().map_err(|r| low.at(r, id))?),
                "get-model" => out.push(self.model().map_err(|r| low.at(r, id))?),
                other => {
                    return Err(low.at(Refusal::UnsupportedCommand(other.into()), id));
                }
            }
        }
        Ok(())
    }

    /// The solve limits left after charging `bytes` of formulas to the
    /// governed memory budget, or a capacity error when they do not fit.
    fn limits_after(&self, bytes: u64) -> Result<SolveLimits, UfidlError> {
        let budget = self.limits.max_learned_bytes;
        let rest = budget.checked_sub(bytes).ok_or_else(|| {
            let whose = if self.racing {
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
            ..self.limits
        })
    }

    fn check_sat(&mut self) -> Result<String, Refusal> {
        self.work = None;
        self.race_report = None;
        let start = self.timing.then(Instant::now);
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
        // Each search of a race builds its own normal form and clauses.
        let searches = if self.racing { 2 } else { 1 };
        let res = vc
            .validated_size()
            .and_then(|size| self.limits_after(formula_bytes(size, vc.terms.len(), searches)))
            .and_then(|limits| {
                if !self.racing {
                    return check_vc_cdcl_with(&vc, limits, self.options);
                }
                let (res, report) = check_vc_cdcl_race(&vc, limits, self.options)?;
                self.race_report = Some(report);
                Ok(res)
            })
            .map_err(Refusal::SolverCapacity);
        self.times.solve_ns += elapsed_ns(start);
        let res = res?;
        self.last_model = None;
        if self.working {
            self.work = Some(SmtWork::of(&res));
        }
        if self.checking && !matches!(res, CheckResult::BudgetExceeded { .. }) {
            let start = self.timing.then(Instant::now);
            let verdict = verify_result_by(&vc, &res, self.limits.deadline);
            self.times.check_ns += elapsed_ns(start);
            if verdict.is_err() {
                // A rejected answer leaves no report of the race behind it.
                self.race_report = None;
            }
            // An answer whose check ran out of time is not reported.
            if verdict.map_err(Refusal::CertificateRejected)? == Verdict::DeadlinePassed {
                return Ok("unknown".into());
            }
        }
        Ok(match &res {
            // `assertions => False` is valid, so `assertions` is UNSAT.
            CheckResult::Valid { .. } => "unsat".into(),
            CheckResult::Invalid { model, .. } => {
                self.last_model = Some(model.clone());
                "sat".into()
            }
            CheckResult::BudgetExceeded { .. } => "unknown".into(),
        })
    }

    /// Whether each answer's certificate is checked before it is reported;
    /// on by default. Turning it off reports unchecked answers and is meant
    /// only for timing the solver alone.
    pub fn set_checking(&mut self, on: bool) {
        self.checking = on;
    }

    /// Whether `check-sat` times its solving and checking; off by default.
    /// Timing needs a clock, which browser WebAssembly does not provide.
    pub fn set_timing(&mut self, on: bool) {
        self.timing = on;
    }

    /// When the search runs congruence closure; at complete assignments by
    /// default. The modes give the same answers by different search paths.
    pub fn set_congruence(&mut self, mode: CongruenceMode) {
        self.options.congruence = mode;
    }

    /// Seed of the search's decision order, which breaks ties between
    /// equally active variables; 0 by default. Two seeds never give
    /// different answers, but they take different search paths, so one can
    /// reach a limit and answer `unknown` where another answers.
    pub fn set_seed(&mut self, seed: u64) {
        self.options.seed = seed;
    }

    /// Whether each `check-sat` is decided by [`check_vc_cdcl_race`]
    /// instead of one search; off by default. Each of a race's two
    /// searches gets half the memory budget and its own decision and
    /// pivot limits.
    pub fn set_race(&mut self, on: bool) {
        self.racing = on;
    }

    /// What the latest `check-sat`'s race did; `None` when it was not a
    /// race, was refused or failed, or gave an answer whose certificate
    /// was rejected.
    pub fn race_report(&self) -> Option<RaceReport> {
        self.race_report
    }

    /// Whether each `check-sat` records its work for [`SmtSession::work`];
    /// off by default. Recording hashes the whole answer after solving,
    /// outside the solving time.
    pub fn set_work_recording(&mut self, on: bool) {
        self.working = on;
    }

    /// The work of the latest `check-sat`, if it was made with recording on
    /// and reached an answer or its budget; `None` after one that was
    /// refused before solving.
    pub fn work(&self) -> Option<SmtWork> {
        self.work
    }

    /// Time spent solving and checking certificates so far; zero unless
    /// timing is on.
    pub fn times(&self) -> SmtTimes {
        self.times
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
        self.declare(low, name, Meaning::Const { term, sort })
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
