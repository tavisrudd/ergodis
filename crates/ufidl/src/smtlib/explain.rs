//! What a refusal says to the person who wrote the script, as a [`Report`]
//! that marks the part at fault. Everything here runs after the failure, on
//! the nodes the reader already built.

pub(super) mod commands;
mod terms;
mod types;

use self::terms::Role;
use super::lower::{is_reserved, pairs, Lowering};
use super::print::{is_command, Symbol, Word, COMMANDS};
use super::reader::{NodeKind, ReadError, ReadErrorCode, Reader, MAX_DEPTH, NONE};
use super::refusal::{MemoryNeed, Refusal, Refused, SortMismatch};
use super::symbols::{Symbols, MAX_SCOPES, POOL};
use super::{LastModel, SmtSession};
use crate::cdcl::NO_THREAD;
use crate::contract::{MAX_APP_ARITY, MAX_FORMULA_NODES, MAX_TERMS};
use ergodis_report::{shorten, Diagnostic, Kind, LimitValue, Report, Span, MAX_QUOTED, SCRIPT};
use std::ops::Range;

/// The integers the solver computes with.
const INTEGERS: &str = "from -9223372036854775808 to 9223372036854775807";

const TERMS: &str =
    "each constant and each different use of a function is a term, also after `pop`";

const ONLY_EARLIER: &str =
    "a defined function can use only functions declared or defined before it";

/// How the help that declares an unknown name starts.
pub(super) const DECLARE: &str = "declare it first";

/// How the help that rewrites a `div` or `mod` starts.
pub(super) const DIVISION: &str = "declare integers q and r";

fn place(script: &str, range: Range<usize>) -> Span {
    Span::new(SCRIPT, script, range)
}

/// A limit of this many of something.
fn limit(code: &'static str, message: String, most: usize) -> (Diagnostic, Option<LimitValue>) {
    let diagnostic = Diagnostic::new(Kind::Limit, code, message);
    (diagnostic, Some(LimitValue::Count(most as u64)))
}

/// The report of a script that the reader stopped in. `rd` holds the nodes
/// before that point.
pub(super) fn unread(rd: &Reader, script: &str, error: ReadError) -> Report {
    let at = error.offset as usize;
    let rest = &script[at..];
    let first = rest.chars().next().unwrap_or_default();
    let mistake = |code, message: String, length: usize| {
        Diagnostic::new(Kind::Input, code, message).at(place(script, at..at + length))
    };
    let diagnostic = match error.code {
        ReadErrorCode::UnexpectedClose => {
            mistake("extra-bracket", "this `)` closes nothing".into(), 1)
                .label("every `(` before it is already closed")
        }
        ReadErrorCode::UnclosedList => {
            let mistake = mistake("unclosed-bracket", "this `(` is never closed".into(), 1)
                .label("opened here");
            match likely_end(rd, script, error.offset) {
                Some(line) => mistake.guess(format!("is a `)` missing at the end of line {line}?")),
                None => mistake,
            }
        }
        ReadErrorCode::UnterminatedQuotedSymbol => {
            let message = "this quoted name has no closing `|`".into();
            mistake("unclosed-name", message, 1)
                .label("opened here")
                .help("a name such as `|my name|` starts and ends with `|`")
        }
        ReadErrorCode::UnterminatedString => {
            let message = "this string has no closing `\"`".into();
            mistake("unclosed-string", message, 1).label("opened here")
        }
        ReadErrorCode::InvalidByte if at == 0 && first == '\u{feff}' => {
            let message = "the script starts with a byte order mark".into();
            mistake("unexpected-character", message, first.len_utf8())
                .help("save the file as UTF-8 without a byte order mark")
        }
        ReadErrorCode::InvalidByte => {
            let message = format!("`{first}` has no meaning in SMT-LIB");
            let mistake = mistake("unexpected-character", message, first.len_utf8())
                .label("not allowed here");
            match first {
                '[' | ']' | '{' | '}' => mistake.help("use `(` and `)` for all brackets"),
                _ => mistake,
            }
        }
        ReadErrorCode::InvalidLiteral => {
            let ends = |c: char| c.is_whitespace() || "()|\";".contains(c);
            let number = &rest[..rest.find(ends).unwrap_or(rest.len())];
            let message = format!("`{}` is not a number", shorten(number));
            mistake("malformed-number", message, number.len())
                .label("expected decimal digits here")
                .expected("an integer such as 12")
        }
        ReadErrorCode::DepthCapacity => {
            let message = format!("brackets are nested more than {MAX_DEPTH} deep");
            let (diagnostic, most) = limit("nesting", message, MAX_DEPTH);
            return Report::limit(diagnostic.at(place(script, at..at)), most);
        }
        ReadErrorCode::SourceTooLarge => {
            let bytes = script.len();
            let message =
                format!("the script has {bytes} bytes, but the solver reads fewer than {POOL}");
            let (diagnostic, most) = limit("script-size", message, POOL as usize - 1);
            return Report::limit(diagnostic, most);
        }
        // The pools are sized so that no script fills them.
        code @ (ReadErrorCode::NodeCapacity | ReadErrorCode::SymbolCapacity) => {
            return Report::fault(code)
        }
    };
    diagnostic.into()
}

/// The line where the expression opened at byte `open` seems to end: the next
/// command starts inside it, in the first column, and all the text between
/// them is on one line. A second mistake can make this line the wrong one.
fn likely_end(rd: &Reader, script: &str, open: u32) -> Option<usize> {
    let mut end = open;
    for id in rd.starting_at(open) + 1..rd.node_count() as u32 {
        let start = rd.node(id).start as usize;
        let first = matches!(script.as_bytes()[start - 1], b'\n' | b'\r');
        if first && rd.kind(id) == NodeKind::List {
            let head = script[start + 1..]
                .split([' ', '\t', '\r', '\n', '(', ')'])
                .next();
            let one_line = !script[open as usize..end as usize].contains(['\n', '\r']);
            let line = place(script, open as usize..open as usize).line;
            return (one_line && head.is_some_and(is_command)).then_some(line);
        }
        end = end.max(rd.node(id).end);
    }
    None
}

/// The report of the command at node `command`, which `session` refused for
/// `error`. `low` is as the refusal left it.
pub(super) fn refused(
    rd: &Reader,
    script: &str,
    session: &SmtSession,
    low: &Lowering,
    command: u32,
    error: &Refused,
) -> Report {
    let body = low.in_body(error.node);
    let (command, node) = match &body {
        None => (command, Some(error.node)),
        Some((template, before)) => match defined_at(rd, &session.syms, template.name) {
            // The template is a copy of all nodes of the body, in their order.
            Some((definition, body)) => (definition, Some(body + before)),
            None => (command, None),
        },
    };
    let names = matches!(
        error.reason,
        Refusal::Undeclared(_) | Refusal::Malformed("symbol")
    );
    let known =
        matches!(&error.reason, Refusal::Undeclared(name) if low.knows(&session.syms, name));
    let range = range(rd, script, node.unwrap_or(command));
    let part = Part {
        rd,
        script,
        session,
        low,
        command,
        node,
        text: &script[range.clone()],
    };
    // Only what is applied can be such a form, and not the name of a binding.
    let applied = part.position().filter(|at| at.role == Role::Head);
    if let Some(at) = applied.filter(|_| names && !known) {
        if let Some(diagnostic) = part.special_form(at) {
            return diagnostic.into();
        }
    }
    let located = |diagnostic: Diagnostic| {
        let diagnostic = match diagnostic.place {
            Some(_) => diagnostic,
            None => diagnostic.at(place(script, range.clone())),
        };
        let Some((template, _)) = &body else {
            return diagnostic;
        };
        part.used(
            diagnostic,
            low.marked(error.node),
            session.syms.name(template.name),
        )
    };
    let (diagnostic, most) = match &error.reason {
        // The commands that read a number deal with one too large.
        Refusal::Read(_) | Refusal::NotUtf8 | Refusal::LiteralRange => {
            return Report::fault(&error.reason)
        }
        Refusal::Internal(e) if e.0.starts_with(NO_THREAD) => {
            let message = "the system did not start a thread for a search";
            return Diagnostic::new(Kind::Fault, "threads-unavailable", message).into();
        }
        Refusal::Internal(e) => return Report::fault(&e.0),
        Refusal::CertificateRejected(e) => return Report::rejected(&e.0),
        // The clock can stop any part, so none is at fault.
        Refusal::Deadline => return late(),
        Refusal::ScopeCapacity => {
            let message = format!("`push` would open more than {MAX_SCOPES} levels");
            let (diagnostic, most) = limit("push-levels", message, MAX_SCOPES);
            match session.syms.levels() {
                0 => (diagnostic, most),
                open => (
                    diagnostic.label(format!("{} already open", levels(open))),
                    most,
                ),
            }
        }
        Refusal::ArgumentCapacity(applied, found) => {
            let name = part.function(&applied.name);
            let message = format!(
                "`{name}` takes {found} arguments, but a function can have at most {MAX_APP_ARITY}"
            );
            let (diagnostic, most) = limit("arguments", message, MAX_APP_ARITY);
            let declared = applied.declared.filter(|_| part.node.is_some());
            (part.beside(diagnostic, declared, "declared here"), most)
        }
        Refusal::DistinctCapacity(count) => {
            let message = format!(
                "`distinct` with {count} arguments compares {} pairs, \
                 above the limit of {MAX_FORMULA_NODES}",
                pairs(*count)
            );
            limit("formula-size", message, MAX_FORMULA_NODES)
        }
        Refusal::TermCapacity => {
            let message = format!("this needs more than {MAX_TERMS} terms");
            let (diagnostic, most) = limit("formula-size", message, MAX_TERMS);
            (diagnostic.help(TERMS), most)
        }
        Refusal::FormulaCapacity => {
            let message =
                format!("the formulas of this check have more than {MAX_FORMULA_NODES} parts");
            limit("formula-size", message, MAX_FORMULA_NODES)
        }
        Refusal::Memory(need) => {
            let diagnostic = Diagnostic::new(Kind::Limit, "memory", memory(need));
            let diagnostic = match need.race {
                true => diagnostic.label("two searches race, each with its own copy"),
                false => diagnostic,
            };
            (diagnostic, Some(LimitValue::Count(need.budget)))
        }
        reason => (part.describe(reason), None),
    };
    Report::limit(located(diagnostic), most)
}

/// The report of a script whose deadline passed before its last command.
pub(super) fn late() -> Report {
    let message = "the timeout passed before the end of the script was reached";
    Diagnostic::new(Kind::Limit, "timeout", message).into()
}

/// The part of a script that was refused.
struct Part<'a> {
    rd: &'a Reader,
    script: &'a str,
    session: &'a SmtSession,
    low: &'a Lowering<'a>,
    /// The command that holds it.
    command: u32,
    /// Its node, unless it is in the body of a function that an earlier script
    /// defines.
    node: Option<u32>,
    text: &'a str,
}

impl Part<'_> {
    fn describe(&self, reason: &Refusal) -> Diagnostic {
        let input = |code, message: String| Diagnostic::new(Kind::Input, code, message);
        let unsupported = |code, message: String| Diagnostic::new(Kind::Unsupported, code, message);
        let over = |code, message: &str| Diagnostic::new(Kind::Limit, code, message);
        match reason {
            Refusal::Malformed(what) => match self.position() {
                Some(at) => self.malformed_term(what, at),
                None => self.malformed_command(what),
            },
            Refusal::UnsupportedCommand(name) => commands::not_run(name),
            Refusal::UnsupportedSort(name) => self.refused_type(name),
            Refusal::UnsupportedLiteral if self.is_decimal() => self.decimal(),
            Refusal::UnsupportedLiteral => unsupported(
                "unsupported-literal",
                format!("`{}` is not supported as a value", shorten(self.text)),
            )
            .expected("an integer, a name or an expression in brackets"),
            Refusal::Undeclared(name) => self.undeclared(name),
            Refusal::Redeclared(name) if is_reserved(name) => {
                let message = format!("`{}` is built in and cannot be declared", word(name));
                input("reserved-name", message).label("choose another name")
            }
            Refusal::Redeclared(name) => {
                let message = format!("`{}` is already declared", word(name));
                let again = input("name-taken", message).label("declared again here");
                let syms = &self.session.syms;
                let first = syms.find(name).and_then(|sym| match self.command_name() {
                    "declare-sort" => syms.type_declared_at(sym),
                    _ => syms.declared_at(sym),
                });
                // A label earlier in the same command is not declared yet.
                let label = || self.label(self.node?, name);
                match first.is_none().then(label).flatten() {
                    Some(label) => self.next_to(again, label, "declared here"),
                    None => self.beside(again, first, "declared here"),
                }
            }
            Refusal::Repeated(name) => self.repeated(name),
            Refusal::LabelledLocal(name) => self.labelled(name),
            Refusal::UnsupportedOperator(name) => {
                let message = format!("`{}` is not supported", word(name));
                let refused = unsupported("unsupported-operator", message);
                match self.division(name).or_else(|| self.rewritten(name)) {
                    Some(help) => refused.help(help),
                    None => refused,
                }
            }
            Refusal::Nonlinear => {
                unsupported("nonlinear", "`*` multiplies two unknowns".to_owned())
                    .label("all values but one must be fixed numbers")
                    .help("the solver handles `(* 2 x)`, but not `(* x y)`")
            }
            Refusal::Overflow => {
                let message = "the solver's arithmetic passed the 64-bit range here";
                over("integer-overflow", message).expected(INTEGERS)
            }
            Refusal::SortMismatch(mismatch) => self.mismatched(mismatch),
            Refusal::Arity(m) => {
                let least = if m.most.is_none() { "at least " } else { "" };
                let takes = arguments(m.least);
                let given = if m.found == 1 { "is" } else { "are" };
                let name = self.function(&m.applied.name);
                let message = format!(
                    "`{name}` takes {least}{takes}, but {} {given} given",
                    m.found
                );
                let miscounted = input("argument-count", message).label(arguments(m.found));
                // Without a place for the part there is none to compare it with.
                let declared = m.applied.declared.filter(|_| self.node.is_some());
                self.beside(miscounted, declared, "declared here")
            }
            Refusal::PopUnderflow => {
                let open = match self.session.syms.levels() {
                    0 => "no level is open".to_owned(),
                    open => format!("only {} open", levels(open)),
                };
                input("nothing-to-pop", "`pop` has no matching `push`".to_owned()).label(open)
            }
            Refusal::LateGlobalDeclarations => input(
                "late-option",
                "`:global-declarations` is set too late".to_owned(),
            )
            .label("only allowed before the first declaration, definition, assertion or `push`")
            .help("move this command to the top of the script"),
            Refusal::RecursiveDefinition(name) => {
                let message = format!("`{}` is defined in terms of itself", symbol(name));
                input("recursive-definition", message)
                    .label("used inside its own definition")
                    .help(ONLY_EARLIER)
            }
            Refusal::ExpansionCapacity => over(
                "expansion",
                "expanding the defined functions takes more steps than allowed",
            ),
            Refusal::NoModel => input(
                "no-model",
                "`get-model` needs a `sat` answer first".to_owned(),
            )
            .label(match self.session.last_model {
                LastModel::Missing(Some(answer)) => format!("the last answer was `{answer}`"),
                _ if self.session.checks == 0 => "no `check-sat` has run yet".to_owned(),
                _ => "the last `check-sat` gave no answer".to_owned(),
            }),
            Refusal::StaleModel => input(
                "stale-model",
                "the script changed after the last `check-sat`, so there is no model of it"
                    .to_owned(),
            )
            .help("run `check-sat` again before `get-model`"),
            Refusal::WideThreads => unsupported(
                "race-unsupported",
                "{option} does not support integers as large as this script's".to_owned(),
            )
            .help("leave out {option}")
            .option("race"),
            Refusal::Read(_)
            | Refusal::NotUtf8
            | Refusal::LiteralRange
            | Refusal::Internal(_)
            | Refusal::CertificateRejected(_)
            | Refusal::Deadline
            | Refusal::ScopeCapacity
            | Refusal::ArgumentCapacity(..)
            | Refusal::DistinctCapacity(_)
            | Refusal::TermCapacity
            | Refusal::FormulaCapacity
            | Refusal::Memory(_) => unreachable!("reported before its part is described"),
        }
    }

    /// The report `diagnostic` of this part of the body of `function`, with the
    /// application at node `used` marked first and this part beside it.
    fn used(&self, mut diagnostic: Diagnostic, used: u32, function: &str) -> Diagnostic {
        if let Some(node) = self.node {
            let why = diagnostic.label.take();
            let why = why.unwrap_or("this part of the body".to_owned());
            let others = std::mem::take(&mut diagnostic.related);
            diagnostic = self.next_to(diagnostic, node, &why);
            diagnostic.related.extend(others);
        }
        // The use can be of another function, which leads to this one.
        let head = items(self.rd, used).next();
        let function = self.applied(head.filter(|&id| self.name(id) == Some(function)), function);
        diagnostic
            .at(place(self.script, range(self.rd, self.script, used)))
            .label(format!("in the body of `{function}`, which this uses"))
    }

    /// `diagnostic` with `message` at the name that starts at byte `at`, if any.
    fn beside(&self, diagnostic: Diagnostic, at: Option<u32>, message: &str) -> Diagnostic {
        match at {
            Some(at) => self.next_to(diagnostic, self.rd.starting_at(at), message),
            None => diagnostic,
        }
    }

    /// `diagnostic` with `message` at node `id`.
    fn next_to(&self, diagnostic: Diagnostic, id: u32, message: &str) -> Diagnostic {
        let range = range(self.rd, self.script, id);
        diagnostic.related(place(self.script, range), message)
    }
}

/// What the formulas of a check need and may use, in GiB when there is that
/// much. The need is rounded up and the limit down, so they always differ.
fn memory(need: &MemoryNeed) -> String {
    const GIB: u128 = 1 << 30;
    let (needed, budget) = (u128::from(need.needed), u128::from(need.budget));
    let gib = |tenths: u128| format!("{}.{} GiB", tenths / 10, tenths % 10);
    let (needed, budget) = match budget < GIB {
        true => (format!("{needed} bytes"), format!("{budget} bytes")),
        false => (gib((needed * 10).div_ceil(GIB)), gib(budget * 10 / GIB)),
    };
    format!("the formulas of this check need about {needed}, but the limit is {budget}")
}

/// The `define-fun` of the function `name` that was just expanded, and its body,
/// unless an earlier script holds them. Only a name in scope is expanded and only
/// a free one is declared, so its last declaration is the one to find.
fn defined_at(rd: &Reader, syms: &Symbols, name: u32) -> Option<(u32, u32)> {
    let definition = command_at(rd, syms.declared_at(name)?)?;
    Some((definition, items(rd, definition).nth(4)?))
}

/// The command that holds byte `at`.
fn command_at(rd: &Reader, at: u32) -> Option<u32> {
    let next = |&id: &u32| Some(rd.node(id).next).filter(|&id| id != NONE);
    let mut commands = std::iter::successors(Some(rd.first()), next);
    commands.find(|&id| rd.node(id).end > at)
}

/// The nodes inside the brackets at node `list`, and none for another node.
pub(super) fn items(rd: &Reader, list: u32) -> impl Iterator<Item = u32> + '_ {
    let some = |id| Some(id).filter(|&id| id != NONE);
    let first = some(list).filter(|&list| rd.kind(list) == NodeKind::List);
    let first = first.and_then(|list| some(rd.node(list).data));
    std::iter::successors(first, move |&id| some(rd.node(id).next))
}

/// The text of node `id` on one line of a message, without its comments. It
/// reads the text only until there is more than a message shows.
fn one_line(rd: &Reader, script: &str, id: u32) -> String {
    let Range { mut start, end } = range(rd, script, id);
    let (mut text, mut next) = (String::new(), id);
    while start < end && text.chars().count() <= MAX_QUOTED {
        #[cfg(test)]
        tests::step(1);
        let first = script.as_bytes()[start];
        let stop = match first {
            b';' => {
                text.truncate(text.trim_end().len());
                text.push(' ');
                let comment = script[start..end].find(['\n', '\r']);
                start = comment.map_or(end, |length| start + length);
                let both = script[start..end].starts_with("\r\n");
                start = (start + 1 + usize::from(both)).min(end);
                continue;
            }
            b')' => start + 1,
            _ if first.is_ascii_whitespace() => start + 1,
            // Every other byte starts the next node.
            _ => {
                let node = rd.node(next).end as usize;
                next += 1;
                match first {
                    b'(' => start + 1,
                    b'|' | b'"' => node + 1,
                    _ => node,
                }
            }
        };
        let part = script[start..stop].chars().take(MAX_QUOTED + 1);
        text.extend(part.map(|c| if c.is_whitespace() { ' ' } else { c }));
        start = stop;
    }
    shorten(&text)
}

fn arguments(count: usize) -> String {
    format!("{count} argument{}", if count == 1 { "" } else { "s" })
}

fn levels(count: usize) -> String {
    match count {
        1 => "1 level is".to_owned(),
        _ => format!("{count} levels are"),
    }
}

/// A name that may be a reserved word in its own role, as a script writes it.
fn word(name: &str) -> String {
    shorten(&Word(name).to_string())
}

/// The name of a function or operator, as a script writes it.
fn symbol(name: &str) -> String {
    shorten(&Symbol(name).to_string())
}

/// The bytes of node `id` with the marks around a quoted name or a string,
/// which its span leaves out.
pub(super) fn range(rd: &Reader, script: &str, id: u32) -> Range<usize> {
    let node = rd.node(id);
    let (start, end) = (node.start as usize, node.end as usize);
    let delimited = match rd.kind(id) {
        NodeKind::String => true,
        NodeKind::Symbol => quoted(rd, script.as_bytes(), id),
        _ => false,
    };
    if delimited {
        start - 1..end + 1
    } else {
        start..end
    }
}

/// Whether the symbol at node `id` is written between bars. In `|a|b|c|` the
/// plain name `b` has a bar on each side too, so this follows the nodes that
/// touch from the first one.
fn quoted(rd: &Reader, src: &[u8], id: u32) -> bool {
    let bar = |id: u32| src[..rd.node(id).start as usize].last() == Some(&b'|');
    // Whether the bar before this node can be the one that ends the last.
    let touches = |id: u32| bar(id) && id > 0 && rd.node(id - 1).end + 1 == rd.node(id).start;
    let mut first = id;
    while touches(first) {
        first -= 1;
    }
    #[cfg(test)]
    tests::step(id - first);
    (first + 1..=id).fold(bar(first), |before, _| !before)
}

#[cfg(test)]
mod tests;
