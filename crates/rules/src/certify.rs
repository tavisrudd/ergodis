//! From a program document to a checked certificate document.

use crate::WeightedRulePlan;
use ergodis_contract::rule_contract::{decode_program, Error};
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

/// Evaluate a `finite-min-plus-rules.v1` document and return its certificate,
/// verified, as JSON. With `support` the certificate is the one-pass support
/// certificate, which names a rule for each derived value.
pub fn certify_json(program: &[u8], support: bool) -> Result<Value, CertifyError> {
    let source = decode_program(program).map_err(failed("invalid finite weighted-rule program"))?;
    let plan =
        WeightedRulePlan::new(source).map_err(failed("failed to compile weighted-rule plan"))?;
    certify(&plan, support).map(|(_, certificate)| certificate)
}

/// The value of every slot of `plan`, and the certificate that the checker
/// accepted for them, as JSON.
pub fn certify(plan: &WeightedRulePlan, support: bool) -> Result<(Vec<u32>, Value), CertifyError> {
    let mut workspace = plan.workspace();
    let certificate = plan
        .certificate(&mut workspace)
        .map_err(failed("failed to evaluate weighted-rule certificate"))?;
    plan.verify(&certificate)
        .map_err(rejected("certificate verification failed"))?;
    if !support {
        let document = serde_json::json!(certificate);
        return Ok((certificate.values, document));
    }
    let certificate = plan
        .support_certificate(&workspace)
        .map_err(failed("failed to build support certificate"))?;
    plan.verify_support(&certificate)
        .map_err(rejected("support certificate verification failed"))?;
    let document = serde_json::json!(certificate);
    Ok((certificate.values, document))
}

#[cfg(test)]
mod tests;
