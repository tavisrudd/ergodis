use super::super::*;
macro_rules! source_api {
    ($name:ident, $output:ty $(, $arg:ident: $ty:ty)*) => {
        pub(crate) fn $name(input: &[u8], limits: ParityLimits $(, $arg: $ty)*) -> Result<$output, StructuredSatError> {
            let cnf = Cnf::parse(input, limits.input_bytes)
                .map_err(|error| limits.classify_parse_error(error, input.len()))?;
            super::super::$name(&cnf, limits $(, $arg)*)
        }
    };
}
source_api!(certify_parity, Option<ParityCertificate>);
source_api!(
    certify_parity_counted,
    (Option<ParityCertificate>, ParityWork)
);
source_api!(decide_parity, Option<ParityDecision>, mode: ParityProofMode);
source_api!(decide_parity_counted, (Option<ParityDecision>, ParityWork), mode: ParityProofMode);
source_api!(decide_parity_profiled, (Option<ParityDecision>, Option<std::time::Duration>), mode: ParityProofMode);
source_api!(parity_candidate, crate::sat::candidate::Candidate);
source_api!(recognize_parity_part, ParityPart);
pub(crate) fn verify_parity(
    input: &[u8],
    proof: &ParityCertificate,
    limits: ParityLimits,
) -> Result<(), StructuredSatError> {
    let cnf = Cnf::parse(input, limits.input_bytes)?;
    super::super::verify_parity(&cnf, proof, limits)
}
