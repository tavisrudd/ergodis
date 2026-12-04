use super::*;
use crate::{Api, ABI};

struct Probe(u32);

impl Module for Probe {
    const MAX_INPUT_BYTES: usize = 8;
    const MAX_OUTPUT_BYTES: usize = 8;
    const MAX_ALLOCATION_BYTES: usize = 16;

    fn new(nonce: u32) -> Self {
        assert_ne!(nonce, u32::MAX, "constructor panic");
        Self(nonce)
    }

    fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32> {
        match operation {
            0 => {
                assert_eq!(handle, u64::from(self.0));
                assert!(input.is_empty());
                assert!(output.is_empty());
                Ok(0)
            }
            1 => panic!("invoke panic"),
            2 => Ok(output.len() + 1),
            crate::EXECUTE => {
                let count = output.first_mut().ok_or(CAPACITY)?;
                *count = count.wrapping_add(1);
                Ok(1)
            }
            _ => Err(crate::UNSUPPORTED),
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        assert_ne!(self.0, u32::MAX - 1, "destructor panic");
    }
}

crate::export_guest!(Probe);
crate::export_guest_repeat!(Probe);

#[test]
fn exported_header_and_empty_null_buffers_round_trip() {
    let api = ergodis_module_v1();
    // SAFETY: the macro exports this live static ABI header.
    let api = unsafe { &*api };
    assert_eq!(api.abi, ABI);
    assert_eq!(api.size as usize, size_of::<Api>());
    assert_eq!(ergodis_abi(), ABI);
    let context = ergodis_create(7);
    let mut written = [u32::MAX; 2];
    let result_slot = written
        .as_mut_ptr()
        .cast::<u8>()
        .wrapping_add(1)
        .cast::<u32>();
    assert!(!result_slot.is_aligned());
    // SAFETY: the context is live; empty null buffers are allowed and the
    // unaligned result slot is four disjoint writable bytes.
    unsafe {
        assert_eq!(
            (api.invoke)(
                context,
                0,
                7,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                result_slot
            ),
            OK
        );
        (api.destroy)(context);
    }
    assert_eq!(
        written
            .into_iter()
            .flat_map(u32::to_ne_bytes)
            .collect::<Vec<_>>(),
        [255, 0, 0, 0, 0, 255, 255, 255]
    );
}

#[test]
fn refusals_and_native_panics_clear_written() {
    let context = ergodis_create(1);
    // Null nonempty buffers and excessive lengths must be rejected without
    // attempting to borrow memory. The last two calls exercise native unwind
    // containment and a provider that overstates its successful output size.
    for (operation, length, capacity, expected) in [
        (0, 1, 0, INVALID),
        (0, 0, 1, INVALID),
        (0, 9, 0, CAPACITY),
        (0, 0, 9, CAPACITY),
        (1, 0, 0, INVALID),
        (2, 0, 0, CAPACITY),
        (4, 0, 0, crate::UNSUPPORTED),
    ] {
        let mut written = 99;
        // SAFETY: empty buffers are allowed; invalid ranges are refused before
        // access, and the context and result slot remain live and disjoint.
        let status = unsafe {
            ergodis_invoke(
                context,
                operation,
                1,
                ptr::null(),
                length,
                ptr::null_mut(),
                capacity,
                &mut written,
            )
        };
        assert_eq!((status, written), (expected, 0));
    }
    let mut written = 99;
    // SAFETY: a null context must be refused before any access.
    unsafe {
        assert_eq!(
            ergodis_invoke(
                ptr::null_mut(),
                0,
                0,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                &mut written
            ),
            INVALID
        );
        assert_eq!(
            ergodis_invoke(
                context,
                0,
                0,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            INVALID
        );
        ergodis_destroy(context);
        ergodis_destroy(ptr::null_mut());
    }
    assert_eq!(written, 0);
    assert!(ergodis_create(0).is_null());
    assert!(ergodis_create(u32::MAX).is_null());
    // SAFETY: the owned context deliberately panics during destruction.
    unsafe { ergodis_destroy(ergodis_create(u32::MAX - 1)) };
}

#[test]
fn repeat_export_preserves_iteration_count_and_clears_refusals() {
    let context = ergodis_create(1);
    let mut output = [0];
    let mut written = 99;
    // SAFETY: the context and disjoint result/output storage belong to this test.
    unsafe {
        assert_eq!(
            ergodis_repeat(
                context,
                0,
                ptr::null(),
                0,
                output.as_mut_ptr(),
                1,
                3,
                &mut written
            ),
            OK
        );
        assert_eq!((output[0], written), (3, 1));
        written = 99;
        assert_eq!(
            ergodis_repeat(
                context,
                0,
                ptr::null(),
                0,
                output.as_mut_ptr(),
                1,
                0,
                &mut written
            ),
            INVALID
        );
        assert_eq!((output[0], written), (3, 0));
        ergodis_destroy(context);
    }
}

#[test]
fn allocation_pairs_are_zeroed_aligned_and_bounded() {
    for length in [0, 1, 7, 8, 9, 16] {
        let buffer = ergodis_alloc(length);
        assert!(!buffer.is_null());
        assert_eq!(buffer.align_offset(align_of::<u64>()), 0);
        // SAFETY: allocation owns at least length bytes; it is returned once.
        unsafe {
            assert!(std::slice::from_raw_parts(buffer, length as usize)
                .iter()
                .all(|&byte| byte == 0));
            ergodis_free(buffer, length);
        }
    }
    assert!(ergodis_alloc(17).is_null());
    assert!(ergodis_alloc(u32::MAX).is_null());
    // SAFETY: null free is a no-op even for an invalid length.
    unsafe { ergodis_free(ptr::null_mut(), u32::MAX) };
}
