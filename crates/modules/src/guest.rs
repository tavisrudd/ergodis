//! Audited cold guest boundary for native and WebAssembly providers.
//!
//! Hosts own contexts and buffers. These helpers check representable lengths,
//! but cannot validate arbitrary host pointers or recover WebAssembly traps.

use crate::{CAPACITY, INVALID, OK};
use std::{ffi::c_void, panic::AssertUnwindSafe, ptr};

/// A refusal detected before borrowing host buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NullBuffer,
    InputLimit(usize),
    OutputLimit(usize),
}

/// Provider-specific operations behind the shared ABI checks.
pub trait Module: Sized {
    const MAX_INPUT_BYTES: usize;
    const MAX_OUTPUT_BYTES: usize;
    const MAX_ALLOCATION_BYTES: usize;

    fn new(nonce: u32) -> Self;
    fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32>;

    /// Providers may retain a structured diagnostic without borrowing buffers.
    fn refuse(&mut self, _operation: u32, refusal: Refusal) -> u32 {
        match refusal {
            Refusal::NullBuffer => INVALID,
            Refusal::InputLimit(_) | Refusal::OutputLimit(_) => CAPACITY,
        }
    }
}

/// Create a uniquely owned context; zero nonces and native panics return null.
pub fn create<M: Module>(nonce: u32) -> *mut c_void {
    if nonce == 0 {
        return ptr::null_mut();
    }
    std::panic::catch_unwind(|| Box::into_raw(Box::new(M::new(nonce))).cast())
        .unwrap_or(ptr::null_mut())
}

/// Invoke one coarse operation, clearing `written` before every refusal.
///
/// # Safety
/// A nonnull context is live, aligned and exclusively borrowed from `create::<M>`.
/// Nonempty buffers are valid for their lengths and disjoint from each other,
/// context and the four writable bytes at `written`, which may be unaligned.
#[allow(clippy::too_many_arguments)]
pub unsafe fn invoke<M: Module>(
    context: *mut c_void,
    operation: u32,
    handle: u64,
    input: *const u8,
    length: u32,
    output: *mut u8,
    capacity: u32,
    written: *mut u32,
) -> u32 {
    // SAFETY: the caller's context and buffer contract is forwarded unchanged.
    unsafe {
        invoke_with::<M>(
            context,
            operation,
            handle,
            input,
            length,
            output,
            capacity,
            written,
            M::call,
        )
    }
}

/// Run a coarse operation with the shared host-buffer and unwind checks.
///
/// # Safety
/// Context, buffers and `written` obey the storage contract of [`invoke`].
#[allow(clippy::too_many_arguments)]
pub unsafe fn invoke_with<M: Module>(
    context: *mut c_void,
    operation: u32,
    handle: u64,
    input: *const u8,
    length: u32,
    output: *mut u8,
    capacity: u32,
    written: *mut u32,
    call: impl FnOnce(&mut M, u32, u64, &[u8], &mut [u8]) -> Result<usize, u32>,
) -> u32 {
    if written.is_null() {
        return INVALID;
    }
    // SAFETY: the host supplies four writable bytes, with no alignment requirement.
    unsafe { written.write_unaligned(0) };
    if context.is_null()
        || length as usize > isize::MAX as usize
        || capacity as usize > isize::MAX as usize
    {
        return INVALID;
    }
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host exclusively borrows the live context of this module.
        let instance = unsafe { &mut *context.cast::<M>() };
        let refusal = if length as usize > M::MAX_INPUT_BYTES {
            Some(Refusal::InputLimit(length as usize))
        } else if capacity as usize > M::MAX_OUTPUT_BYTES {
            Some(Refusal::OutputLimit(capacity as usize))
        } else if (length != 0 && input.is_null()) || (capacity != 0 && output.is_null()) {
            Some(Refusal::NullBuffer)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            return Err(instance.refuse(operation, refusal));
        }
        // SAFETY: nonempty buffers are live and disjoint by the host contract;
        // all lengths are bounded before slices are formed. Empty slices do not
        // borrow the host's possibly null pointers.
        let input = if length == 0 {
            &[]
        } else {
            // SAFETY: the bounded nonempty input is live and disjoint by the host contract.
            unsafe { std::slice::from_raw_parts(input, length as usize) }
        };
        // SAFETY: same checked lengths and exclusive host-buffer contract as above.
        let output = if capacity == 0 {
            &mut []
        } else {
            // SAFETY: the bounded nonempty output is exclusively borrowed by the host contract.
            unsafe { std::slice::from_raw_parts_mut(output, capacity as usize) }
        };
        call(instance, operation, handle, input, output)
    }));
    match result {
        Ok(Ok(size)) if size <= capacity as usize => {
            // SAFETY: the same writable result slot remains borrowed for this call.
            unsafe { written.write_unaligned(size as u32) };
            OK
        }
        Ok(Ok(_)) => CAPACITY,
        Ok(Err(status)) => status,
        Err(_) => INVALID,
    }
}

/// Release the unique context, accepting null and containing native panics.
///
/// # Safety
/// Context is null or an outstanding `create::<M>` result, transferred once.
pub unsafe fn destroy<M: Module>(context: *mut c_void) {
    if !context.is_null() {
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: the host transfers the original unique allocation back once.
            drop(unsafe { Box::from_raw(context.cast::<M>()) });
        }));
    }
}

/// Allocate zeroed, word-aligned host storage outside any solve loop.
pub fn alloc(length: u32, maximum: usize) -> *mut u8 {
    let Some(words) = allocation_words(length, maximum) else {
        return ptr::null_mut();
    };
    let mut allocation = Vec::new();
    if allocation.try_reserve_exact(words).is_err() {
        return ptr::null_mut();
    }
    allocation.resize(words, 0u64);
    Box::into_raw(allocation.into_boxed_slice()).cast()
}

/// Free host storage; null is a no-op regardless of the supplied length.
///
/// # Safety
/// A nonnull pointer and length exactly match one outstanding `alloc` result
/// with the same maximum. The host transfers sole ownership back once.
pub unsafe fn free(buffer: *mut u8, length: u32, maximum: usize) {
    if buffer.is_null() {
        return;
    }
    let Some(words) = allocation_words(length, maximum) else {
        return;
    };
    // SAFETY: the original length reconstructs the exact word-aligned allocation.
    drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(buffer.cast::<u64>(), words)) });
}

fn allocation_words(length: u32, maximum: usize) -> Option<usize> {
    let length = length as usize;
    (length <= maximum && length <= isize::MAX as usize - 7).then(|| length.max(8).div_ceil(8))
}

/// Export the ABI-v1 symbols and header for one [`guest::Module`](Module).
#[macro_export]
macro_rules! export_guest {
    ($module:ty) => {
        #[no_mangle]
        pub extern "C" fn ergodis_create(nonce: u32) -> *mut ::std::ffi::c_void {
            $crate::guest::create::<$module>(nonce)
        }

        /// # Safety
        /// Context and disjoint borrowed buffers obey the guest invoke contract.
        #[no_mangle]
        pub unsafe extern "C" fn ergodis_invoke(
            context: *mut ::std::ffi::c_void,
            operation: u32,
            handle: u64,
            input: *const u8,
            length: u32,
            output: *mut u8,
            capacity: u32,
            written: *mut u32,
        ) -> u32 {
            // SAFETY: the host supplies the documented guest buffers and context.
            unsafe {
                $crate::guest::invoke::<$module>(
                    context, operation, handle, input, length, output, capacity, written,
                )
            }
        }

        /// # Safety
        /// Context is null or the uniquely owned result of ergodis_create.
        #[no_mangle]
        pub unsafe extern "C" fn ergodis_destroy(context: *mut ::std::ffi::c_void) {
            // SAFETY: the host transfers unique context ownership back once.
            unsafe { $crate::guest::destroy::<$module>(context) }
        }

        #[no_mangle]
        pub extern "C" fn ergodis_module_v1() -> *const $crate::Api {
            static API: $crate::Api = $crate::Api {
                abi: $crate::ABI,
                size: ::std::mem::size_of::<$crate::Api>() as u32,
                create: ergodis_create,
                invoke: ergodis_invoke,
                destroy: ergodis_destroy,
            };
            &API
        }

        #[no_mangle]
        pub extern "C" fn ergodis_abi() -> u32 {
            $crate::ABI
        }

        #[no_mangle]
        pub extern "C" fn ergodis_alloc(length: u32) -> *mut u8 {
            $crate::guest::alloc(
                length,
                <$module as $crate::guest::Module>::MAX_ALLOCATION_BYTES,
            )
        }

        /// # Safety
        /// Buffer is null or an exact outstanding ergodis_alloc pointer/length pair.
        #[no_mangle]
        pub unsafe extern "C" fn ergodis_free(buffer: *mut u8, length: u32) {
            // SAFETY: the host returns the exact uniquely owned allocation.
            unsafe {
                $crate::guest::free(
                    buffer,
                    length,
                    <$module as $crate::guest::Module>::MAX_ALLOCATION_BYTES,
                )
            }
        }
    };
}

/// Export optional repeated EXECUTE calls through the shared checked boundary.
#[macro_export]
macro_rules! export_guest_repeat {
    ($module:ty) => {
        /// # Safety
        /// Context and disjoint borrowed buffers obey the guest invoke contract.
        #[no_mangle]
        pub unsafe extern "C" fn ergodis_repeat(
            context: *mut ::std::ffi::c_void,
            handle: u64,
            input: *const u8,
            length: u32,
            output: *mut u8,
            capacity: u32,
            iterations: u32,
            written: *mut u32,
        ) -> u32 {
            // SAFETY: the host supplies the same storage as an ordinary invoke.
            unsafe {
                $crate::guest::invoke_with::<$module>(
                    context,
                    $crate::EXECUTE,
                    handle,
                    input,
                    length,
                    output,
                    capacity,
                    written,
                    |instance, operation, handle, input, output| {
                        if iterations == 0 {
                            return Err($crate::INVALID);
                        }
                        let mut size = 0;
                        for _ in 0..iterations {
                            size =
                                ::std::hint::black_box(<$module as $crate::guest::Module>::call(
                                    instance,
                                    operation,
                                    handle,
                                    ::std::hint::black_box(input),
                                    output,
                                )?);
                        }
                        Ok(size)
                    },
                )
            }
        }
    };
}

#[cfg(test)]
mod tests;
