//! Experimental coarse provider ABI. Family schemas are owned by providers.
//! No stability promise; this boundary must never be used per solver state.
use core::ffi::c_void;

pub const ABI: u32 = 1;
/// Bounded cold descriptor envelope, including execution catalog and metadata.
pub const DESCRIPTOR_CAPACITY: usize = 16 * 1024;
/// Optional ABI-v1 EXECUTE readout: four-byte selector input, zero handle,
/// one diagnostic for the immediately preceding failed call on this instance.
pub const DIAGNOSTIC_READOUT_NAME: &str = "last-diagnostic";
pub const DIAGNOSTIC_READOUT_FORMAT: &str = "ergodis-diagnostic.v1";
pub const DIAGNOSTIC_READOUT_MAX_BYTES: usize = 4096;
pub const DESCRIBE: u32 = 0;
pub const PREPARE: u32 = 1;
pub const WORKSPACE: u32 = 2;
pub const EXECUTE: u32 = 3;
pub const RELEASE: u32 = 4;
pub const OK: u32 = 0;
pub const INVALID: u32 = 1;
pub const STALE: u32 = 2;
pub const CAPACITY: u32 = 3;
pub const UNSUPPORTED: u32 = 4;
pub const BUSY: u32 = 5;

/// Buffers are borrowed for one call, cannot overlap, and remain caller-owned.
/// Input/output lengths are bytes. Written is zero on rejection. Instances are
/// exclusively borrowed for each call. No unwinding may cross this boundary.
pub type Invoke =
    unsafe extern "C" fn(*mut c_void, u32, u64, *const u8, u32, *mut u8, u32, *mut u32) -> u32;

/// Header must be checked before accessing function fields. An instance nonce is
/// nonzero and unique for the lifetime of a host process/Worker. Providers bind
/// their local handles to it. Destruction releases all outstanding resources.
#[repr(C)]
pub struct Api {
    pub abi: u32,
    pub size: u32,
    pub create: unsafe extern "C" fn(u32) -> *mut c_void,
    pub invoke: Invoke,
    pub destroy: unsafe extern "C" fn(*mut c_void),
}

#[cfg(feature = "native")]
pub mod native;

pub mod guest;
