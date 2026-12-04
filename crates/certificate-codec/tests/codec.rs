#[path = "support/mod.rs"]
mod support;

#[test]
fn round_trip() {
    support::round_trip();
}

#[test]
fn malformed_frames() {
    support::malformed_frames();
}

#[test]
fn registration_and_source() {
    support::registration_and_source();
}

#[test]
fn resource_limits() {
    support::resource_limits();
}

#[test]
fn short_io_and_flush() {
    support::short_io_and_flush();
}

#[test]
fn producer_length_failures() {
    support::producer_length_failures();
}

#[test]
fn decoder_contracts() {
    support::decoder_contracts();
}

#[test]
fn identifier_boundaries() {
    support::identifier_boundaries();
}

#[test]
fn typed_payload() {
    support::typed_payload();
}

#[test]
fn narrow_signed_json() {
    support::narrow_signed_json();
}

#[test]
fn unexpected_original_source() {
    support::unexpected_original_source();
}
