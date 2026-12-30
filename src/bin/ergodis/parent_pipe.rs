//! End the process when its caller ends, through a pipe that only the caller writes.
//!
//! A caller that runs the command as a child process, such as the Python
//! package, opens a pipe, keeps its write end, and passes the read end's
//! descriptor with `--parent-pipe`. Nothing is ever written to it. When the
//! caller exits, however it is killed, the system closes the write end, a read
//! of the pipe returns end of file, and the command exits instead of solving
//! for no one. This works wherever pipes do, unlike Linux's parent-death
//! signal.

use anyhow::{Context, Result};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::sync::atomic::{AtomicBool, Ordering};

/// The exit status when the caller has gone; no one is left to read it.
const CALLER_GONE: i32 = 125;

/// Whether [`watch`] has started.
static WATCHED: AtomicBool = AtomicBool::new(false);

/// Whether a caller runs this process as its child and watches it.
pub(crate) fn is_watched() -> bool {
    WATCHED.load(Ordering::Relaxed)
}

/// Start a thread that exits the process once the pipe at `descriptor` is closed.
pub(crate) fn watch(descriptor: u32) -> Result<()> {
    let pipe = adopt(descriptor)?;
    std::thread::Builder::new()
        .name("parent-pipe".into())
        .spawn(move || wait_for_close(pipe))
        .context("failed to start the thread that watches --parent-pipe")?;
    WATCHED.store(true, Ordering::Relaxed);
    Ok(())
}

/// Take the pipe at `descriptor` as this process's own, on a descriptor
/// that processes this one starts do not inherit, and close `descriptor`.
#[cfg(unix)]
fn adopt(descriptor: u32) -> Result<File> {
    use std::os::fd::{FromRawFd, RawFd};
    use std::os::unix::fs::FileTypeExt;

    anyhow::ensure!(
        descriptor > 2,
        "--parent-pipe {descriptor} is a standard stream, which the command reads or \
         writes; pass a descriptor above 2"
    );
    // The descriptor's own name is stat'ed, not opened: opening a pipe's
    // name waits for a writer, which is gone once the caller is.
    let kind = std::fs::metadata(format!("/dev/fd/{descriptor}"))
        .with_context(|| format!("--parent-pipe {descriptor} is not an open descriptor"))?
        .file_type();
    anyhow::ensure!(
        kind.is_fifo(),
        "--parent-pipe {descriptor} is not a pipe; pass the read end of a pipe whose \
         write end the caller keeps"
    );
    let raw = RawFd::try_from(descriptor)
        .with_context(|| format!("--parent-pipe {descriptor} is not an open descriptor"))?;
    // SAFETY: `raw` is open, as the stat above shows, and above 2, so it is
    // not a standard stream, the only descriptors that the command uses
    // without opening them itself. Nothing else in the process holds it, so
    // this `File` is its only owner and closes it once, when dropped below.
    let inherited = unsafe { File::from_raw_fd(raw) };
    // The duplicate is close-on-exec; the inherited descriptor, which is
    // not, is closed when `inherited` is dropped.
    inherited
        .try_clone()
        .with_context(|| format!("--parent-pipe {descriptor} cannot be duplicated"))
}

#[cfg(not(unix))]
fn adopt(_descriptor: u32) -> Result<File> {
    anyhow::bail!("--parent-pipe is supported only on Unix-like systems")
}

/// Block until the pipe reports end of file or fails, then exit.
fn wait_for_close(mut pipe: File) {
    let mut byte = [0_u8; 1];
    loop {
        match pipe.read(&mut byte) {
            // Bytes are not expected, and do not mean the caller has gone.
            Ok(1..) => continue,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Ok(0) | Err(_) => break,
        }
    }
    std::process::exit(CALLER_GONE);
}
