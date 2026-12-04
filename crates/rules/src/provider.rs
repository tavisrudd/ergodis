//! Compatibility shim for the historical finite-rules module namespace.
//!
//! The C ABI exports are owned by the separate `ergodis-rules-module` crate;
//! this evaluator crate keeps the old descriptor accessor path available.

/// The provider descriptor bytes returned by DESCRIBE.
pub const fn descriptor() -> &'static [u8] {
    crate::provider_descriptor()
}
