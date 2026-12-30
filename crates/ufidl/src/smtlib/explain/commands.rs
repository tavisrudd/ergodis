//! What is said of a mistake in a command itself: its name, its parts, and
//! the names and types it declares.

use super::*;
use crate::smtlib::symbols::Meaning;
use ergodis_report::{escaped, nearest};

/// The parts of each command that has a fixed number of them, and its form.
const SHAPES: [(&str, &[&str], &str); 13] = [
    (
        "declare-sort",
        &["a name", "a number of parameters"],
        "(declare-sort NAME 0)",
    ),
    (
        "declare-const",
        &["a name", "a type"],
        "(declare-const NAME TYPE)",
    ),
    (
        "declare-fun",
        &["a name", "argument types", "a result type"],
        "(declare-fun NAME (TYPE ...) TYPE)",
    ),
    (
        "define-fun",
        &["a name", "parameters", "a result type", "a body"],
        "(define-fun NAME ((NAME TYPE) ...) TYPE BODY)",
    ),
    ("assert", &["a formula"], "(assert FORMULA)"),
    ("push", &["a number"], "(push NUMBER)"),
    ("pop", &["a number"], "(pop NUMBER)"),
    ("check-sat", &[], "(check-sat)"),
    ("get-model", &[], "(get-model)"),
    ("exit", &[], "(exit)"),
    ("set-logic", &["a logic"], "(set-logic LOGIC)"),
    (
        "set-info",
        &["a keyword", "a value"],
        "(set-info :KEYWORD VALUE)",
    ),
    (
        "set-option",
        &["a keyword", "a value"],
        "(set-option :KEYWORD VALUE)",
    ),
];

/// How many parts `command` takes after its name, when it runs; `push`, `pop`
/// and the settings also take fewer.
pub(in crate::smtlib) fn parts(command: &str) -> Option<usize> {
    let shape = SHAPES.iter().find(|(name, ..)| *name == command);
    shape.map(|(_, parts, _)| parts.len())
}

const ASSUME: &str = "assert the assumptions and run `check-sat` between `(push 1)` and `(pop 1)`";

/// The types of the SMT-LIB 2.7 theories that the solver does not have.
const OTHER_TYPES: [&str; 12] = [
    "->",
    "Array",
    "BitVec",
    "Float16",
    "Float32",
    "Float64",
    "Float128",
    "FloatingPoint",
    "Real",
    "RegLan",
    "RoundingMode",
    "String",
];

/// The report of a command that the solver does not run.
pub(super) fn not_run(name: &str) -> Diagnostic {
    let quoted = word(name);
    if !is_command(name) {
        let message = format!("`{quoted}` is not an SMT-LIB command");
        let unknown = Diagnostic::new(Kind::Input, "unknown-command", message);
        return match nearest(name, COMMANDS.iter().copied()) {
            Some(near) => did_you_mean(unknown, near.to_owned()),
            None => unknown,
        };
    }
    let message = format!("`{quoted}` is not supported");
    let unsupported = Diagnostic::new(Kind::Unsupported, "unsupported-command", message);
    let help = match name {
        "get-value" => {
            "after a `sat` answer, `get-model` gives the value of every declared constant"
        }
        "check-sat-assuming" => ASSUME,
        "define-const" => "write `(define-fun NAME () TYPE VALUE)` instead",
        "define-fun-rec" | "define-funs-rec" => ONLY_EARLIER,
        "echo" | "get-info" | "get-option" => {
            "remove it; the solver prints only the answers of `check-sat` and `get-model`"
        }
        "reset" => {
            "start a new script, or put the commands to undo between `(push 1)` and `(pop 1)`"
        }
        "reset-assertions" => "put the assertions to undo between `(push 1)` and `(pop 1)`",
        _ => return unsupported,
    };
    unsupported.help(help)
}

pub(super) fn did_you_mean(diagnostic: Diagnostic, near: String) -> Diagnostic {
    let guess = diagnostic.did_you_mean(format_args!("`{}`", shorten(&near)));
    guess.replacement(near)
}

/// Whether a message shows all of `text`, so that it can be copied from it.
pub(super) fn whole(text: &str) -> bool {
    shorten(text) == text && escaped(text) == text
}

/// Whether `word` ends as the name of an SMT-LIB file does.
fn is_file_name(word: &str) -> bool {
    let word = word.trim_matches('|').to_ascii_lowercase();
    word.ends_with(".smt2") || word.ends_with(".smt")
}

fn misshapen(message: String) -> Diagnostic {
    Diagnostic::new(Kind::Input, "command-shape", message)
}

/// `parts` as a phrase: `a name, a type and a body`.
fn listed(parts: impl Iterator<Item = String>) -> String {
    match &parts.collect::<Vec<_>>()[..] {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        parts => parts.concat(),
    }
}

impl Part<'_> {
    pub(super) fn name(&self, id: u32) -> Option<&str> {
        let node = self.rd.node(id);
        let symbol = self.rd.kind(id) == NodeKind::Symbol;
        symbol.then(|| &self.script[node.start as usize..node.end as usize])
    }

    pub(super) fn quote(&self, id: u32) -> String {
        one_line(self.rd, self.script, id)
    }

    pub(super) fn items(&self, id: u32) -> Vec<u32> {
        items(self.rd, id).collect()
    }

    /// The name of the command, or nothing when it has none.
    pub(super) fn command_name(&self) -> &str {
        let head = items(self.rd, self.command).next();
        head.and_then(|head| self.name(head)).unwrap_or_default()
    }

    /// The report of a command that lacks the form its name asks for; `what`
    /// is the part that a [`Refusal::Malformed`] names.
    pub(super) fn malformed_command(&self, what: &str) -> Diagnostic {
        let command = self.command_name();
        let args = self.items(self.command);
        let args = args.get(1..).unwrap_or_default();
        let shape = SHAPES.iter().find(|(name, ..)| *name == command);
        let &(_, parts, form) = shape.unwrap_or(&("", &[], "(COMMAND ...)"));
        let text = || self.quote(self.node.unwrap_or(self.command));
        let message = match what {
            // Only the first word of the script, since the text after it may not
            // have arrived yet.
            "command" if self.command == self.rd.first() && is_file_name(&text()) => {
                return misshapen("the script is the name of a file, not its text".to_owned())
                    .help("give the text in the file, or name the file as `ergodis smt FILE`");
            }
            "command" => "a command must be in brackets".to_owned(),
            "command name" => {
                return misshapen("a command must start with its name".to_owned())
                    .label("these brackets are empty")
                    .expected(form);
            }
            "arguments" => {
                let verb = if args.len() == 1 { "is" } else { "are" };
                let message = format!("`{command}` takes no arguments, but {}", args.len());
                let refused = misshapen(format!("{message} {verb} given")).expected(form);
                return match command {
                    "check-sat" => refused.help(ASSUME),
                    _ => refused,
                };
            }
            "keyword" => format!("`{command}` takes a keyword, not `{}`", text()),
            "symbol" if command.is_empty() => {
                return misshapen("a command must start with its name".to_owned())
                    .label("this is not a name")
                    .expected(form);
            }
            "symbol" if command == "set-option" => {
                let message = "`:global-declarations` takes `true` or `false`, not";
                return misshapen(format!("{message} `{}`", text()))
                    .expected("(set-option :global-declarations true)");
            }
            "symbol" => format!("a name is needed here, not `{}`", text()),
            "type" => return self.refused_type(""),
            "numeral" if command == "declare-sort" => {
                format!(
                    "`declare-sort` takes a number of parameters, not `{}`",
                    text()
                )
            }
            "numeral" => format!("`{command}` takes a number of levels, not `{}`", text()),
            "list" if parts.len() > 1 && args.get(1).copied() == self.node => {
                let types = parts[1];
                let name = args.first().filter(|&&id| self.name(id).is_some());
                let of = name.map_or(String::new(), |&id| format!(" of `{}`", self.quote(id)));
                format!("the {types}{of} must be in brackets")
            }
            "list" => {
                return misshapen("each parameter must be in brackets with its type".to_owned())
                    .expected("(NAME TYPE)");
            }
            "define-fun parameter" => {
                let given = self.node.map_or(Vec::new(), |node| self.items(node));
                let parts = &["a name", "a type"];
                return match given[..] {
                    [name] if self.fits("a name", name) => {
                        misshapen(format!("parameter `{}` has no type", self.quote(name)))
                    }
                    _ => self.miscounted("a parameter", parts, &given),
                }
                .expected("(NAME TYPE)");
            }
            _ => {
                let command = format!("`{command}`");
                return self.miscounted(&command, parts, args).expected(form);
            }
        };
        misshapen(message).expected(form)
    }

    /// The report of `subject`, which takes `parts` but has those `given`.
    /// It names the missing ones only when the others are in their places.
    pub(super) fn miscounted(&self, subject: &str, parts: &[&str], given: &[u32]) -> Diagnostic {
        let count = given.len();
        // The last part stands for all that follow it.
        let places = parts.iter().chain(parts.last().into_iter().cycle());
        let fit = places.zip(given).all(|(part, &id)| self.fits(part, id));
        let all = listed(parts.iter().map(|part| part.to_string()));
        if count > parts.len() {
            return misshapen(match parts {
                [part] => {
                    let each = if fit { "" } else { " parts" };
                    let part = part.trim_start_matches("a ");
                    format!("{subject} takes 1 {part}, but {count}{each} are given")
                }
                _ => format!("{subject} takes {all}, but {count} parts are given"),
            });
        }
        let missing = &parts[count..];
        if let (["a body" | "a formula"], true) = (missing, fit) {
            return misshapen(format!("{subject} needs {}", missing[0]));
        }
        let label = match (fit, count) {
            (true, _) => {
                let one = |part: &str| part.starts_with("a ") || part.starts_with("one ");
                let the = |part: &&str| {
                    let name = part.split_once(' ').filter(|_| one(part));
                    format!("the {}", name.map_or(*part, |(_, name)| name))
                };
                let one = missing.len() == 1 && one(missing[0]);
                let verb = if one { "is" } else { "are" };
                let missing = listed(missing.iter().map(the));
                format!("{missing} {verb} missing")
            }
            (false, 1) => "only 1 part is given".to_owned(),
            (false, _) => format!("only {count} parts are given"),
        };
        misshapen(format!("{subject} needs {all}")).label(label)
    }

    /// Whether node `id` is certainly the `part` of a command that stands in
    /// its place, and not a later one.
    pub(super) fn fits(&self, part: &str, id: u32) -> bool {
        let kind = self.rd.kind(id);
        match part {
            "a name" => kind == NodeKind::Symbol && !self.is_type(id),
            "a type" | "a result type" => self.is_type(id),
            "argument types" => {
                let types = self.items(id).iter().all(|&item| self.is_type(item));
                kind == NodeKind::List && types && !self.is_type(id)
            }
            "parameters" => {
                let typed = |&item: &u32| matches!(self.items(item)[..], [name, sort] if self.fits("a name", name) && self.is_type(sort));
                kind == NodeKind::List && self.items(id).iter().all(typed)
            }
            "a number" => kind == NodeKind::Numeral,
            "a keyword" => kind == NodeKind::Keyword,
            "a value" => true,
            "a list of bindings" => {
                let named = |&item: &u32| matches!(self.items(item)[..], [name, _] if self.fits("a name", name));
                kind == NodeKind::List && self.items(id).iter().all(named)
            }
            _ => kind == NodeKind::Symbol || !self.items(id).is_empty(),
        }
    }

    /// The node that names the type at node `id`: `Array` in
    /// `(Array Int Int)` and `BitVec` in `(_ BitVec 8)`.
    fn naming(&self, id: u32) -> Option<u32> {
        let named = match self.items(id)[..] {
            [first, ref rest @ ..] if self.name(first) == Some("_") => *rest.first()?,
            [first, ..] => first,
            [] => id,
        };
        self.name(named).map(|_| named)
    }

    /// Whether node `id` is a type, of this solver or of another.
    fn is_type(&self, id: u32) -> bool {
        let other = |id| {
            self.name(id)
                .is_some_and(|name| OTHER_TYPES.contains(&name))
        };
        match self.name(id) {
            Some(name) => self.session.syms.is_type(name) || other(id),
            None => self.items(id).len() > 1 && self.naming(id).is_some_and(other),
        }
    }

    /// The report of a part that stands where a type must and is none here,
    /// or of the count in a `declare-sort` of the type `declared`.
    pub(super) fn refused_type(&self, declared: &str) -> Diagnostic {
        let node = self.node.unwrap_or(self.command);
        let unsupported =
            |message: String| Diagnostic::new(Kind::Unsupported, "unsupported-type", message);
        if self.command_name() == "declare-sort" {
            let name = word(declared);
            return unsupported(format!(
                "the type `{name}` is declared with parameters, which are not supported"
            ))
            .label("only 0 is supported");
        }
        let syms = &self.session.syms;
        let text = self.quote(node);
        let Some((named, name)) = self.naming(node).and_then(|id| Some((id, self.name(id)?)))
        else {
            return misshapen(format!("a type is needed here, not `{text}`"))
                .expected("Int, Bool or a declared type");
        };
        let quoted = self.quote(named);
        if syms.is_type(name) {
            return misshapen(match self.items(node).len() {
                1 => "a type without parameters is written without brackets".to_owned(),
                _ => format!("the type `{quoted}` takes no parameters"),
            });
        }
        if OTHER_TYPES.contains(&name) {
            let other = unsupported(format!("the type `{text}` is not supported"))
                .label("only Int, Bool and declared types");
            return match name {
                "Real" => other.help("if every value is a whole number, use `Int`"),
                _ => other,
            };
        }
        let message = format!("`{quoted}` is not a declared type");
        let unknown = Diagnostic::new(Kind::Input, "unknown-type", message)
            .at(place(self.script, range(self.rd, self.script, named)))
            .label("no type has this name here");
        let types = ["Int", "Bool"].into_iter().chain(OTHER_TYPES);
        let near = match name.to_ascii_lowercase().as_str() {
            "integer" => Some("Int"),
            "boolean" => Some("Bool"),
            _ => nearest(name, types.chain(syms.declared_types())),
        };
        let written = Symbol(name).to_string();
        let free = |sym| matches!(syms.meaning(sym), Meaning::Free);
        // Once the type at the end of a declaration is known, only the name is
        // left to check. A type in its place means that the two are swapped.
        let lacks_type = match (self.command_name(), &self.items(self.command)[..]) {
            ("declare-const" | "declare-fun", [_, first, .., last]) => {
                *last == named && self.fits("a name", *first)
            }
            _ => false,
        };
        if let Some(near) = near {
            did_you_mean(unknown, Symbol(near).to_string())
        } else if whole(&written)
            && lacks_type
            && !is_reserved(name)
            && syms.find(name).is_none_or(free)
        {
            unknown.help(format!("{DECLARE} with `(declare-sort {written} 0)`"))
        } else {
            unknown
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
