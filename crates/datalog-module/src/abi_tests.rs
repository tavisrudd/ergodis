use super::*;
use core::ffi::c_void;

#[test]
fn abi_allocations_are_zeroed_and_round_trip_across_sizes() {
    for len in [0, 1, 64, 4096, 1 << 20] {
        let pointer = ergodis_alloc(len);
        assert!(!pointer.is_null());
        if len > 0 {
            // SAFETY: the allocation is live and has the requested nonzero length.
            assert_eq!(unsafe { pointer.read() }, 0);
            // SAFETY: the last byte is within the allocation.
            assert_eq!(unsafe { pointer.add(len as usize - 1).read() }, 0);
        }
        // SAFETY: free receives the exact pointer/length pair returned above.
        unsafe { ergodis_free(pointer, len) };
    }
}

#[test]
fn descriptor_uses_the_shared_abi_contract() {
    let value: serde_json::Value = serde_json::from_slice(DESCRIPTOR).unwrap();
    assert_eq!(value["capability"], CAPABILITY);
    assert_eq!(value["schema"], SCHEMA);
    let contract: ergodis_modules::native::ExecutionContract =
        serde_json::from_value(value["execution_contract"].clone()).unwrap();
    contract.validate().unwrap();
    let ids: Vec<u32> = contract.readouts.iter().map(|readout| readout.id).collect();
    assert_eq!(ids, (0..=10).collect::<Vec<_>>());
    assert_eq!(
        contract.readouts[0].output_max_bytes,
        Some(MAX_SUMMARY_OUTPUT_BYTES as u32)
    );
    assert_eq!(
        contract.readouts[1].output_max_bytes,
        Some(MAX_RELATION_PAGE_OUTPUT_BYTES as u32)
    );
    assert_eq!(
        contract.readouts[5].output_format,
        ergodis_contract::ranked::RANKED_ROUND_BLOCKS_SCHEMA
    );
    for readout in &contract.readouts[2..5] {
        assert_eq!(
            readout.output_max_bytes,
            Some(MAX_JSON_CERTIFICATE_BYTES as u32)
        );
    }
    assert_eq!(
        contract.readouts[5].output_max_bytes,
        Some(MAX_ROUND_BLOCK_CERTIFICATE_BYTES as u32)
    );
    assert_eq!(
        contract.readouts[6].output_max_bytes,
        Some(MAX_VERIFICATION_OUTPUT_BYTES as u32)
    );
    assert_eq!(
        contract.readouts[7].output_max_bytes,
        Some(MAX_REFUSAL_OUTPUT_BYTES as u32)
    );
    assert_eq!(
        contract.readouts[8].output_max_bytes,
        Some(MAX_VERIFICATION_OUTPUT_BYTES as u32)
    );
    assert_eq!(contract.readouts[7].name, "last-refusal");
    assert_eq!(contract.readouts[9].name, "last-diagnostic");
    assert_eq!(contract.readouts[9].input_format, "empty.v1");
    assert_eq!(
        contract.readouts[9].output_format,
        ergodis_modules::DIAGNOSTIC_READOUT_FORMAT
    );
    assert_eq!(
        contract.readouts[9].output_max_bytes,
        Some(MAX_DIAGNOSTIC_OUTPUT_BYTES as u32)
    );
    assert_eq!(
        value["limits"]["certificate_check_body_bytes_excluding_selector"],
        MAX_VERIFY_INPUT_BYTES
    );
    assert_eq!(
        value["limits"]["max_rows_per_derived_relation"],
        DEFAULT_MAX_ROWS
    );
    assert_eq!(
        value["limits"]["max_requested_rows_per_derived_relation"],
        MAX_REQUESTED_ROWS
    );
    assert_eq!(
        value["limits"]["prepare_request_headroom_bytes"],
        PREPARE_REQUEST_HEADROOM_BYTES
    );
    assert_eq!(
        value["limits"]["program_json_bytes"],
        ergodis_contract::rule_contract::MAX_BYTES
    );
    assert_eq!(
        value["limits"]["prepared_source_bytes"],
        MAX_PREPARED_SOURCE_BYTES
    );
    assert!(value["lifecycle"]["prepare"]
        .as_str()
        .unwrap()
        .contains(PREPARED_REQUEST_SCHEMA));
}

#[test]
fn certificate_outputs_fit_check_and_replay_within_host_io_cap() {
    assert_eq!(MAX_VERIFY_INPUT_BYTES + 4, HOST_IO_MAX_BYTES);
    assert_eq!(
        MAX_JSON_CERTIFICATE_BYTES + 4 + CERTIFICATE_ENVELOPE_HEADROOM_BYTES,
        HOST_IO_MAX_BYTES
    );
    let worst_case_json_byte_array =
        MAX_ROUND_BLOCK_CERTIFICATE_BYTES * 4 + 2 + CERTIFICATE_ENVELOPE_HEADROOM_BYTES;
    assert!(worst_case_json_byte_array + 4 <= HOST_IO_MAX_BYTES);
    let next_raw_byte =
        (MAX_ROUND_BLOCK_CERTIFICATE_BYTES + 1) * 4 + 2 + CERTIFICATE_ENVELOPE_HEADROOM_BYTES;
    assert!(next_raw_byte + 4 > HOST_IO_MAX_BYTES);
}

unsafe fn invoke_for_test(
    context: *mut c_void,
    operation: u32,
    handle: u64,
    input: &[u8],
    output: &mut [u8],
) -> (u32, u32) {
    let mut written = 0;
    // SAFETY: the caller provides a live exclusive context; slices and written are live and disjoint.
    let status = unsafe {
        ergodis_invoke(
            context,
            operation,
            handle,
            input.as_ptr(),
            input.len() as u32,
            output.as_mut_ptr(),
            output.len() as u32,
            &mut written,
        )
    };
    (status, written)
}

#[test]
fn buffer_refusals_retain_the_provider_diagnostic() {
    let context = ergodis_create(73);
    for (length, capacity, expected, reason) in [
        (
            MAX_ABI_INPUT_BYTES as u32 + 1,
            0,
            ergodis_modules::CAPACITY,
            "abi_input_bytes",
        ),
        (
            0,
            MAX_ABI_OUTPUT_BYTES as u32 + 1,
            ergodis_modules::CAPACITY,
            "abi_output_capacity",
        ),
        (1, 0, ergodis_modules::INVALID, "null_nonempty_buffer"),
    ] {
        let mut written = 99;
        // SAFETY: all invalid ranges must be rejected before borrowing; the
        // context and result slot are live and exclusively owned by this test.
        let status = unsafe {
            ergodis_invoke(
                context,
                ergodis_modules::PREPARE,
                0,
                core::ptr::null(),
                length,
                core::ptr::null_mut(),
                capacity,
                &mut written,
            )
        };
        assert_eq!((status, written), (expected, 0));
        let mut bytes = [0; MAX_REFUSAL_OUTPUT_BYTES];
        // SAFETY: the same live context and disjoint buffers are valid for this call.
        let (status, written) = unsafe {
            invoke_for_test(
                context,
                ergodis_modules::EXECUTE,
                0,
                &7_u32.to_le_bytes(),
                &mut bytes,
            )
        };
        assert_eq!(status, ergodis_modules::OK);
        let record: serde_json::Value = serde_json::from_slice(&bytes[..written as usize]).unwrap();
        assert_eq!(record["refusal"]["refusal"]["reason"], reason);
    }
    // SAFETY: this test transfers its unique context ownership back once.
    unsafe { ergodis_destroy(context) };
}

#[test]
fn diagnostic_readout_retries_consumes_once_and_survives_legacy_readout() {
    const DIAGNOSTIC_SELECTOR: [u8; 4] = 9_u32.to_le_bytes();
    const REFUSAL_SELECTOR: [u8; 4] = 7_u32.to_le_bytes();
    let context = ergodis_create(71);
    assert!(!context.is_null());
    let (failure_status, failure_written) =
        // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
        unsafe { invoke_for_test(context, ergodis_modules::PREPARE, 0, b"{}", &mut [0; 8]) };
    assert_eq!(failure_status, ergodis_modules::INVALID);
    assert_eq!(failure_written, 0);

    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (small_status, small_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &DIAGNOSTIC_SELECTOR,
            &mut [0; 1],
        )
    };
    assert_eq!(small_status, ergodis_modules::CAPACITY);
    assert_eq!(small_written, 0);

    let mut refusal_bytes = vec![0; MAX_REFUSAL_OUTPUT_BYTES];
    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (refusal_status, refusal_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &REFUSAL_SELECTOR,
            &mut refusal_bytes,
        )
    };
    assert_eq!(refusal_status, ergodis_modules::OK);
    let refusal: serde_json::Value =
        serde_json::from_slice(&refusal_bytes[..refusal_written as usize]).unwrap();
    assert_eq!(refusal["refusal"]["operation"], "prepare");
    assert_eq!(refusal["refusal"]["status"], ergodis_modules::INVALID);

    let mut diagnostic_bytes = vec![0; MAX_DIAGNOSTIC_OUTPUT_BYTES];
    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (read_status, read_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &DIAGNOSTIC_SELECTOR,
            &mut diagnostic_bytes,
        )
    };
    assert_eq!(read_status, ergodis_modules::OK);
    let diagnostic =
        ergodis_diagnostic::Diagnostic::decode(&diagnostic_bytes[..read_written as usize]).unwrap();
    assert_eq!(diagnostic.code, "ERG.CORE.SOURCE");
    assert_eq!(diagnostic.operation, "prepare");

    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (second_status, second_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &DIAGNOSTIC_SELECTOR,
            &mut diagnostic_bytes,
        )
    };
    assert_eq!(second_status, ergodis_modules::STALE);
    assert_eq!(second_written, 0);

    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let _ = unsafe { invoke_for_test(context, ergodis_modules::PREPARE, 0, b"{}", &mut [0; 8]) };
    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (legacy_status, legacy_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &REFUSAL_SELECTOR,
            &mut [0; MAX_REFUSAL_OUTPUT_BYTES],
        )
    };
    assert_eq!(legacy_status, ergodis_modules::OK);
    assert!(legacy_written > 0);
    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (after_legacy_status, after_legacy_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &DIAGNOSTIC_SELECTOR,
            &mut diagnostic_bytes,
        )
    };
    assert_eq!(after_legacy_status, ergodis_modules::OK);
    assert!(after_legacy_written > 0);
    // SAFETY: this test returns its uniquely owned live context exactly once.
    unsafe { ergodis_destroy(context) };
}

#[test]
fn ordinary_success_clears_the_last_diagnostic() {
    const DIAGNOSTIC_SELECTOR: [u8; 4] = 9_u32.to_le_bytes();
    let context = ergodis_create(72);
    assert!(!context.is_null());
    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let _ = unsafe { invoke_for_test(context, ergodis_modules::PREPARE, 0, b"{}", &mut [0; 8]) };
    let (describe_status, describe_written) =
        // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
        unsafe { invoke_for_test(context, ergodis_modules::DESCRIBE, 0, &[], &mut [0; 8192]) };
    assert_eq!(describe_status, ergodis_modules::OK);
    assert!(describe_written > 0);
    // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
    let (read_status, read_written) = unsafe {
        invoke_for_test(
            context,
            ergodis_modules::EXECUTE,
            0,
            &DIAGNOSTIC_SELECTOR,
            &mut [0; MAX_DIAGNOSTIC_OUTPUT_BYTES],
        )
    };
    assert_eq!(read_status, ergodis_modules::STALE);
    assert_eq!(read_written, 0);
    // SAFETY: this test returns its uniquely owned live context exactly once.
    unsafe { ergodis_destroy(context) };
}

#[test]
fn released_handle_slots_are_recycled_past_max_handle_ids() {
    let context = ergodis_create(73);
    assert!(!context.is_null());
    let program = ergodis_contract::rule_contract::Program {
        schema: ergodis_contract::datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 4,
        relations: vec![
            ergodis_contract::rule_contract::Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            ergodis_contract::rule_contract::Relation {
                name: "reach".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: vec![ergodis_contract::rule_contract::Fact {
            relation: "edge".to_owned(),
            tuple: vec![0, 1],
            cost: 1,
        }],
        rules: ergodis_contract::rule_contract::parse_rules("reach(x,y) :- edge(x,y).").unwrap(),
        symmetries: Vec::new(),
    };
    let source = serde_json::json!({
        "schema": PREPARE_REQUEST_SCHEMA,
        "max_rows": 16,
        "program": program
    });
    let request = serde_json::to_vec(&source).unwrap();
    let mut released_handles = Vec::new();
    for _ in 0..40 {
        let mut out = [0u8; 8];
        // SAFETY: the test owns the live context and supplies disjoint live input and output buffers.
        let (status, written) =
            unsafe { invoke_for_test(context, ergodis_modules::PREPARE, 0, &request, &mut out) };
        assert_eq!(status, ergodis_modules::OK);
        assert_eq!(written, 8);
        let handle = u64::from_le_bytes(out);
        // SAFETY: the test owns the live context and releases its live handle once.
        let (rel_status, _) =
            unsafe { invoke_for_test(context, ergodis_modules::RELEASE, handle, &[], &mut []) };
        assert_eq!(rel_status, ergodis_modules::OK);
        released_handles.push(handle);
    }
    // Every released handle remains permanently stale even after its slot is reused.
    for old_handle in released_handles {
        // SAFETY: the test owns the live context and tests stale handle rejection.
        let (status, _) =
            unsafe { invoke_for_test(context, ergodis_modules::RELEASE, old_handle, &[], &mut []) };
        assert_eq!(status, ergodis_modules::STALE);
    }
    // SAFETY: this test returns its uniquely owned live context exactly once.
    unsafe { ergodis_destroy(context) };
}
