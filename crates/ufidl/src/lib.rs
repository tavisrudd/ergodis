#![forbid(unsafe_code)]

//! Proof-producing `QF_UFIDL` (Quantifier-Free Uninterpreted Functions +
//! Integer Difference Logic) solver and independent solver-free verifier.
//!
//! Designed for refinement-type verification conditions (`assumptions => goal`)
//! combining integer difference bounds (`x - y <= c`), equalities, disequalities,
//! uninterpreted function applications (`len(xs)`), and Boolean connectives.
//!
//! The [`verify`] module depends only on [`contract`] and never imports [`solver`].

pub mod contract;
pub mod rat;
pub mod simplex;
pub mod solver;
pub mod verify;

pub use contract::{
    Atom, CheckResult, CheckStats, CongruenceStep, CycleEdge, FarkasTerm, Formula,
    ModelCertificate, RefinementVc, SplitKind, TermDef, UfidlError, UnsatProof,
};
pub use solver::{check_vc, SolveLimits};
pub use verify::verify_result;
