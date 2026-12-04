//! Descriptor for the historical finite-rules module protocol.

const DESCRIPTOR: &[u8] = br#"{"capability":"finite-rules","schema":"finite-min-plus-rules.v1","semirings":{"bounded-min-plus-u32":{"certificate":"finite-min-plus-certificate.v1","support":"finite-min-plus-support-certificate.v1"},"boolean":{"certificate":"finite-boolean-certificate.v1","support":"finite-boolean-support-certificate.v1"}},"execution_contract":{"version":1,"selector":"u32-le-prefix","readouts":[{"id":1,"name":"evaluate","input_format":"empty.v1","output_format":"finite-min-plus-certificate.v1","effect":"solve","output_max_bytes":1048576},{"id":2,"name":"verify","input_format":"finite-min-plus-certificate.v1","output_format":"verification.v1","effect":"readout","output_max_bytes":64},{"id":3,"name":"support","input_format":"empty.v1","output_format":"finite-min-plus-support-certificate.v1","effect":"readout","output_max_bytes":1048576},{"id":4,"name":"verify-support","input_format":"finite-min-plus-support-certificate.v1","output_format":"verification.v1","effect":"readout","output_max_bytes":64}]}}"#;

/// The provider descriptor bytes returned by the finite-rules module.
pub const fn descriptor() -> &'static [u8] {
    DESCRIPTOR
}
