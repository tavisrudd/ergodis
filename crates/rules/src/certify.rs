//! From a program document to a checked certificate document.

use crate::ordered::OrderedPlan;
use crate::WeightedRulePlan;
use ergodis_contract::rule_contract::{self, Error, Program};
use ergodis_contract::unlisted;
use ergodis_verify::unlisted as checker;
use serde_json::Value;
use std::fmt;

/// The step that failed, and why.
#[derive(Debug)]
pub struct CertifyError {
    step: &'static str,
    pub error: Error,
    /// Whether the checker refused the certificate of an answer.
    pub rejected: bool,
}

fn failed(step: &'static str) -> impl Fn(Error) -> CertifyError {
    move |error| CertifyError {
        step,
        error,
        rejected: false,
    }
}

fn rejected(step: &'static str) -> impl Fn(Error) -> CertifyError {
    move |error| CertifyError {
        rejected: true,
        ..failed(step)(error)
    }
}

impl fmt::Display for CertifyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.step, self.error)
    }
}

impl std::error::Error for CertifyError {}

/// A solved program with a certificate that the checker accepted.
pub struct Certified {
    pub program: Program,
    /// The value of every slot in the carrier's wire encoding.
    pub values: Vec<u32>,
    pub certificate: Value,
}

const COMPILE: &str = "failed to compile weighted-rule plan";
const EVALUATE: &str = "failed to evaluate weighted-rule certificate";
const VERIFY: &str = "certificate verification failed";
const VERIFY_SUPPORT: &str = "support certificate verification failed";

/// Certify a `finite-min-plus-rules.v1` document and return its certificate,
/// verified, as JSON. With `support` the certificate is the one-pass support
/// certificate, which names a rule for each derived value.
pub fn certify_json(program: &[u8], support: bool) -> Result<Value, CertifyError> {
    let source = unlisted::decode_program(program)
        .map_err(failed("invalid finite weighted-rule program"))?;
    certify(source, support).map(|certified| certified.certificate)
}

/// Solve `program`, and have the checker accept its certificate.
///
/// A program within the bounds of `rule_contract::ground` is solved from the
/// list of its products and a larger one by `ordered`. Both give the same
/// certificate with values and rounds. The list stays in use here because the
/// two choose differently between equal derivations, so support certificates
/// of small programs would change, and because only the list can check the
/// symmetries that a program declares.
pub fn certify(program: Program, support: bool) -> Result<Certified, CertifyError> {
    match rule_contract::ground(&program) {
        Ok(graph) => listed(WeightedRulePlan::from_ground(program, graph), support),
        Err(Error::Budget) => unlisted(program, support),
        Err(error) => Err(failed(COMPILE)(error)),
    }
}

fn listed(plan: WeightedRulePlan, support: bool) -> Result<Certified, CertifyError> {
    let mut workspace = plan.workspace();
    let certificate = plan.certificate(&mut workspace).map_err(failed(EVALUATE))?;
    plan.verify(&certificate).map_err(rejected(VERIFY))?;
    let document = if support {
        let certificate = plan
            .support_certificate(&workspace)
            .map_err(failed("failed to build support certificate"))?;
        plan.verify_support(&certificate)
            .map_err(rejected(VERIFY_SUPPORT))?;
        serde_json::json!(certificate)
    } else {
        serde_json::json!(certificate)
    };
    Ok(Certified {
        program: plan.source().clone(),
        values: certificate.values,
        certificate: document,
    })
}

fn unlisted(program: Program, support: bool) -> Result<Certified, CertifyError> {
    let plan = OrderedPlan::new(program).map_err(failed(COMPILE))?;
    // The storage of the evaluation is released before the check.
    let mut workspace = plan.workspace();
    let (values, certificate) = if support {
        let certificate = plan.support_certificate(&mut workspace);
        drop(workspace);
        let certificate = certificate.map_err(failed(EVALUATE))?;
        checker::verify_support(plan.source(), &certificate).map_err(rejected(VERIFY_SUPPORT))?;
        let document = serde_json::json!(certificate);
        (certificate.values, document)
    } else {
        let certificate = plan.certificate(&mut workspace);
        drop(workspace);
        let certificate = certificate.map_err(failed(EVALUATE))?;
        checker::verify(plan.source(), &certificate).map_err(rejected(VERIFY))?;
        let document = serde_json::json!(certificate);
        (certificate.values, document)
    };
    Ok(Certified {
        program: plan.into_source(),
        values,
        certificate,
    })
}

#[cfg(test)]
mod tests;
