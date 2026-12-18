//! What is said of a value whose type does not fit its place.

use super::terms::Role;
use super::*;
use crate::smtlib::refusal::AppliedFunction;

/// Parts are quoted only while the message stays shorter than this many
/// characters.
const FIRST_LINE: usize = 100;

const DECLARED: &str = "declared here";

/// The function that a refused argument was given to, unless it is built in.
fn function(mismatch: &SortMismatch) -> Option<&AppliedFunction> {
    let applied = mismatch.applied.as_ref();
    applied.filter(|applied| !is_reserved(&applied.name))
}

impl Part<'_> {
    /// The report of an argument, result or body of the wrong type. A part
    /// without a node has no text to quote and no place beside it.
    pub(super) fn mismatched(&self, mismatch: &SortMismatch) -> Diagnostic {
        let expected = shorten(&mismatch.expected);
        let found = match shorten(&mismatch.found) {
            // Two types can share a name, or as much of it as is shown.
            same if same == expected => format!("another type named {same}"),
            other => other,
        };
        let mut message = self.misfit(mismatch, &expected, &found, true);
        if message.chars().count() >= FIRST_LINE {
            message = self.misfit(mismatch, &expected, &found, false);
        }
        let code = match function(mismatch) {
            Some(_) => "argument-type",
            None => "type-mismatch",
        };
        let mistake = Diagnostic::new(Kind::Input, code, message).label(format!("this is {found}"));
        match self.fixed_by(mismatch, &expected) {
            Some((id, why)) => self.next_to(mistake, id, &why),
            None => mistake,
        }
    }

    /// The message: what needs the type `expected`, and that this part has the
    /// type `found`. Parts of the script are `quoted` or only referred to.
    fn misfit(&self, mismatch: &SortMismatch, expected: &str, found: &str, quoted: bool) -> String {
        let quote = |id: Option<u32>| Some(format!("`{}`", self.quote(id.filter(|_| quoted)?)));
        let part = quote(self.node);
        let given = |other: &str| format!("{} is {found}", part.as_deref().unwrap_or(other));
        let name = mismatch.applied.as_ref().map_or("", |f| &*f.name);
        match (mismatch.context, name) {
            ("assert", _) => format!("`assert` needs a Bool, but this is {found}"),
            ("condition", _) => {
                let given = given("this one");
                format!("the condition of `ite` must be Bool, but {given}")
            }
            ("branches", _) => {
                format!("the two results of `ite` have different types: {expected} and {found}")
            }
            ("define-fun body", _) => {
                let name = quote(self.neighbour(1)).unwrap_or("a function".to_owned());
                format!("{name} is declared to return {expected}, but its body is {found}")
            }
            ("argument", "=" | "distinct") => {
                let types = match (quote(self.neighbour(1)), &part) {
                    (Some(first), Some(part)) => {
                        format!("{first} is {expected} and {part} is {found}")
                    }
                    _ => format!("is given {expected} and {found}"),
                };
                format!("`{name}` compares values of one type, but {types}")
            }
            ("argument", _) => {
                let name = self.applied(self.neighbour(0), name);
                // Arguments are counted before their types are compared, so a
                // function takes as many as it is given.
                let several = function(mismatch).is_some() && self.neighbour(2).is_some();
                match self.argument().filter(|_| several) {
                    Some(index) => {
                        let given = given("this one");
                        format!("`{name}` needs {expected} as argument {index}, but {given}")
                    }
                    None => format!("`{name}` needs {expected}, but {}", given("one argument")),
                }
            }
            _ => format!("{expected} is needed here, but this is {found}"),
        }
    }

    /// The part of the script that made the type `expected` necessary, and
    /// what to say of it.
    fn fixed_by(&self, mismatch: &SortMismatch, expected: &str) -> Option<(u32, String)> {
        let name = mismatch.applied.as_ref().map_or("", |f| &*f.name);
        let (id, declared) = match (mismatch.context, name) {
            ("branches", _) => (self.neighbour(2), false),
            ("argument", "=" | "distinct") => (self.neighbour(1), false),
            ("define-fun body", _) => (self.neighbour(3), true),
            ("argument", _) => match function(mismatch) {
                Some(function) => (self.parameter_type(function), true),
                None => (self.declared_here(), true),
            },
            _ => return None,
        };
        let why = match declared {
            true => DECLARED.to_owned(),
            false => format!("this is {expected}"),
        };
        Some((id?, why))
    }

    /// Item `index` of the list that holds this part.
    fn neighbour(&self, index: usize) -> Option<u32> {
        items(self.rd, self.position()?.list).nth(index)
    }

    /// Which argument this part is, counted from 1.
    fn argument(&self) -> Option<usize> {
        match self.position()?.role {
            Role::Argument(index) => Some(index),
            _ => None,
        }
    }

    /// The function or operator at node `head` of an application, as the script
    /// writes it. When another script holds the application, there is only the
    /// `name`.
    pub(super) fn applied(&self, head: Option<u32>, name: &str) -> String {
        head.map_or_else(|| symbol(name), |head| self.quote(head))
    }

    /// The function that this part applies, as [`Part::applied`] writes it.
    pub(super) fn function(&self, name: &str) -> String {
        let head = self.node.and_then(|node| items(self.rd, node).next());
        self.applied(head, name)
    }

    /// The name in the declaration of this part, when the part is a constant
    /// that the script declares. A `let` name or a parameter can hide one.
    fn declared_here(&self) -> Option<u32> {
        let sym = self.session.syms.find(self.name(self.node?)?)?;
        let at = self.session.syms.declared_at(sym)?;
        let hidden = self.low.local(sym).is_some();
        (!hidden).then(|| self.rd.starting_at(at))
    }

    /// The type of the parameter that this part is the argument for, where the
    /// script declares `function`.
    fn parameter_type(&self, function: &AppliedFunction) -> Option<u32> {
        let declaration = command_at(self.rd, function.declared?)?;
        let parameters = items(self.rd, declaration).nth(2)?;
        let parameter = items(self.rd, parameters).nth(self.argument()?.checked_sub(1)?)?;
        // In a `define-fun`, it stands in brackets after its name.
        Some(items(self.rd, parameter).nth(1).unwrap_or(parameter))
    }
}

#[cfg(test)]
mod tests;
