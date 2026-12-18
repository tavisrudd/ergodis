#![forbid(unsafe_code)]

//! Proof-producing `QF_UFIDL` (Quantifier-Free Uninterpreted Functions +
//! Integer Difference Logic) solver and independent solver-free verifier.
//!
//! Designed for refinement-type verification conditions (`assumptions => goal`)
//! combining integer difference bounds (`x - y <= c`), equalities, disequalities,
//! uninterpreted function applications (`len(xs)`), and Boolean connectives.
//!
//! The [`verify`] module depends only on [`contract`] and the clause form
//! certificates are written in, and never imports [`solver`] or [`cdcl`].

pub mod cdcl;
mod cnf;
pub mod contract;
mod late_free;
mod potentials;
pub mod rat;
pub mod simplex;
pub mod smtlib;
pub mod solver;
#[cfg(test)]
mod test_cnf;
pub mod verify;

pub use cdcl::{
    check_vc_cdcl, check_vc_cdcl_race, check_vc_cdcl_with, CdclOptions, CongruenceMode, RaceReport,
};
pub use contract::{
    Atom, CheckResult, CheckStats, CongruenceStep, CycleEdge, FarkasTerm, Formula,
    ModelCertificate, RefinementVc, SplitKind, TermDef, TheoryLemma, UfidlError, UnknownReason,
    UnsatProof,
};
pub use smtlib::{
    AppliedFunction, ArityMismatch, FiniteRefusal, MemoryNeed, ModelValue, Refusal, SmtAnswer,
    SmtCheck, SmtError, SmtFlow, SmtKernel, SmtKernelRefusal, SmtOptions, SmtOutcome, SmtPlan,
    SmtResult, SmtRouteOutcome, SmtSession, SmtStream, SmtTimes, SmtWork, SortMismatch,
};
pub use solver::{check_vc, SolveLimits};
pub use verify::{verify_result, verify_result_by, Verdict};
