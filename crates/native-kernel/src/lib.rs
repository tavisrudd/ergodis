//! Validated virtual vector programs and private native instruction encoding.
#![deny(unsafe_code)]

#[cfg(any(test, all(target_arch = "x86_64", target_os = "linux")))]
mod encode;
mod program;
pub use program::{Assertion, Footprint, Op, Program, Scan, Step};

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[allow(unsafe_code)]
mod memory;
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
pub use memory::{compile, Kernel, Supported};
#[cfg(any(test, not(all(target_arch = "x86_64", target_os = "linux"))))]
mod unavailable;
#[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
pub use unavailable::{compile, Kernel, Supported};

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
mod allocate;
