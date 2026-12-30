//! The text form: a first line that is complete without the rest, then the
//! place, the marked lines and the notes.

use crate::{line_starts, Diagnostic, Key, Place, Report, Span};
use std::fmt::Write as _;
use std::ops::Range;

/// A longer source line is cut to this many characters around its marks.
const MAX_LINE: usize = 100;

const BOLD: &str = "1";
const RED: &str = "1;31";
const BLUE: &str = "1;34";

fn paint(text: &str, style: &str, color: bool) -> String {
    if color {
        format!("\x1b[{style}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

/// Whether a character has no visible form of its own. The standard library
/// escapes those when it writes text for debugging: controls, format and
/// direction marks, and every space but the plain one. After a letter it
/// leaves a combining mark, which is visible there.
fn hidden(c: char) -> bool {
    let mut after_letter = [b'a'; 5];
    let length = c.encode_utf8(&mut after_letter[1..]).len();
    let text = std::str::from_utf8(&after_letter[..=length]).unwrap_or_default();
    !(' '..='~').contains(&c) && text.escape_debug().nth(1) == Some('\\')
}

/// `json` with every hidden character written as an escape. Between its texts
/// JSON has only plain characters, so the document stays the same.
pub fn escaped(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if hidden(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// How one character prints: a hidden one, which could move the cursor or
/// reorder the text, by its code.
fn cell(c: char) -> String {
    if hidden(c) {
        format!("U+{:04X}", c as u32)
    } else {
        c.to_string()
    }
}

/// Terminal columns of a printed character: two in the East Asian and emoji
/// blocks, none for a combining mark. Terminals differ on the rest.
fn columns(c: char) -> usize {
    match c {
        '\u{300}'..='\u{36f}'
        | '\u{1ab0}'..='\u{1aff}'
        | '\u{1dc0}'..='\u{1dff}'
        | '\u{20d0}'..='\u{20ff}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{fe20}'..='\u{fe2f}' => 0,
        '\u{1100}'..='\u{115f}'
        | '\u{2e80}'..='\u{303e}'
        | '\u{3041}'..='\u{a4cf}'
        | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe6f}'
        | '\u{ff00}'..='\u{ff60}'
        | '\u{ffe0}'..='\u{ffe6}'
        | '\u{1f300}'..='\u{1f64f}'
        | '\u{1f680}'..='\u{1f6ff}'
        | '\u{1f900}'..='\u{1f9ff}'
        | '\u{20000}'..='\u{3fffd}' => 2,
        _ => 1,
    }
}

fn printable(text: &str) -> String {
    text.chars().map(cell).collect()
}

/// A path as an expression: `jobs[1][0]` or `jobs["build"]["fast"]`.
fn path_text(path: &[Key]) -> String {
    let Some((first, rest)) = path.split_first() else {
        return "the document".to_owned();
    };
    let mut text = match first {
        Key::Name(name) => name.clone(),
        Key::Index(index) => format!("[{index}]"),
    };
    for key in rest {
        let _ = match key {
            Key::Name(name) => write!(
                text,
                "[\"{}\"]",
                name.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            Key::Index(index) => write!(text, "[{index}]"),
        };
    }
    text
}

impl Report {
    /// The whole report, without a final newline. `source` is the script or
    /// rule text its spans point into; `color` adds terminal colours.
    pub fn text(&self, source: Option<&str>, color: bool) -> String {
        let spelled = self.clone().spelled(str::to_owned);
        let mut parts: Vec<String> = spelled
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.text(source, color, false))
            .collect();
        match self.omitted {
            0 => {}
            1 => parts.push("and 1 more mistake".to_owned()),
            count => parts.push(format!("and {count} more mistakes")),
        }
        parts.join("\n\n")
    }
}

impl Diagnostic {
    /// The text form. As a `template` it doubles each brace outside the
    /// message and the help, the two that can hold an `{option}` marker.
    pub(crate) fn text(&self, source: Option<&str>, color: bool, template: bool) -> String {
        let head = paint(&format!("error[{}]", self.code), RED, color);
        let message = paint(&format!(": {}", self.headline()), BOLD, color);
        format!("{head}{message}{}", self.lines(source, color, template))
    }

    /// The message with its places written out.
    pub fn headline(&self) -> String {
        if !matches!(self.place, Some(Place::Path { .. })) {
            return printable(&self.message);
        }
        let places = self
            .place
            .iter()
            .chain(self.related.iter().map(|r| &r.place));
        let places: Vec<String> = places
            .map(|place| match place {
                Place::Path { path } => path_text(path),
                Place::Span(span) => format!("line {}, column {}", span.line, span.column),
            })
            .collect();
        let (mut text, mut rest) = (String::new(), self.message.as_str());
        while let Some(at) = rest.find(['{', '}']) {
            text.push_str(&rest[..at]);
            let tail = &rest[at + 1..];
            let marker = tail
                .split_once('}')
                .and_then(|(index, after)| Some((places.get(index.parse::<usize>().ok()?)?, after)))
                .filter(|_| rest.as_bytes()[at] == b'{');
            rest = if let Some((place, after)) = marker {
                text.push_str(place);
                after
            } else {
                // A doubled brace stands for one.
                text.push_str(&rest[at..=at]);
                tail.strip_prefix(&rest[at..=at]).unwrap_or(tail)
            };
        }
        printable(&(text + rest))
    }

    /// Every line after the first, each with a newline before it.
    fn lines(&self, source: Option<&str>, color: bool, template: bool) -> String {
        let mut out = String::new();
        let mut gutter = 1;
        if let Some(Place::Span(span)) = &self.place {
            let related = self
                .related
                .iter()
                .filter_map(|related| match &related.place {
                    Place::Span(span) => Some((span, '-', Some(related.message.as_str()))),
                    Place::Path { .. } => None,
                });
            let mut marks: Vec<Mark> = related.collect();
            marks.push((span, '^', self.label.as_deref()));
            marks.sort_by_key(|(span, ..)| (span.line, span.column));
            let marked = (span.line, span.column) != (span.end_line, span.end_column);
            let source = source.filter(|_| marked);
            if source.is_some() {
                gutter = marks[marks.len() - 1].0.line.to_string().len();
            }
            let _ = write!(
                out,
                "\n{:gutter$} {} {}, line {}, column {}",
                "",
                paint("-->", BLUE, color),
                span.source,
                span.line,
                span.column
            );
            if let Some(source) = source {
                excerpt(&mut out, source, &marks, gutter, color);
            }
        }
        let plain = |text: String| match template {
            true => text.replace('{', "{{").replace('}', "}}"),
            false => text,
        };
        out = plain(out);
        let help = self.help.as_ref();
        let way = help.map_or("help", |help| if help.certain { "help" } else { "guess" });
        for (name, text) in [
            ("found", self.found.as_deref()),
            ("expected", self.expected.as_deref()),
            (way, help.map(|help| help.text.as_str())),
        ] {
            if let Some(text) = text {
                let text = match name == way {
                    true => printable(text),
                    false => plain(printable(text)),
                };
                let name = paint(name, BOLD, color);
                let _ = write!(out, "\n{:gutter$} = {name}: {text}", "");
            }
        }
        let (unit, units) = (self.repeats.unit, self.repeats.units);
        let _ = match self.repeats.count {
            0 => Ok(()),
            1 => write!(out, "\n  and 1 more {unit} has the same mistake"),
            count => write!(out, "\n  and {count} more {units} have the same mistake"),
        };
        out
    }
}

/// A span, the character that underlines it, and its label.
type Mark<'a> = (&'a Span, char, Option<&'a str>);

/// The marked lines of `source`, each followed by one line for each mark.
fn excerpt(out: &mut String, source: &str, marks: &[Mark], gutter: usize, color: bool) {
    let bar = paint("|", BLUE, color);
    let _ = write!(out, "\n{:gutter$} {bar}", "");
    let mut previous = None;
    for on_line in marks.chunk_by(|a, b| a.0.line == b.0.line) {
        let line = on_line[0].0.line;
        let mut starts = std::iter::once(0).chain(line_starts(on_line[0].0.source, source));
        let Some(start) = starts.nth(line - 1) else {
            continue;
        };
        let text = &source[start..starts.next().unwrap_or(source.len())];
        if previous.is_some_and(|previous| line > previous + 1) {
            let _ = write!(out, "\n{:gutter$}...", "");
        }
        previous = Some(line);
        let text = text.trim_end_matches(['\n', '\r']);
        let length = text.chars().count();
        let end = |span: &Span| match span.end_line == line {
            true => (span.end_column - 1).min(length),
            false => length,
        };
        let (from, to) = window(length, on_line, end);
        // Only the window is expanded, so a long line costs one scan.
        let cells = text.chars().skip(from).take(to - from);
        // In a source line a tab is only space.
        let cells = cells.map(|c| if c == '\t' { ' ' } else { c });
        let cells: Vec<String> = cells.map(cell).collect();
        let cut = if from > 0 { "..." } else { "" };
        let shown = cells.concat();
        let tail = if to < length { "..." } else { "" };
        let number = paint(&format!("{line:gutter$}"), BLUE, color);
        let _ = write!(out, "\n{number} {bar} {cut}{shown}{tail}");
        for &(span, mark, label) in on_line {
            let start = span.column - 1;
            if start < from || start > to {
                continue;
            }
            let width = |range: Range<usize>| -> usize {
                let cells = cells[range.start - from..range.end - from].iter();
                cells.flat_map(|cell| cell.chars()).map(columns).sum()
            };
            let indent = cut.len() + width(from..start);
            let marked = width(start..end(span).clamp(start, to)).max(1);
            let underline = String::from(mark).repeat(marked);
            let label = label.map_or(String::new(), |label| format!(" {}", printable(label)));
            let style = if mark == '^' { RED } else { BLUE };
            let underline = paint(&format!("{underline}{label}"), style, color);
            let _ = write!(out, "\n{:gutter$} {bar} {:indent$}{underline}", "", "");
        }
    }
}

/// The part of a line of `length` characters to show: all of a short one, or
/// the marks with their surroundings.
fn window(length: usize, marks: &[Mark], end: impl Fn(&Span) -> usize) -> (usize, usize) {
    if length <= MAX_LINE {
        return (0, length);
    }
    let mut start = marks[0].0.column - 1;
    let mut stop = marks.iter().map(|mark| end(mark.0)).max().unwrap_or(start);
    if stop.saturating_sub(start) > MAX_LINE {
        // The marks are too far apart: keep the mistake itself.
        let mistake = marks.iter().find(|mark| mark.1 == '^').unwrap_or(&marks[0]);
        start = mistake.0.column - 1;
        stop = end(mistake.0).min(start + MAX_LINE);
    }
    let spare = MAX_LINE - stop.saturating_sub(start);
    let to = (start.saturating_sub(spare / 2) + MAX_LINE).min(length);
    (to - MAX_LINE, to)
}
