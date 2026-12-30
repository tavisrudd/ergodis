//! Standard output, where every answer goes, with a closed one noticed.
//!
//! Rust's runtime opens the null device in place of a standard stream that the
//! caller has closed, so that no other file takes its descriptor. A write then
//! succeeds and the answer is lost. This module looks at the descriptor before
//! the runtime starts, and fails the writes instead. A command that writes
//! nothing there does not fail.

use std::io::{self, BufWriter, StdoutLock, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the caller started this process without a standard output.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// The system calls each function listed in this section before `main`.
#[cfg(unix)]
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(not(target_vendor = "apple"), link_section = ".init_array")]
static BEFORE_MAIN: extern "C" fn() = note_closed;

#[cfg(unix)]
extern "C" fn note_closed() {
    // SAFETY: `F_GETFD` takes no argument and only reads the descriptor's
    // flags; on a descriptor that is not open it fails and changes nothing.
    let flags = unsafe { libc::fcntl(libc::STDOUT_FILENO, libc::F_GETFD) };
    CLOSED.store(flags == -1, Ordering::Relaxed);
}

/// The locked standard output. Every write fails when the caller closed it.
pub(crate) struct StandardOutput(StdoutLock<'static>);

pub(crate) fn lock() -> StandardOutput {
    StandardOutput(io::stdout().lock())
}

/// The bytes of a document gathered for one write: the capacity of a pipe on
/// Linux, so a reader that leaves after the first line has room for the rest.
const DOCUMENT_BUFFER: usize = 1 << 16;

/// The locked standard output for one document, written in large parts.
pub(crate) fn buffered() -> BufWriter<StandardOutput> {
    BufWriter::with_capacity(DOCUMENT_BUFFER, lock())
}

fn check_open() -> io::Result<()> {
    match CLOSED.load(Ordering::Relaxed) {
        true => Err(io::Error::other("standard output is closed")),
        false => Ok(()),
    }
}

impl Write for StandardOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        check_open()?;
        self.0.write(bytes)
    }

    // The lock joins a line end to the text before it only here.
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        check_open()?;
        self.0.write_all(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
