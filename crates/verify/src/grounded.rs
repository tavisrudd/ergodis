//! The checkers of the grounded finite rule contract.
//!
//! A caller hands over the source and a claim. Both entry points reconstruct
//! the admitted equations from the source with `rule_contract::ground`,
//! independently of whoever produced the claim, and then either replay the
//! whole least solution over the declared carrier or check a support
//! certificate against it. Neither consults the producer's work order.

use ergodis_contract::composition_graph::{Error as ReplayError, Limits};
use ergodis_contract::rule_contract::{
    check_invariance, decode_values, ground, Carrier, Certificate, Error, Grounded, Program,
    WireValue, MAX_PRODUCTS, MAX_SCALARS,
};
use ergodis_contract::support::SupportCertificate;
use ergodis_contract::weight::{Boolean, BoundedMinPlus};

use crate::composition_graph::{self, VerifiedGraph};
use crate::support::{self, Rejection};

/// The replayed least solution, typed by the carrier the source declared.
#[derive(Clone, Debug)]
pub enum Verified {
    BoundedMinPlus(VerifiedGraph<BoundedMinPlus>),
    Boolean(VerifiedGraph<Boolean>),
}

impl Verified {
    /// Rule scans the accepted replay performed: the least round budget this
    /// certificate would have been accepted at, which is at most the claimed
    /// `rounds` and at most the grounding's `round_bound`.
    pub const fn rounds(&self) -> u32 {
        match self {
            Self::BoundedMinPlus(graph) => graph.rounds(),
            Self::Boolean(graph) => graph.rounds(),
        }
    }
}

fn replay<W: WireValue>(
    program: &Program,
    grounded: &Grounded,
    certificate: &Certificate,
) -> Result<VerifiedGraph<W>, Error> {
    let inputs = decode_values::<W>(grounded.inputs())?;
    let claim = decode_values::<W>(&certificate.values)?;
    composition_graph::verify(
        &inputs,
        grounded.products(),
        &claim,
        Limits {
            max_variables: MAX_SCALARS as u32,
            max_rules: MAX_PRODUCTS as u32,
            max_rounds: certificate.rounds,
        },
    )
    .map_err(|error| match error {
        ReplayError::Saturated(slot) => Error::cost_limit(program, slot),
        error => error.into(),
    })
}

/// Reconstruct the admitted equations from the caller's source, then replay the
/// entire least solution over the declared carrier, independently of the
/// certificate producer. The certificate schema must be the carrier's own.
/// Values that report a derivable fact as absent, because its least cost
/// reaches `u32::MAX`, are refused with `Error::CostLimit`.
///
/// `certificate.rounds` is a claimed from-zero convergence bound and is admitted
/// only up to the grounding's own `round_bound` = `min(N, M + 1)`. Every
/// admitted source converges within that many scans over every input vector, so
/// a `Replay(Budget)` refusal from the replay is reachable only for a claim
/// below the source's true convergence round, never for a truthful one: see
/// `WeightedRules.Convergence` (scalar bound N) and
/// `WeightedRules.OrderedConvergence.fixed_after_outputs` (bound M + 1).
pub fn verify(program: &Program, certificate: &Certificate) -> Result<Verified, Error> {
    let carrier = Carrier::from_declaration(&program.semiring).ok_or(Error::Schema)?;
    if certificate.schema != carrier.certificate_schema() {
        return Err(Error::Schema);
    }
    let grounded = ground(program)?;
    if certificate.source_id != grounded.source_id()
        || certificate.scalar_count as usize != grounded.inputs().len()
        || certificate.values.len() != grounded.inputs().len()
    {
        return Err(Error::Binding);
    }
    if certificate.rounds > grounded.round_bound() {
        return Err(Error::Budget);
    }
    check_invariance(&program.symmetries, &certificate.values)?;
    match carrier {
        Carrier::BoundedMinPlus => {
            replay(program, &grounded, certificate).map(Verified::BoundedMinPlus)
        }
        Carrier::Boolean => replay(program, &grounded, certificate).map(Verified::Boolean),
    }
}

fn support_check<W: WireValue>(
    program: &Program,
    grounded: &Grounded,
    certificate: &SupportCertificate,
) -> Result<(), Error> {
    let inputs = decode_values::<W>(grounded.inputs())?;
    let values = decode_values::<W>(&certificate.values)?;
    support::check(
        &inputs,
        grounded.products(),
        &values,
        &certificate.ranks,
        &certificate.witnesses,
    )
    .map_err(|rejection| match rejection {
        Rejection::Saturated(slot) => Error::cost_limit(program, slot),
        _ => Error::Support,
    })
}

/// Reconstruct the admitted equations and check a support certificate: local
/// fixedness plus well-founded derivation, in one pass each over coordinates
/// and products, without replaying the iteration. `Error::CostLimit` is
/// refused as in `verify`.
pub fn verify_support(program: &Program, certificate: &SupportCertificate) -> Result<(), Error> {
    let carrier = Carrier::from_declaration(&program.semiring).ok_or(Error::Schema)?;
    if certificate.schema != carrier.support_schema() {
        return Err(Error::Schema);
    }
    let grounded = ground(program)?;
    if certificate.source_id != grounded.source_id()
        || certificate.scalar_count as usize != grounded.inputs().len()
        || certificate.values.len() != grounded.inputs().len()
    {
        return Err(Error::Binding);
    }
    check_invariance(&program.symmetries, &certificate.values)?;
    match carrier {
        Carrier::BoundedMinPlus => support_check::<BoundedMinPlus>(program, &grounded, certificate),
        Carrier::Boolean => support_check::<Boolean>(program, &grounded, certificate),
    }
}
