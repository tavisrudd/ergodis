//! Declared names written as SMT-LIB 2 text.

use std::fmt;

/// A symbol as SMT-LIB 2 writes it: bare when it is a simple symbol, and
/// between bars when it is not or is a reserved word.
pub(super) struct Symbol<'a>(pub(super) &'a str);

impl fmt::Display for Symbol<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if is_reserved_word(self.0) {
            write!(f, "|{}|", self.0)
        } else {
            Word(self.0).fmt(f)
        }
    }
}

/// A symbol a script used where it may be a reserved word in its own role,
/// such as the command `reset` or the quantifier `forall`: between bars only
/// when it is not a simple symbol.
pub(super) struct Word<'a>(pub(super) &'a str);

impl fmt::Display for Word<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if is_simple(self.0) {
            f.write_str(self.0)
        } else {
            write!(f, "|{}|", self.0)
        }
    }
}

/// Whether `name` is a nonempty run of letters, digits and the standard's
/// seventeen symbol characters that does not start with a digit. The reader
/// also takes `:` and `#` inside a bare symbol; the standard does not.
fn is_simple(name: &str) -> bool {
    let simple = |b: u8| b.is_ascii_alphanumeric() || b"~!@$%^&*_-+=<>.?/".contains(&b);
    name.bytes().all(simple) && name.bytes().next().is_some_and(|b| !b.is_ascii_digit())
}

/// The reserved words of SMT-LIB 2.7: the general ones and the command names.
pub(super) fn is_reserved_word(name: &str) -> bool {
    let general = matches!(
        name,
        "!" | "_"
            | "as"
            | "BINARY"
            | "DECIMAL"
            | "exists"
            | "forall"
            | "HEXADECIMAL"
            | "lambda"
            | "let"
            | "match"
            | "NUMERAL"
            | "par"
            | "STRING"
    );
    general || is_command(name)
}

/// The command names of SMT-LIB 2.7.
pub(super) const COMMANDS: [&str; 32] = [
    "assert",
    "check-sat",
    "check-sat-assuming",
    "declare-const",
    "declare-datatype",
    "declare-datatypes",
    "declare-fun",
    "declare-sort",
    "declare-sort-parameter",
    "define-const",
    "define-fun",
    "define-fun-rec",
    "define-funs-rec",
    "define-sort",
    "echo",
    "exit",
    "get-assertions",
    "get-assignment",
    "get-info",
    "get-model",
    "get-option",
    "get-proof",
    "get-unsat-assumptions",
    "get-unsat-core",
    "get-value",
    "pop",
    "push",
    "reset",
    "reset-assertions",
    "set-info",
    "set-logic",
    "set-option",
];

pub(super) fn is_command(name: &str) -> bool {
    COMMANDS.contains(&name)
}

#[cfg(test)]
mod tests;
