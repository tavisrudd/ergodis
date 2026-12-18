//! The text of an `smt` script as it arrives.
//!
//! A file is read whole, also one that standard input is redirected from.
//! Other standard input is read on a thread of its own, in the parts the
//! system returns, so that each command can run as soon as it has arrived
//! while the writer waits for its answer, and so that waiting for text stops
//! when the time limit ends.

use anyhow::{Context, Result};
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Instant;

/// Bytes asked for in one read of standard input.
const PART_BYTES: usize = 1 << 16;
/// Parts read ahead of the commands that run; the reading thread waits when
/// this many are waiting, so a fast writer cannot fill memory.
const PARTS_AHEAD: usize = 16;

/// Where the text of a script comes from.
pub(crate) enum Arrival {
    /// The whole text, until it is taken.
    Whole(Option<Vec<u8>>),
    /// Parts read from standard input by another thread.
    Parts {
        parts: Receiver<std::io::Result<Vec<u8>>>,
        /// Parts taken since the deadline passed.
        late: usize,
    },
}

/// What [`Arrival::next`] found.
pub(crate) enum Part {
    /// More of the text.
    Text(Vec<u8>),
    /// The rest of the text, all of it at once.
    Last(Vec<u8>),
    /// The text has ended.
    End,
    /// The time limit ended while no text came.
    Late,
}

impl Arrival {
    /// The text of `path`, or of standard input for `-`; read whole first
    /// when `whole` is true.
    pub(crate) fn open(path: &Path, whole: bool) -> Result<Self> {
        if path != Path::new("-") {
            let bytes = std::fs::read(path)
                .with_context(|| format!("failed to read input file {}", path.display()))?;
            return Ok(Self::Whole(Some(bytes)));
        }
        if whole || stdin_is_file() {
            let mut bytes = Vec::new();
            std::io::stdin()
                .read_to_end(&mut bytes)
                .context("failed to read standard input")?;
            return Ok(Self::Whole(Some(bytes)));
        }
        let (sender, parts) = mpsc::sync_channel(PARTS_AHEAD);
        std::thread::Builder::new()
            .name("smt-input".into())
            .spawn(move || {
                let mut stdin = std::io::stdin().lock();
                let mut buffer = vec![0; PART_BYTES];
                loop {
                    let read = match stdin.read(&mut buffer) {
                        Ok(0) => return,
                        Ok(read) => read,
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => {
                            let _ = sender.send(Err(e));
                            return;
                        }
                    };
                    // Each part holds only the bytes read. The receiver is
                    // gone once the script has ended.
                    if sender.send(Ok(buffer[..read].to_vec())).is_err() {
                        return;
                    }
                }
            })
            .context("failed to start the thread that reads standard input")?;
        Ok(Self::Parts { parts, late: 0 })
    }

    /// The next part of the text, waiting for it until `deadline`. Past the
    /// deadline it takes the parts already read without waiting, at most
    /// [`PARTS_AHEAD`] of them, so that a writer that never stops does not
    /// keep the run going.
    pub(crate) fn next(&mut self, deadline: Option<Instant>) -> Result<Part> {
        let (parts, late) = match self {
            Self::Whole(text) => return Ok(text.take().map_or(Part::End, Part::Last)),
            Self::Parts { parts, late } => (parts, late),
        };
        let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
        let part = match left {
            None => parts.recv().ok(),
            Some(left) if !left.is_zero() => match parts.recv_timeout(left) {
                Ok(part) => Some(part),
                Err(RecvTimeoutError::Timeout) => return Ok(Part::Late),
                Err(RecvTimeoutError::Disconnected) => None,
            },
            Some(_) => match parts.try_recv() {
                Ok(part) if *late < PARTS_AHEAD => {
                    *late += 1;
                    Some(part)
                }
                Ok(_) | Err(TryRecvError::Empty) => return Ok(Part::Late),
                Err(TryRecvError::Disconnected) => None,
            },
        };
        match part {
            None => Ok(Part::End),
            Some(part) => Ok(Part::Text(part.context("failed to read standard input")?)),
        }
    }
}

/// Whether standard input is a regular file, all of which can be read at once.
fn stdin_is_file() -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        let file = std::io::stdin().as_fd().try_clone_to_owned();
        let data = file.and_then(|file| std::fs::File::from(file).metadata());
        data.is_ok_and(|data| data.is_file())
    }
    #[cfg(not(unix))]
    false
}

#[cfg(test)]
#[path = "smt_input/tests.rs"]
mod tests;
