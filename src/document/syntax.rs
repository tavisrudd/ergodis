//! Finds the first place where a text stops being JSON and says why. It runs
//! only on a text that the JSON reader has refused.

use ergodis_report::{nearest, shorten, Diagnostic, Kind, Span};
use serde_json::value::RawValue;
use std::ops::Range;

/// What the text may continue with.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    Value,
    /// A value or the end of the list just opened.
    FirstValue,
    Name,
    /// A field name or the end of the object just opened.
    FirstName,
    Colon,
    /// A comma or the end of the list or object.
    Next,
    Nothing,
}

struct Scan<'a> {
    text: &'a str,
    /// The positions of the open brackets.
    open: Vec<usize>,
}

/// The first mistake in `text`, or none when its syntax is right.
pub(super) fn mistake(text: &str) -> Option<Diagnostic> {
    Scan {
        text,
        open: Vec::new(),
    }
    .run()
    .err()
    .map(|mistake| *mistake)
}

/// Whether the quote that starts `rest` is closed on its line.
fn quoted(rest: &str) -> bool {
    let line = rest.lines().next().unwrap_or_default();
    line.chars()
        .skip(1)
        .any(|c| matches!(c, '\'' | '\u{2019}' | '\u{201d}'))
}

type Found<T> = Result<T, Box<Diagnostic>>;

impl Scan<'_> {
    fn bad<T>(&self, range: Range<usize>, message: &str) -> Found<T> {
        self.wrong(range, message, |mistake| mistake)
    }
    fn wrong<T>(
        &self,
        range: Range<usize>,
        message: &str,
        more: impl FnOnce(Diagnostic) -> Diagnostic,
    ) -> Found<T> {
        let message = format!("the input is not JSON: {message}");
        let mistake = Diagnostic::new(Kind::Input, "not-json", message);
        let place = Span::new("input", self.text, range);
        Err(Box::new(more(mistake.at(place))))
    }

    fn closer(&self) -> char {
        match self.open.last().map(|&at| self.text.as_bytes()[at]) {
            Some(b'[') => ']',
            _ => '}',
        }
    }

    fn run(&mut self) -> Found<()> {
        let text = self.text;
        if text.starts_with('\u{feff}') {
            return self.wrong(0..3, "it starts with a byte order mark", |mistake| {
                mistake.help("save the file as UTF-8 without a byte order mark")
            });
        }
        let (mut at, mut want) = (0, Want::Value);
        // The comma or colon before the current place.
        let mut separator = None;
        loop {
            let rest = text[at..].trim_start_matches([' ', '\t', '\n', '\r']);
            at = text.len() - rest.len();
            let Some(next) = rest.chars().next() else {
                return self.end(want);
            };
            // A `#` alone may be anything; one before a space starts a comment.
            let comments = ["//", "/*", "# ", "##", "#!"];
            if comments.iter().any(|start| rest.starts_with(start)) {
                let length = if next == '#' { 1 } else { 2 };
                return self.bad(at..at + length, "a comment is not allowed");
            }
            let one = at..at + next.len_utf8();
            let value = matches!(want, Want::Value | Want::FirstValue);
            let name = matches!(want, Want::Name | Want::FirstName);
            let ends = matches!(want, Want::FirstValue | Want::FirstName | Want::Next);
            match next {
                '[' | '{' if value => {
                    self.open.push(at);
                    at += 1;
                    want = match next {
                        '[' => Want::FirstValue,
                        _ => Want::FirstName,
                    };
                }
                ']' | '}' if ends && next == self.closer() => {
                    self.open.pop();
                    at += 1;
                    want = self.after_value();
                }
                ':' if want == Want::Colon => {
                    separator = Some(at);
                    at += 1;
                    want = Want::Value;
                }
                ',' if want == Want::Next => {
                    separator = Some(at);
                    at += 1;
                    want = match self.closer() {
                        ']' => Want::Value,
                        _ => Want::Name,
                    };
                }
                '"' if value || name => {
                    at = self.string(at)?;
                    want = if name {
                        Want::Colon
                    } else {
                        self.after_value()
                    };
                }
                '\'' | '\u{2018}' | '\u{201c}' if (value || name) && quoted(rest) => {
                    let message = format!("text needs plain double quotes, not `{next}`");
                    return self.bad(one, &message);
                }
                '[' | '{' | ']' | '}' | ',' | ':' if value || name => {
                    let (Some(separator), false) = (separator, ends || self.open.is_empty()) else {
                        return self.expected(one, want);
                    };
                    let message = match (name, text.as_bytes()[separator]) {
                        (true, _) => "no field follows this comma",
                        (false, b',') => "no value follows this comma",
                        (false, _) => "no value follows this colon",
                    };
                    return self.bad(separator..separator + 1, message);
                }
                _ if value || name => {
                    at = self.word(at, want)?;
                    want = self.after_value();
                }
                _ => return self.expected(one, want),
            }
        }
    }

    fn after_value(&self) -> Want {
        match self.open.is_empty() {
            true => Want::Nothing,
            false => Want::Next,
        }
    }

    /// The text ends while it may still continue with `want`.
    fn end(&self, want: Want) -> Found<()> {
        let end = self.text.trim_end().len();
        let Some(&open) = self.open.last() else {
            if want == Want::Nothing {
                return Ok(());
            }
            let mistake = Diagnostic::new(Kind::Input, "not-json", "the input is empty");
            return Err(Box::new(mistake.expected("a JSON document")));
        };
        let last = self.text.floor_char_boundary(end - 1);
        let last = Span::new("input", self.text, last..end);
        let message = format!("a `{}` is missing", self.closer());
        self.wrong(open..open + 1, &message, |mistake| {
            let end = format!(
                "the input ends on line {}, column {}",
                last.line, last.column
            );
            mistake.label("opened here").found(end)
        })
    }

    fn expected<T>(&self, one: Range<usize>, want: Want) -> Found<T> {
        let found = shorten(&self.text[one.clone()]);
        let closer = self.closer();
        let expected = match want {
            Want::Nothing => {
                return self.bad(one, &format!("`{found}` follows the end of the document"))
            }
            Want::Value => "a value".to_owned(),
            Want::FirstValue => format!("a value or `{closer}`"),
            Want::Name => "a field name".to_owned(),
            Want::FirstName => format!("a field name or `{closer}`"),
            Want::Colon => "`:` after the field name".to_owned(),
            Want::Next => format!("`,` or `{closer}`"),
        };
        let message = format!("expected {expected}, found `{found}`");
        self.bad(one, &message)
    }

    /// The end of the text that starts with the quote at `start`.
    fn string(&self, start: usize) -> Found<usize> {
        let text = self.text;
        let mut at = start + 1;
        loop {
            let Some(next) = text[at..].chars().next() else {
                return self.bad(start..start + 1, "this text has no closing `\"`");
            };
            let end = at + next.len_utf8();
            match next {
                '"' => return Ok(end),
                '\n' | '\r' => {
                    let message = "this text has no closing `\"` before its line ends";
                    return self.bad(start..start + 1, message);
                }
                '\\' => {
                    let Some(escape) = text[end..].chars().next() else {
                        return self.bad(start..start + 1, "this text has no closing `\"`");
                    };
                    let mut after = end + escape.len_utf8();
                    if escape == 'u' {
                        let digits = text[after..].chars().take(4);
                        if digits.filter(char::is_ascii_hexdigit).count() < 4 {
                            let message = "`\\u` needs four hexadecimal digits";
                            return self.bad(at..after, message);
                        }
                        after += 4;
                    } else if !"\"\\/bfnrt".contains(escape) {
                        let message = format!("`\\{escape}` is not a JSON escape");
                        return self.bad(at..after, &message);
                    }
                    at = after;
                }
                control if control < ' ' => {
                    let code = control as u32;
                    let message =
                        format!("U+{code:04X} inside text must be written `\\u{code:04x}`");
                    return self.bad(at..end, &message);
                }
                _ => at = end,
            }
        }
    }

    /// The end of the number or word at `start`, where a field name or value
    /// belongs.
    fn word(&self, start: usize, want: Want) -> Found<usize> {
        let rest = &self.text[start..];
        let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '+' | '-' | '.');
        let word = &rest[..rest.find(|c| !part(c)).unwrap_or(rest.len())];
        let range = start..start + word.len();
        let shown = shorten(word);
        if word.is_empty() {
            let one = start..self.text.ceil_char_boundary(start + 1);
            return self.expected(one, want);
        }
        if matches!(want, Want::Name | Want::FirstName) {
            // Only a colon after it, or its closing quote, shows a field name.
            let after = rest[word.len()..].trim_start();
            let after = after.strip_prefix('"').unwrap_or(after).trim_start();
            if !after.starts_with(':') {
                return self.expected(range, want);
            }
            return self.bad(
                range,
                &format!("the field name `{shown}` needs double quotes"),
            );
        }
        if serde_json::from_str::<&RawValue>(word).is_ok() {
            return Ok(range.end);
        }
        let digits = word.trim_start_matches(['+', '-', '.']);
        if digits.starts_with(|c: char| c.is_ascii_digit()) {
            return self.bad(range, &format!("`{shown}` is not a JSON number"));
        }
        let literals = ["true", "false", "null"];
        let lower = word.to_lowercase();
        let literal = match lower.as_str() {
            "none" => Some("null"),
            lower => literals.into_iter().find(|literal| *literal == lower),
        };
        self.wrong(
            range,
            &format!("`{shown}` is not a JSON value"),
            |mistake| {
                if let Some(literal) = literal {
                    mistake.help(format!("JSON writes `{literal}`"))
                } else if let Some(near) = nearest(word, literals) {
                    mistake.did_you_mean(format_args!("`{near}`"))
                } else {
                    mistake
                }
            },
        )
    }
}

#[cfg(test)]
mod tests;
