#![forbid(unsafe_code)]

//! Versioned native and WebAssembly module provider for finite weighted rules.
//!
//! The evaluator and its direct API live in `ergodis-rules`; this crate owns
//! the common module ABI entry points and the finite-rules selector protocol.

pub mod provider;

pub use provider::descriptor as provider_descriptor;
