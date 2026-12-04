//! Operation completion after canonical output, with guarded text presentation.
use crate::{DensePayload, Error, Result};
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

/// A thread-owned operation. Solving and witness construction precede publish.
/// A failed write or flush cannot produce a completed operation.
pub struct OutputWindow<W: Write> {
    sink: Option<W>,
    publication: Option<Publication>,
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
                self.publication = Some(Publication {
                    format_id: receipt.format_id.to_owned(),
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
    pub fn finish<T>(mut self, stop: impl FnOnce() -> T) -> Result<CompletedOutput<W, T>> {
        let publication = self
            .publication
            .take()
            .ok_or(Error::Refused("dense output not complete"))?;
        let stopped = stop();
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
