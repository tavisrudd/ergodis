#![forbid(unsafe_code)]

//! One report type for every mistake or limit that stops a solver from
//! answering, and the one renderer that turns it into text.
//!
//! A [`Report`] is data: [`Report::text`] prints it with the marked lines of
//! a script, and [`Report::document`] serializes it. Building one is cold
//! work, done only after a request has failed.

#[doc(hidden)]
pub mod memory;
mod names;
mod text;

pub use names::{nearest, shorten, MAX_QUOTED};
pub use text::escaped;

use serde::Serialize;
use std::fmt::{self, Debug};
use std::ops::Range;

/// Stands for the spelling of [`Diagnostic::option`].
const OPTION: &str = "{option}";

/// Most diagnostics one report lists; it counts the rest.
pub const MAX_SHOWN: usize = 5;

/// The kind of failure, which decides the exception class in the packages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Kind {
    /// The input is malformed or contradicts itself.
    Input,
    /// A value has the wrong type, such as a fraction for an integer.
    Type,
    /// The input is valid, but the solver does not handle it.
    Unsupported,
    /// A limit stopped the run, the caller's or a built-in one.
    Limit,
    /// The solver failed; the input is not at fault.
    Fault,
}

/// One step of a path into a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Key {
    Name(String),
    Index(usize),
}
impl From<&str> for Key {
    fn from(name: &str) -> Self {
        Self::Name(name.to_owned())
    }
}
impl From<usize> for Key {
    fn from(index: usize) -> Self {
        Self::Index(index)
    }
}

/// The [`Span::source`] of an SMT-LIB script. A line of it ends at a line feed,
/// a carriage return or both together, and a line of any other text only at a
/// line feed.
pub const SCRIPT: &str = "script";

/// Where the lines of `text`, called `source`, start, except the first.
fn line_starts<'t>(source: &str, text: &'t str) -> impl Iterator<Item = usize> + 't {
    let returns = source == SCRIPT;
    let bytes = text.as_bytes();
    let ends = bytes.iter().enumerate().filter(move |&(at, &byte)| {
        byte == b'\n' || (returns && byte == b'\r' && bytes.get(at + 1) != Some(&b'\n'))
    });
    ends.map(|(at, _)| at + 1)
}

/// A marked part of a text. Lines and columns count from 1, columns in
/// characters; the end is one past the last marked character. A span that
/// ends where it starts is shown as a position, without its source line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Span {
    /// What the text is called, such as [`SCRIPT`] or `rules`.
    pub source: &'static str,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
}
impl Span {
    /// The span of the bytes `range` of `text`.
    pub fn new(source: &'static str, text: &str, range: Range<usize>) -> Self {
        let position = |offset: usize| {
            let offset = text.floor_char_boundary(offset);
            let before = line_starts(source, text).take_while(|&start| start <= offset);
            let (ended, start) = before.fold((0, 0), |(ended, _), start| (ended + 1, start));
            (ended + 1, text[start..offset].chars().count() + 1)
        };
        let (line, column) = position(range.start);
        let (end_line, end_column) = position(range.end.max(range.start));
        Self {
            source,
            line,
            column,
            end_line,
            end_column,
        }
    }
}

/// Where a mistake is: inside a document, or in a text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Place {
    Path { path: Vec<Key> },
    Span(Span),
}
impl From<Span> for Place {
    fn from(span: Span) -> Self {
        Self::Span(span)
    }
}
impl From<Vec<Key>> for Place {
    fn from(path: Vec<Key>) -> Self {
        Self::Path { path }
    }
}

/// A second place that explains the first, such as an earlier declaration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Related {
    pub place: Place,
    pub message: String,
}

/// A way forward: a fact when `certain`, otherwise a guess put as a question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Help {
    pub text: String,
    pub certain: bool,
    /// Text to put in the marked span, when that is the whole fix.
    pub replacement: Option<String>,
}

/// How many further places have the same mistake.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Repeats {
    pub count: u64,
    /// What each place is, such as `capacity`, and several of them.
    pub unit: &'static str,
    pub units: &'static str,
}

/// One mistake or limit.
///
/// When `place` is a path, `message` is a template: `{0}` stands for the
/// place, `{1}` and up for the related places, and `{{` and `}}` for braces,
/// so a front end can put the caller's own names in. Replace exactly these
/// texts, in one pass: there are no format specifiers and no attribute or
/// index access, and nothing in a name put in is read as a marker again, so
/// do not hand `message` to a language's own formatter. Otherwise `message`
/// is plain text.
///
/// With `option`, the text `{option}` in `message` and `help` stands for that
/// option of the call as the front end spells it: `max_work` is
/// `--max-work` for the command and `maxWork` in JavaScript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Diagnostic {
    #[serde(skip)]
    pub kind: Kind,
    /// Stable lower-case words joined by hyphens.
    pub code: &'static str,
    pub message: String,
    pub place: Option<Place>,
    /// What to write beside the marked text.
    pub label: Option<String>,
    pub found: Option<String>,
    pub expected: Option<String>,
    pub related: Vec<Related>,
    pub help: Option<Help>,
    /// The stable name of the option the text speaks of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<&'static str>,
    #[serde(skip_serializing_if = "no_repeats")]
    pub repeats: Repeats,
}

fn no_repeats(repeats: &Repeats) -> bool {
    repeats.count == 0
}

impl Diagnostic {
    pub fn new(kind: Kind, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            code,
            message: message.into(),
            place: None,
            label: None,
            found: None,
            expected: None,
            related: Vec::new(),
            help: None,
            option: None,
            repeats: Repeats {
                count: 0,
                unit: "place",
                units: "places",
            },
        }
    }
    /// The first byte of `input` that is no character, at `at`. Its place is
    /// where the replacement character stands in the text a front end shows.
    pub fn not_utf8(code: &'static str, source: &'static str, input: &[u8], at: usize) -> Self {
        let shown = String::from_utf8_lossy(input);
        let place = Span::new(source, &shown, at..at + '\u{fffd}'.len_utf8());
        let message = format!("the {source} is not UTF-8 text");
        let mistake = Self::new(Kind::Input, code, message)
            .at(place)
            .found(format!("the byte 0x{:02X}", input[at]));
        match input {
            [0xff, 0xfe, ..] | [0xfe, 0xff, ..] => mistake.guess("is the file saved as UTF-16?"),
            _ => mistake,
        }
    }
    pub fn at(mut self, place: impl Into<Place>) -> Self {
        self.place = Some(place.into());
        self
    }
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn found(mut self, found: impl Into<String>) -> Self {
        self.found = Some(found.into());
        self
    }
    pub fn expected(mut self, expected: impl Into<String>) -> Self {
        self.expected = Some(expected.into());
        self
    }
    pub fn related(mut self, place: impl Into<Place>, message: impl Into<String>) -> Self {
        self.related.push(Related {
            place: place.into(),
            message: message.into(),
        });
        self
    }
    /// Text that is true wherever this diagnostic is shown.
    pub fn help(self, text: impl Into<String>) -> Self {
        self.way_forward(text.into(), true)
    }
    /// A question, for a fix that may be wrong.
    pub fn guess(self, text: impl Into<String>) -> Self {
        self.way_forward(text.into(), false)
    }
    /// A guess at the name that was meant, `near` as the input writes it.
    pub fn did_you_mean(self, near: impl fmt::Display) -> Self {
        self.guess(format!("did you mean {near}?"))
    }
    fn way_forward(mut self, text: String, certain: bool) -> Self {
        self.help = Some(Help {
            text,
            certain,
            replacement: None,
        });
        self
    }
    /// The text that replaces the marked span; give the help or guess first.
    pub fn replacement(mut self, text: impl Into<String>) -> Self {
        if let Some(help) = &mut self.help {
            help.replacement = Some(text.into());
        }
        self
    }
    /// The option that `{option}` stands for in the message and the help.
    pub fn option(mut self, name: &'static str) -> Self {
        self.option = Some(name);
        self
    }
    /// What a place with this mistake is, and what several are.
    pub fn unit(mut self, unit: &'static str, units: &'static str) -> Self {
        self.repeats.unit = unit;
        self.repeats.units = units;
        self
    }
    /// Whether `other` is the same mistake in another place of a document:
    /// the same kind of place, and the same words except for what was found.
    fn same_mistake(&self, other: &Self) -> bool {
        matches!(
            (&self.place, &other.place),
            (Some(Place::Path { .. }), Some(Place::Path { .. }))
        ) && (self.code, self.repeats.unit) == (other.code, other.repeats.unit)
            && (&self.message, &self.expected, &self.help)
                == (&other.message, &other.expected, &other.help)
    }
}

/// A limit's value, kept whole where it is a count.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum LimitValue {
    Count(u64),
    Seconds(f64),
}
impl LimitValue {
    /// A time limit; whole seconds stay an integer.
    pub fn seconds(seconds: f64) -> Self {
        if seconds.fract() == 0.0 && (0.0..1e15).contains(&seconds) {
            Self::Count(seconds as u64)
        } else {
            Self::Seconds(seconds)
        }
    }
}

/// Why there is no answer: mistakes in input order, or one limit or fault.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Report {
    pub diagnostics: Vec<Diagnostic>,
    /// Further mistakes found and not listed.
    pub omitted: u64,
    /// The limit that stopped the run, when one number states it.
    pub value: Option<LimitValue>,
    /// What a script printed before it stopped.
    pub output: String,
}

impl Report {
    pub fn limit(diagnostic: Diagnostic, value: Option<LimitValue>) -> Self {
        Self {
            value,
            ..diagnostic.into()
        }
    }
    /// The solver failed in a way that no input should cause.
    pub fn fault(reason: impl Debug) -> Self {
        let message = "the solver failed, so no answer is given";
        Self::defect("internal", message, reason)
    }
    /// The independent checker refused an answer's certificate.
    pub fn rejected(reason: impl Debug) -> Self {
        let message =
            "the solver found an answer, but its own checker rejected the proof, so no answer is given";
        Self::defect("answer-rejected", message, reason)
    }
    fn defect(code: &'static str, message: &str, reason: impl Debug) -> Self {
        let help = "this is a defect in Ergodis, not in your input; please report it with the input at https://github.com/tavisrudd/ergodis/issues";
        Diagnostic::new(Kind::Fault, code, message)
            .found(format!("the internal reason {reason:?}"))
            .help(help)
            .into()
    }
    /// Add a mistake. The same mistake in another place of a document only
    /// counts as a repeat, and one past [`MAX_SHOWN`] only as omitted.
    pub fn push(&mut self, diagnostic: Diagnostic) {
        let shown = &mut self.diagnostics;
        if let Some(first) = shown.iter_mut().find(|d| d.same_mistake(&diagnostic)) {
            first.repeats.count += 1;
        } else if shown.len() < MAX_SHOWN {
            shown.push(diagnostic);
        } else {
            self.omitted += 1;
        }
    }
    /// Write each `{option}` as `spell` gives it, for the text form. Without
    /// this call the text shows the option's stable name.
    pub fn spelled(mut self, spell: impl Fn(&str) -> String) -> Self {
        for diagnostic in &mut self.diagnostics {
            if let Some(option) = diagnostic.option {
                let spelled = spell(option);
                diagnostic.message = diagnostic.message.replace(OPTION, &spelled);
                if let Some(help) = &mut diagnostic.help {
                    help.text = help.text.replace(OPTION, &spelled);
                }
            }
        }
        self
    }
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty()
    }
    /// The first diagnostic's kind; a report without any is a fault.
    pub fn kind(&self) -> Kind {
        self.diagnostics.first().map_or(Kind::Fault, |d| d.kind)
    }
    /// The report as a serializable document. With the script or rule text,
    /// each diagnostic also carries its whole text form as `text`, unless its
    /// place is a path, which a front end writes with the caller's names.
    ///
    /// `{option}` markers stay, so the reader can put its own spelling in. In
    /// the `text` of a diagnostic with an option, every other brace is doubled:
    /// replace the marker and the doubled braces in one pass.
    pub fn document<'a>(&'a self, source: Option<&'a str>) -> impl Serialize + 'a {
        Document {
            kind: self.kind(),
            diagnostics: self
                .diagnostics
                .iter()
                .map(|diagnostic| Item {
                    diagnostic,
                    text: match diagnostic.place {
                        Some(Place::Path { .. }) => None,
                        _ => source
                            .map(|_| diagnostic.text(source, false, diagnostic.option.is_some())),
                    },
                })
                .collect(),
            omitted: self.omitted,
            value: self.value,
            output: &self.output,
        }
    }
}

impl From<Diagnostic> for Report {
    fn from(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostics: vec![diagnostic],
            ..Self::default()
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(None, false))
    }
}
impl std::error::Error for Report {}

#[derive(Serialize)]
struct Document<'a> {
    kind: Kind,
    diagnostics: Vec<Item<'a>>,
    omitted: u64,
    value: Option<LimitValue>,
    output: &'a str,
}

#[derive(Serialize)]
struct Item<'a> {
    #[serde(flatten)]
    diagnostic: &'a Diagnostic,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

#[cfg(test)]
mod tests;
