//! Operation completion after canonical output, with guarded text presentation.
use crate::{DensePayload, Error, Result, MAX_IDENTIFIER_BYTES};
use std::{cell::Cell, io::Write, marker::PhantomData, rc::Rc};

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Refuse text conversion while this thread owns an unfinished output window.
pub fn require_text_outside_window() -> Result<()> {
    if OPEN.with(Cell::get) {
        Err(Error::Refused(
            "text conversion inside a dense output window",
        ))
    } else {
        Ok(())
    }
}

#[derive(Debug)]
pub struct Publication {
    pub format_id: String,
    pub payload_bytes: u64,
    pub total_bytes: u64,
}

/// A successful write, kept inline until the stop marker so that publishing
/// allocates nothing inside the operation.
struct Written {
    format_id: [u8; MAX_IDENTIFIER_BYTES],
    format_len: usize,
    payload_bytes: u64,
    total_bytes: u64,
}

/// A thread-owned operation. Solving and witness construction precede publish.
/// A failed write or flush cannot produce a completed operation.
pub struct OutputWindow<W: Write> {
    sink: Option<W>,
    publication: Option<Written>,
    failed: bool,
    active: bool,
    owner: PhantomData<Rc<()>>,
}
impl<W: Write> OutputWindow<W> {
    pub fn new(sink: W) -> Result<Self> {
        if OPEN.with(|open| open.replace(true)) {
            return Err(Error::Refused("nested dense output window"));
        }
        Ok(Self {
            sink: Some(sink),
            publication: None,
            failed: false,
            active: true,
            owner: PhantomData,
        })
    }
    /// Access bounded output storage, for example to clear a reused byte buffer.
    /// Mutable access invalidates the previous publication until another flush.
    pub fn sink_mut(&mut self) -> &mut W {
        self.publication = None;
        self.sink.as_mut().unwrap()
    }
    /// Write and flush through the standard writer. Repeated operations may
    /// retain only their last artifact by clearing a reused sink before this call.
    pub fn publish(&mut self, payload: &impl DensePayload) -> Result<()> {
        if self.failed {
            return Err(Error::FailedWrite);
        }
        self.publication = None;
        match crate::write_dense(self.sink.as_mut().unwrap(), payload) {
            Ok(receipt) => {
                let id = receipt.format_id.as_bytes();
                let mut format_id = [0; MAX_IDENTIFIER_BYTES];
                format_id[..id.len()].copy_from_slice(id);
                self.publication = Some(Written {
                    format_id,
                    format_len: id.len(),
                    payload_bytes: receipt.payload_bytes,
                    total_bytes: receipt.total_bytes,
                });
                Ok(())
            }
            Err(error) => {
                self.failed = true;
                Err(error)
            }
        }
    }
    /// Capture the caller's stop marker only after successful output and flush.
    /// The callback can use an operation clock or a synthetic functional marker.
    /// The returned publication record is built after the stop marker.
    pub fn finish<T>(mut self, stop: impl FnOnce() -> T) -> Result<CompletedOutput<W, T>> {
        let written = self
            .publication
            .take()
            .ok_or(Error::Refused("dense output not complete"))?;
        let stopped = stop();
        let id = &written.format_id[..written.format_len];
        let publication = Publication {
            format_id: String::from_utf8_lossy(id).into_owned(),
            payload_bytes: written.payload_bytes,
            total_bytes: written.total_bytes,
        };
        self.active = false;
        OPEN.with(|open| open.set(false));
        Ok(CompletedOutput {
            sink: self.sink.take().unwrap(),
            publication,
            stopped,
        })
    }
}
impl<W: Write> Drop for OutputWindow<W> {
    fn drop(&mut self) {
        if self.active {
            OPEN.with(|open| open.set(false));
        }
    }
}

/// One operation that writes `payload` into a reused byte buffer: the
/// buffer is cleared, written and flushed inside its own window, and `stop`
/// runs only after the flush. Size the buffer with [`crate::artifact_bytes`]
/// before the operation starts so that writing never grows it.
pub fn publish_into<'a, T>(
    buffer: &'a mut Vec<u8>,
    payload: &impl DensePayload,
    stop: impl FnOnce() -> T,
) -> Result<CompletedOutput<&'a mut Vec<u8>, T>> {
    let mut window = OutputWindow::new(buffer)?;
    window.sink_mut().clear();
    window.publish(payload)?;
    window.finish(stop)
}

pub struct CompletedOutput<W, T> {
    pub sink: W,
    pub publication: Publication,
    pub stopped: T,
}
impl<W, T> CompletedOutput<W, T> {
    /// Keep text construction, hashing and independent checking after completion.
    pub fn present<U>(&self, convert: impl FnOnce() -> U) -> Result<U> {
        require_text_outside_window()?;
        Ok(convert())
    }
}

#[cfg(test)]
mod tests;
