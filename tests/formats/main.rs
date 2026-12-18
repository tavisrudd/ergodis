use ergodis_test_alloc as allocation_counter;

#[path = "../support/dense.rs"]
mod dense;
#[path = "../support/capacity_selection.rs"]
mod selection_support;

#[path = "../cli.rs"]
mod cli;
#[path = "../command_io.rs"]
mod command_io;
#[path = "../composition_dense.rs"]
mod composition_dense;
#[path = "../composition_io.rs"]
mod composition_io;
#[path = "../composition_shape.rs"]
mod composition_shape;
#[path = "../error_catalogue.rs"]
mod error_catalogue;
#[path = "../evidence_manifest.rs"]
mod evidence_manifest;
#[path = "../family_dense.rs"]
mod family_dense;
#[path = "../parametric_certificate_python_parity.rs"]
mod parametric_certificate_python_parity;
#[path = "../python_parity.rs"]
mod python_parity;
#[path = "../rpc_jsonl.rs"]
mod rpc_jsonl;
#[path = "../rpc_request_ids.rs"]
mod rpc_request_ids;
#[path = "../rule_answers.rs"]
mod rule_answers;
#[path = "../selection_dense.rs"]
mod selection_dense;
#[cfg(feature = "cli")]
#[path = "../smt_dense.rs"]
mod smt_dense;
#[cfg(feature = "cli")]
#[path = "../smt_stream.rs"]
mod smt_stream;
#[path = "../toolchain_pin.rs"]
mod toolchain_pin;
#[path = "../verifier_boundary.rs"]
mod verifier_boundary;
#[path = "../workspace_validation.rs"]
mod workspace_validation;
