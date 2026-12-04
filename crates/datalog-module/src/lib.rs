//! Coarse Datalog provider for the version-1 executable-module ABI.
//!
//! The C boundary is an operation boundary, never a solver-loop callback.
//! Source admission, workspace reservation, execution, certificate encoding,
//! and checking happen only on explicit host calls.

mod protocol;
mod refusal;
pub mod repair;

use protocol::{Object, ProgramPlan};
use refusal::{Fault, RefusalRecord};
use std::sync::Arc;

pub const CAPABILITY: &str = "finite.datalog";
pub const SCHEMA: &str = "finite-boolean-datalog-rules.v1";
/// Row bound of each derived relation when PREPARE receives a bare program.
pub const DEFAULT_MAX_ROWS: u32 = 4096;
/// Largest row bound a prepare request may ask for: the evaluator's own
/// ceiling. The plan still presizes its whole workspace before evaluation, and
/// WORKSPACE refuses any reservation above
/// [`MAX_WORKSPACE_RESERVATION_BYTES`] before allocating it.
pub const MAX_REQUESTED_ROWS: u32 = ergodis_rules::demand::MAX_ROWS;
/// Schema of the PREPARE envelope that carries a program and its row bound.
pub const PREPARE_REQUEST_SCHEMA: &str = "datalog-prepare-request.v1";
/// Tag of the PREPARE input that carries a prepared source: the tag's bytes,
/// a zero byte, the per-relation row bound as a little-endian `u32`, then the
/// canonical encoding of the source (`datalog::encode_prepared`).
pub const PREPARED_REQUEST_SCHEMA: &str = "datalog-prepared-request.v1";
/// Largest prepared encoding a prepared request may carry. Decoding holds
/// several times the encoding while it admits the source, so the limit keeps
/// that transient memory well inside a browser instance.
pub const MAX_PREPARED_SOURCE_BYTES: usize = 8 * 1024 * 1024;
/// Bytes a prepare request may add around a program of at most
/// `rule_contract::MAX_BYTES`.
pub const PREPARE_REQUEST_HEADROOM_BYTES: usize = 256;
/// Maximum Demand reservation held by one provider instance, not a process RSS bound.
pub const MAX_WORKSPACE_RESERVATION_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum bytes the public native and JavaScript hosts allow for one I/O buffer.
pub const HOST_IO_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Backward-compatible name for the public output and allocation cap.
pub const MAX_OUTPUT_BYTES: usize = HOST_IO_MAX_BYTES;
/// Execute JSON body cap; excludes the four-byte selector prefix.
pub const MAX_VERIFY_INPUT_BYTES: usize = HOST_IO_MAX_BYTES - 4;
/// Headroom reserved for the format and record fields around a JSON certificate.
pub const CERTIFICATE_ENVELOPE_HEADROOM_BYTES: usize = 4096;
/// Largest JSON certificate that fits with an exact-check or replay envelope.
pub const MAX_JSON_CERTIFICATE_BYTES: usize =
    HOST_IO_MAX_BYTES - 4 - CERTIFICATE_ENVELOPE_HEADROOM_BYTES;
/// Largest raw round-block artifact whose JSON byte-array check fits the host.
pub const MAX_ROUND_BLOCK_CERTIFICATE_BYTES: usize =
    (HOST_IO_MAX_BYTES - 4 - CERTIFICATE_ENVELOPE_HEADROOM_BYTES - 2) / 4;
pub const MAX_SUMMARY_OUTPUT_BYTES: usize = 65_536;
pub const MAX_RELATION_PAGE_OUTPUT_BYTES: usize = 262_144;
pub const MAX_VERIFICATION_OUTPUT_BYTES: usize = 4096;
pub const MAX_REFUSAL_OUTPUT_BYTES: usize = 4096;
pub const MAX_DIAGNOSTIC_OUTPUT_BYTES: usize = ergodis_modules::DIAGNOSTIC_READOUT_MAX_BYTES;
pub const MAX_HANDLE_IDS: usize = 32;

const MAX_ABI_INPUT_BYTES: usize = HOST_IO_MAX_BYTES;
const MAX_ABI_OUTPUT_BYTES: usize = HOST_IO_MAX_BYTES;

const DESCRIPTOR: &[u8] = br#"{
  "capability":"finite.datalog",
  "schema":"finite-boolean-datalog-rules.v1",
  "execution_contract":{
    "version":1,
    "selector":"u32-le-prefix",
    "readouts":[
      {"id":0,"name":"evaluate-summary","input_format":"empty.v1","output_format":"datalog-result-summary.v1","output_max_bytes":65536,"effect":"advance"},
      {"id":1,"name":"relation-page","input_format":"datalog-relation-page-request.v1","output_format":"datalog-relation-page.v1","output_max_bytes":262144,"effect":"readout"},
      {"id":2,"name":"derivation-certificate","input_format":"empty.v1","output_format":"finite-boolean-derivation-certificate.v1","output_max_bytes":33550332,"effect":"readout"},
      {"id":3,"name":"ranked-certificate","input_format":"empty.v1","output_format":"finite-boolean-ranked-certificate.v1","output_max_bytes":33550332,"effect":"readout"},
      {"id":4,"name":"ranked-runs-certificate","input_format":"empty.v1","output_format":"finite-boolean-ranked-runs-certificate.v1","output_max_bytes":33550332,"effect":"readout"},
      {"id":5,"name":"ranked-round-blocks-certificate","input_format":"empty.v1","output_format":"finite-boolean-ranked-round-blocks.v1","output_max_bytes":8387582,"effect":"readout"},
      {"id":6,"name":"check-certificate","input_format":"datalog-certificate-check.v1","output_format":"finite-boolean-datalog-verification.v1","output_max_bytes":4096,"effect":"readout"},
      {"id":7,"name":"last-refusal","input_format":"empty.v1","output_format":"datalog-module-refusal.v1","output_max_bytes":4096,"effect":"readout"},
      {"id":8,"name":"replay-record","input_format":"datalog-verification-replay.v1","output_format":"datalog-replay-result.v1","output_max_bytes":4096,"effect":"readout"},
      {"id":9,"name":"last-diagnostic","input_format":"empty.v1","output_format":"ergodis-diagnostic.v1","output_max_bytes":4096,"effect":"readout"},
      {"id":10,"name":"checked-repair","input_format":"datalog-repair-policy.v1","output_format":"datalog-checked-repair.v1","output_max_bytes":4096,"effect":"readout"}
    ]
  },
  "limits":{
    "program_json_bytes":1048576,
    "prepared_source_bytes":8388608,
    "certificate_check_body_bytes_excluding_selector":33554428,
    "json_certificate_output_bytes":33550332,
    "ranked_round_blocks_output_bytes":8387582,
    "max_rows_per_derived_relation":4096,
    "max_requested_rows_per_derived_relation":16777216,
    "prepare_request_headroom_bytes":256,
    "max_workspace_reservation_bytes_per_instance":67108864,
    "max_output_bytes":33554432,
    "max_relation_page_rows":256,
    "max_handle_ids_per_instance":32,
    "verifier_direct_entries_per_table":65536
  },
  "lifecycle":{
    "prepare":"PREPARE takes a program, a datalog-prepare-request.v1 envelope naming the program and its per-relation max_rows, or a datalog-prepared-request.v1 binary request (the tag, a zero byte, max_rows as a little-endian u32, then the canonical prepared encoding), and returns a source-bound plan handle",
    "workspace":"WORKSPACE reserves storage for the prepared plan",
    "evaluate":"EXECUTE selector 0 evaluates once per workspace and returns only a compact summary; retries reuse the completed result",
    "pages":"EXECUTE selector 1 reads at most 256 rows from an evaluated relation",
    "release":"RELEASE invalidates one nonce-bound handle; a plan is BUSY while one of its workspaces remains live"
  }
}"#;

struct Entry {
    id: u32,
    object: Option<Object>,
}

/// One host-owned instance. All mutable access occurs through the ABI's
/// exclusive-call contract; it is not shared across concurrent calls.
struct Instance {
    nonce: u32,
    next_id: u32,
    entries: Vec<Entry>,
    workspace_reservation_bytes: u64,
    last_refusal: Option<RefusalRecord>,
    last_diagnostic: Option<ergodis_diagnostic::Diagnostic>,
}

impl Instance {
    fn new(nonce: u32) -> Self {
        Self {
            nonce,
            next_id: 1,
            entries: Vec::new(),
            workspace_reservation_bytes: 0,
            last_refusal: None,
            last_diagnostic: None,
        }
    }

    fn operation_name(operation: u32, input: &[u8]) -> String {
        if operation == ergodis_modules::EXECUTE && input.len() >= 4 {
            let selector = u32::from_le_bytes([input[0], input[1], input[2], input[3]]);
            format!("execute:{selector}")
        } else {
            match operation {
                ergodis_modules::DESCRIBE => "describe".into(),
                ergodis_modules::PREPARE => "prepare".into(),
                ergodis_modules::WORKSPACE => "workspace".into(),
                ergodis_modules::EXECUTE => "execute".into(),
                ergodis_modules::RELEASE => "release".into(),
                _ => format!("operation:{operation}"),
            }
        }
    }

    fn record_fault(&mut self, operation: u32, input: &[u8], fault: Fault) -> u32 {
        let status = fault.status;
        if preserves_last_diagnostic(operation, input) {
            return status;
        }
        let operation_name = Self::operation_name(operation, input);
        self.last_diagnostic = fault
            .diagnostic(&operation_name)
            .filter(|diagnostic| diagnostic.encode().is_ok());
        self.last_refusal = Some(RefusalRecord::new(operation_name, fault));
        status
    }

    fn insert(&mut self, object: Object) -> Result<u64, Fault> {
        let reusable = self.entries.iter().position(|entry| entry.object.is_none());
        if reusable.is_none() && self.entries.len() >= MAX_HANDLE_IDS {
            return Err(Fault::capacity(
                "handle_id_limit",
                MAX_HANDLE_IDS as u64,
                self.entries.len() as u64 + 1,
            ));
        }
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or_else(|| {
            Fault::capacity(
                "handle_identity_exhausted",
                u32::MAX.into(),
                u32::MAX.into(),
            )
        })?;
        if let Some(slot) = reusable {
            self.entries[slot] = Entry {
                id,
                object: Some(object),
            };
        } else {
            self.entries.try_reserve(1).map_err(|_| {
                Fault::capacity(
                    "handle_table_reservation",
                    MAX_HANDLE_IDS as u64,
                    self.entries.len() as u64 + 1,
                )
            })?;
            self.entries.push(Entry {
                id,
                object: Some(object),
            });
        }
        Ok((u64::from(self.nonce) << 32) | u64::from(id))
    }

    fn slot_index(&self, handle: u64) -> Result<usize, Fault> {
        let nonce = (handle >> 32) as u32;
        let id = handle as u32;
        if nonce != self.nonce || id == 0 {
            return Err(Fault::stale_handle(handle));
        }
        self.entries
            .iter()
            .position(|entry| entry.id == id && entry.object.is_some())
            .ok_or_else(|| Fault::stale_handle(handle))
    }

    fn plan_for_handle(&self, handle: u64) -> Result<Arc<ProgramPlan>, Fault> {
        let index = self.slot_index(handle)?;
        match self.entries[index].object.as_ref() {
            Some(Object::Plan(plan)) => Ok(Arc::clone(plan)),
            Some(Object::Workspace(workspace)) => Ok(Arc::clone(&workspace.plan)),
            None => Err(Fault::stale_handle(handle)),
        }
    }

    fn release(&mut self, handle: u64) -> Result<(), Fault> {
        let index = self.slot_index(handle)?;
        match self.entries[index].object.as_ref() {
            Some(Object::Plan(plan))
                if self.entries.iter().any(|entry| {
                    matches!(entry.object.as_ref(), Some(Object::Workspace(workspace)) if Arc::ptr_eq(plan, &workspace.plan))
                }) =>
            {
                return Err(Fault::busy("plan_has_live_workspaces"));
            }
            Some(Object::Workspace(workspace)) => {
                self.workspace_reservation_bytes = self
                    .workspace_reservation_bytes
                    .saturating_sub(workspace.reserved_bytes);
            }
            _ => {}
        }
        self.entries[index].object = None;
        Ok(())
    }
}

fn preserves_last_diagnostic(operation: u32, input: &[u8]) -> bool {
    operation == ergodis_modules::EXECUTE
        && input.len() >= 4
        && matches!(
            u32::from_le_bytes([input[0], input[1], input[2], input[3]]),
            protocol::LAST_REFUSAL | protocol::LAST_DIAGNOSTIC
        )
}

impl ergodis_modules::guest::Module for Instance {
    const MAX_INPUT_BYTES: usize = MAX_ABI_INPUT_BYTES;
    const MAX_OUTPUT_BYTES: usize = MAX_ABI_OUTPUT_BYTES;
    const MAX_ALLOCATION_BYTES: usize = MAX_ABI_OUTPUT_BYTES;

    fn new(nonce: u32) -> Self {
        Instance::new(nonce)
    }

    fn refuse(&mut self, operation: u32, refusal: ergodis_modules::guest::Refusal) -> u32 {
        use ergodis_modules::guest::Refusal;
        let fault = match refusal {
            Refusal::InputLimit(length) => {
                Fault::capacity("abi_input_bytes", MAX_ABI_INPUT_BYTES as u64, length as u64)
            }
            Refusal::OutputLimit(capacity) => Fault::capacity(
                "abi_output_capacity",
                MAX_ABI_OUTPUT_BYTES as u64,
                capacity as u64,
            ),
            Refusal::NullBuffer => Fault::protocol("null_nonempty_buffer"),
        };
        self.record_fault(operation, &[], fault)
    }

    fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32> {
        if matches!(
            operation,
            ergodis_modules::PREPARE | ergodis_modules::WORKSPACE
        ) && output.len() < 8
        {
            return Err(self.record_fault(
                operation,
                input,
                Fault::capacity("handle_output_bytes", 8, output.len() as u64),
            ));
        }
        let processed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            protocol::dispatch(self, operation, handle, input)
        }));
        let result = match processed {
            Ok(Ok(result)) => result,
            Ok(Err(fault)) => return Err(self.record_fault(operation, input, fault)),
            Err(_) => {
                return Err(self.record_fault(
                    operation,
                    input,
                    Fault::protocol("provider_internal_panic"),
                ))
            }
        };
        if result.bytes.len() > MAX_OUTPUT_BYTES {
            let observed = result.bytes.len();
            return Err(self.record_fault(
                operation,
                input,
                Fault::capacity("response_bytes", MAX_OUTPUT_BYTES as u64, observed as u64),
            ));
        }
        if result.bytes.len() > output.len() {
            let required = result.bytes.len();
            if result.diagnostic_effect == protocol::DiagnosticEffect::Clear {
                return Err(self.record_fault(
                    operation,
                    input,
                    Fault::capacity(
                        "response_buffer_bytes",
                        output.len() as u64,
                        required as u64,
                    ),
                ));
            }
            // The refusal remains available for a larger retry.
            return Err(ergodis_modules::CAPACITY);
        }
        output[..result.bytes.len()].copy_from_slice(&result.bytes);
        if result.consume_last_refusal {
            self.last_refusal = None;
        }
        match result.diagnostic_effect {
            protocol::DiagnosticEffect::Clear | protocol::DiagnosticEffect::Consume => {
                self.last_diagnostic = None;
            }
            protocol::DiagnosticEffect::Preserve => {}
        }
        Ok(result.bytes.len())
    }
}

ergodis_modules::export_guest!(Instance);

#[cfg(test)]
mod abi_tests;
