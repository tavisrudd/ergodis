//! A script run one command at a time as its text arrives.
//!
//! [`SmtStream`] keeps one [`Reader`] for the whole text and reads each
//! complete command once it has arrived, so node ids and byte offsets count
//! from the start of the text and an error marks the same places as in a
//! script given whole. A command runs when its closing bracket arrives; its
//! responses go to the caller before the next command is read.

use super::lower::{Carry, Lowering};
use super::reader::{CommandEnds, ReadError, ReadErrorCode, Reader, NONE};
use super::refusal::{Refusal, SmtError};
use super::symbols::POOL;
use super::{Commands, SmtCheck, SmtSession};
use ergodis_report::{Diagnostic, SCRIPT};

/// Whether a stream takes more text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtFlow {
    /// The script goes on.
    More,
    /// The script ran `exit`, so the rest of the text is not read.
    Exited,
    /// `print` asked to stop, so the commands after the one that printed do
    /// not run.
    Stopped,
}

/// A script given to an [`SmtSession`] in parts, as its text arrives: each
/// command runs as soon as it is complete. Every part follows the ones
/// before, and the parts together are one script, so a name declared in one
/// part is known in the next and an error marks its place in the whole
/// text. A command uses only the text up to its end, so the answers and
/// errors are those of the whole script given at once, whatever the parts.
///
/// A mistake or a limit stops the script, as it does in
/// [`SmtSession::run_script`]; the stream then takes no more text. Unlike
/// there, the commands before a mistake in reading run first, because they
/// arrived before it, and the error of a script given in parts has only its
/// first mistake, because the text after it may still have to arrive.
pub struct SmtStream<'s> {
    session: &'s mut SmtSession,
    /// The text so far.
    text: Vec<u8>,
    /// The end of the text given to the reader; every command before it has
    /// run.
    read: usize,
    /// The end of the complete commands in the text.
    complete: usize,
    /// Where complete commands end, scanned up to the end of the text.
    ends: CommandEnds,
    rd: Reader,
    /// What lowering keeps from one part to the next; taken while a part
    /// runs.
    carry: Option<Carry>,
    /// The last command run, or [`NONE`].
    last: u32,
    /// The responses so far, each followed by a newline, for the report of
    /// a command that is refused.
    output: String,
    /// Whether the script ran `exit` or stopped at an error.
    ended: bool,
    /// Whether the whole text came in one part, so that its expansion
    /// allowance is that of the whole script, as when it is read at once.
    whole: bool,
    /// Whether the text was given to [`SmtStream::end`] alone. Only then does
    /// an error list more than the first mistake.
    at_once: bool,
}

impl SmtSession {
    /// Start a script that arrives in parts; see [`SmtStream`].
    pub fn stream(&mut self) -> SmtStream<'_> {
        self.syms.begin_script();
        let carry = Carry::new(std::mem::take(&mut self.templates));
        SmtStream {
            session: self,
            text: Vec::new(),
            read: 0,
            complete: 0,
            ends: CommandEnds::default(),
            rd: Reader::empty(),
            carry: Some(carry),
            last: NONE,
            output: String::new(),
            ended: false,
            whole: false,
            at_once: false,
        }
    }
}

impl SmtStream<'_> {
    /// Add `bytes` to the text and run every command they complete, giving
    /// each response to `print` as it is made and each `check-sat` to
    /// `on_check`, as [`SmtSession::run_script_with`] does. When `print`
    /// returns `false`, as when no one reads the responses any more, the
    /// script stops after that command with [`SmtFlow::Stopped`].
    pub fn give(
        &mut self,
        bytes: &[u8],
        print: &mut dyn FnMut(&str) -> bool,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<SmtFlow, SmtError> {
        if self.ended {
            return Ok(SmtFlow::Exited);
        }
        let start = self.text.len();
        self.text.extend_from_slice(bytes);
        if let Some(end) = self.ends.scan(&self.text[start..]) {
            self.complete = start + end;
        }
        self.run(self.complete, print, on_check)
    }

    /// Add `last`, the end of the text, run the commands left, and report
    /// a command that the text leaves open. A text given whole needs no
    /// [`SmtStream::give`].
    pub fn end(
        &mut self,
        last: Vec<u8>,
        print: &mut dyn FnMut(&str) -> bool,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<SmtFlow, SmtError> {
        if self.ended {
            return Ok(SmtFlow::Exited);
        }
        self.at_once = self.text.is_empty();
        match self.at_once {
            // A text given whole is kept as it is.
            true => self.text = last,
            false => self.text.extend_from_slice(&last),
        }
        self.whole = self.read == 0;
        self.complete = self.text.len();
        let flow = self.run(self.complete, print, on_check);
        self.ended = true;
        flow
    }

    /// Stop the script because its time ran out while it waited for text.
    pub fn time_out(&mut self) -> SmtError {
        self.ended = true;
        self.stopped(SmtError::late(self.text.len()))
    }

    /// The text given so far, for showing the place of an error.
    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// The responses so far, each followed by a newline.
    pub fn output(&self) -> &str {
        &self.output
    }

    /// Read and run the commands in `text[read..upto]`.
    fn run(
        &mut self,
        upto: usize,
        print: &mut dyn FnMut(&str) -> bool,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<SmtFlow, SmtError> {
        if upto == self.read {
            return Ok(SmtFlow::More);
        }
        // Text that is not UTF-8 stops the script where it starts; the
        // commands that end before it still run.
        let (end, not_text) = match std::str::from_utf8(&self.text[self.read..upto]) {
            Ok(_) => (upto, None),
            Err(e) => {
                let at = self.read + e.valid_up_to();
                let before = CommandEnds::default().scan(&self.text[self.read..at]);
                (self.read + before.unwrap_or(0), Some(at))
            }
        };
        let flow = self.run_read(end, print, on_check);
        match (flow, not_text) {
            (Ok(SmtFlow::More), Some(at)) => {
                self.ended = true;
                let diagnostic = Diagnostic::not_utf8("not-text", SCRIPT, &self.text, at);
                let mut report: ergodis_report::Report = diagnostic.into();
                report.output = self.output.clone();
                Err(SmtError {
                    reason: Refusal::NotUtf8,
                    offset: Some(at as u32),
                    report,
                    excerpt_end: self.item_end(at) as u32,
                })
            }
            (flow, _) => flow,
        }
    }

    /// Read and run the commands in `text[read..end]`, which is UTF-8.
    fn run_read(
        &mut self,
        end: usize,
        print: &mut dyn FnMut(&str) -> bool,
        on_check: &mut dyn FnMut(&SmtCheck<'_>),
    ) -> Result<SmtFlow, SmtError> {
        let src = &self.text[..end];
        // The reader's offsets are 32-bit, as for a script read at once; a
        // command still open at this size gets the same error.
        if end >= POOL as usize {
            self.ended = true;
            let code = ReadErrorCode::SourceTooLarge;
            let e = ReadError { code, offset: 0 };
            return Err(self.stopped(SmtError::unread(&self.rd, as_text(src), e)));
        }
        let from = self.read;
        self.read = end;
        let read = match from {
            // The first part, which is the whole text of a file, is read as
            // a script read at once.
            0 => {
                let (rd, read) = Reader::of(src);
                self.rd = rd;
                read
            }
            from => self.rd.extend(src, from),
        };
        // A command that the reader stopped in does not run, nor any after.
        let stop = match read {
            Ok(()) => NONE,
            Err(_) => self.rd.open_command(),
        };
        let options = self.session.options;
        let late = self.session.is_late();
        // Without one command run, the error says that nothing was.
        if late && self.last == NONE {
            return Err(self.time_out());
        }
        let first = match self.last {
            NONE => self.rd.first(),
            last => self.rd.node(last).next,
        };
        let carry = self
            .carry
            .take()
            .unwrap_or_else(|| Carry::new(Default::default()));
        let mut low = Lowering::new(
            &self.rd,
            src,
            carry,
            options.limits.deadline,
            options.simplify,
        );
        let output = &mut self.output;
        let mut print = |line: &str| {
            output.push_str(line);
            output.push('\n');
            print(line)
        };
        // A text given whole has the whole script's allowance, as when it is
        // read at once; one that arrives in parts gains each command's share
        // as it runs.
        let shares = !(self.whole && from == 0);
        if !shares {
            low.allow(self.rd.node_count());
        }
        let commands = Commands {
            from: first,
            stop,
            shares,
            late,
        };
        let session = &mut *self.session;
        let ran = session.run_commands(&self.rd, &mut low, commands, &mut print, on_check);
        // Where reading stopped, nothing is certain of the commands before.
        let all = self.at_once && read.is_ok() && end == self.text.len();
        let ran = ran.map_err(|stop| {
            let (script, output) = (as_text(src), self.output.clone());
            session.refused(&self.rd, script, &mut low, stop, output, all)
        });
        // As in `run_script_with`, definitions made by a failed command stay.
        let pending = low.take_pending();
        session.definitions.extend(pending);
        self.carry = Some(low.finish());
        let ran = match ran {
            Ok(ran) => ran,
            Err(e) => {
                self.ended = true;
                return Err(e);
            }
        };
        if ran.last != NONE {
            self.last = ran.last;
        }
        if ran.exited {
            self.ended = true;
            return Ok(SmtFlow::Exited);
        }
        if ran.stopped {
            self.ended = true;
            return Ok(SmtFlow::Stopped);
        }
        match read {
            Ok(()) => Ok(SmtFlow::More),
            Err(e) => {
                self.ended = true;
                let script = as_text(&self.text[..end]);
                Err(self.stopped(SmtError::unread(&self.rd, script, e)))
            }
        }
    }

    /// The end of the top-level item that holds byte `at`, which is past
    /// the commands read, or the end of the text when that item is open. The
    /// excerpt of an error at `at` ends there whatever text follows.
    fn item_end(&self, at: usize) -> usize {
        let mut start = self.read;
        loop {
            match CommandEnds::first(&self.text[start..]) {
                Some(end) if start + end <= at => start += end,
                Some(end) => return start + end,
                None => return self.text.len(),
            }
        }
    }

    /// `error`, with the responses printed before it.
    fn stopped(&self, mut error: SmtError) -> SmtError {
        error.report.output = self.output.clone();
        error
    }
}

/// `text`, which [`SmtStream::run`] found to be UTF-8, as a string for the
/// report of an error.
fn as_text(text: &[u8]) -> &str {
    std::str::from_utf8(text).unwrap_or_default()
}

impl Drop for SmtStream<'_> {
    /// Give the session back its templates, for its next script.
    fn drop(&mut self) {
        if let Some(carry) = self.carry.take() {
            self.session.templates = carry.templates();
        }
    }
}

#[cfg(test)]
mod tests;
