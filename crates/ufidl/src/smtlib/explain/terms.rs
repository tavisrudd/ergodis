//! What is said of a mistake in a formula: a name that does not mean what its
//! place needs, or an expression without the parts it needs.

use super::commands::{did_you_mean, whole};
use super::*;
use crate::smtlib::lower::{operands, Sort};
use crate::smtlib::print::is_reserved_word;
use crate::smtlib::symbols::Meaning;
use ergodis_report::nearest;

/// The operators that a misspelled name is compared with.
const OPERATORS: [&str; 14] = [
    "and", "or", "=>", "=", "distinct", "<=", "<", ">=", ">", "+", "-", "*", "not", "ite",
];

const PUT_FIRST: &str = "SMT-LIB puts the operator first";
const MUST_START: &str = "an expression in brackets must start with an operator or a function";
const BINDING: &str = "(NAME VALUE)";
const LABELLED: &str = "the label is given here";

const TO_PROVE: &str = "to prove a statement for every value, assert its opposite for new \
                        constants; `unsat` then means that it follows from the other assertions";
const NOT_ASSUMED: &str = "the solver cannot assume a statement for every value; to prove one, \
     assert its opposite for new constants; `unsat` then means that it follows from the other \
     assertions";
const TO_FIND: &str = "declare a new constant for each of its names, and assert its body for them";

/// The SMT-LIB operator for one that other languages and solvers write as
/// `text`.
fn translated(text: &str) -> Option<&'static str> {
    Some(match text {
        "==" => "=",
        "!=" => "distinct",
        "&&" => "and",
        "||" => "or",
        "implies" => "=>",
        "iff" => "=",
        "if" => "ite",
        _ => return None,
    })
}

/// Whether SMT-LIB has an operator `name`, also one that is not supported.
fn is_operator(name: &str) -> bool {
    is_reserved(name) && !matches!(name, "true" | "false" | "let" | "!" | "Int" | "Bool")
}

/// Whether operators are made of the character `c`.
fn joins(c: char) -> bool {
    "+-*/<>=!&%^~".contains(c)
}

/// Whether a part of a refused `xor` or `abs` can be copied into its
/// rewrite: it holds no `xor` or `abs` that the rewrite would keep, and no
/// `!`, whose `:named` would name a second term. Words end at brackets and
/// white space, so a quoted name such as `| xor |` also counts, which only
/// gives the general form.
fn quotable(part: &str) -> bool {
    let mut words = part.split(|c: char| c == '(' || c == ')' || c.is_whitespace());
    !words.any(|word| matches!(word, "xor" | "abs" | "!"))
}

/// What an item of a formula is there. A word such as `let` names a form only
/// as a [`Role::Head`], so the place decides and not the word.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// The whole formula.
    Formula,
    /// The first item of an expression in brackets.
    Head,
    /// An argument of an operator or function, counted from 1.
    Argument(usize),
    /// The bindings of a `let`, one of them, its name and its value.
    Bindings,
    Binding,
    Name,
    Value,
    Body,
    /// The expression of a `!`.
    Annotated,
    /// What nothing reads, such as an attribute of a `!`.
    Attribute,
}

/// An item of a formula, the list that holds it, and its role there.
#[derive(Clone, Copy)]
pub(super) struct Position {
    pub(super) node: u32,
    pub(super) list: u32,
    pub(super) role: Role,
}

fn mistake(code: &'static str, message: String) -> Diagnostic {
    Diagnostic::new(Kind::Input, code, message)
}

/// An operator that stands second in its brackets.
struct Infix {
    /// The type of its arguments, when it is known.
    wants: Option<Sort>,
    /// The expression with the operator first, when no mistake is found in it.
    swapped: Option<String>,
}

impl Infix {
    fn misplaced(&self, message: String) -> Diagnostic {
        let mistake = mistake("operator-order", message).label(PUT_FIRST);
        match &self.swapped {
            Some(swapped) => mistake.did_you_mean(format_args!("`{swapped}`")),
            None => mistake,
        }
    }
}

impl Part<'_> {
    /// The report of a form of expression that SMT-LIB has and the solver does
    /// not, when the part `at`, first in its list, starts one or is one.
    pub(super) fn special_form(&self, at: Position) -> Option<Diagnostic> {
        let rd = self.rd;
        let (list, head) = match items(rd, at.node).next() {
            Some(head) => (at.node, head),
            None => (at.list, at.node),
        };
        let word = &self.script[range(rd, self.script, head)];
        let (code, marked) = match (word, items(rd, list).skip(1).count()) {
            ("forall" | "exists", 2) => ("unsupported-quantifier", head),
            ("match" | "lambda", 2) => ("unsupported-expression", head),
            ("as", 2) | ("_", 2..) => ("unsupported-expression", list),
            _ => return None,
        };
        let message = format!("`{}` is not supported", self.quote(marked));
        let marked = range(rd, self.script, marked);
        let refused = Diagnostic::new(Kind::Unsupported, code, message);
        let refused = refused.at(place(self.script, marked));
        let formula = items(rd, self.command).nth(1)?;
        let mut parts = items(rd, formula);
        let negated = parts.next().and_then(|head| self.name(head)) == Some("not")
            && parts.next() == Some(list);
        Some(match word {
            "forall" if formula == list => refused.help(NOT_ASSUMED),
            "forall" if negated => refused.help(TO_PROVE),
            "exists" if formula == list => refused.help(TO_FIND),
            _ => refused,
        })
    }

    /// Whether the part is a number with a point.
    pub(super) fn is_decimal(&self) -> bool {
        self.node
            .is_some_and(|node| self.rd.kind(node) == NodeKind::Decimal)
    }

    /// The report of the part, a number with a point.
    pub(super) fn decimal(&self) -> Diagnostic {
        let (integer, fraction) = self.text.split_once('.').unwrap_or((self.text, ""));
        let refused = |how: &str| {
            let message = format!("`{}` is not {how} integer", shorten(self.text));
            Diagnostic::new(Kind::Unsupported, "unsupported-literal", message)
        };
        if fraction.bytes().all(|digit| digit == b'0') {
            let refused = refused("written as an");
            return match whole(integer) {
                true => refused
                    .help(format!("write `{integer}`"))
                    .replacement(integer),
                false => refused,
            };
        }
        refused("an").help(match self.is_side_of_integers() {
            Some(true) => {
                "only whole numbers are supported; multiply both sides to remove the fraction"
            }
            _ => "only whole numbers are supported",
        })
    }

    /// Whether the part is one of two sides that are compared, and the other
    /// one is an integer.
    fn is_side_of_integers(&self) -> Option<bool> {
        let at = self.position()?;
        let [operator, left, right] = self.items(at.list)[..] else {
            return None;
        };
        let compares = matches!(self.name(operator)?, "=" | "<" | "<=" | ">" | ">=");
        let other = if at.node == left { right } else { left };
        Some(compares && self.low.sort_of(&self.session.syms, other)? == Sort::Int)
    }

    /// How to write the refused `div` or `mod`, when new constants can stand for
    /// it: it is in an assertion and outside the bindings of a `let`, it divides
    /// by a positive number, and no local name is in what it divides.
    pub(super) fn division(&self, operator: &str) -> Option<String> {
        let result = match operator {
            "div" => "q",
            "mod" => "r",
            _ => return None,
        };
        let (rd, syms) = (self.rd, &self.session.syms);
        let head = self.node?;
        let [_, divided, divisor] = self.items(self.position()?.list)[..] else {
            return None;
        };
        // A part with a comment has a line break, so it is not whole.
        let [x, n] = [divided, divisor].map(|id| &self.script[range(rd, self.script, id)]);
        let in_binding = self.around(head).any(|at| at.role == Role::Bindings);
        let positive =
            rd.kind(divisor) == NodeKind::Numeral && n.bytes().any(|digit| digit != b'0');
        let local = |id: u32| {
            let sym = self.name(id).and_then(|name| syms.find(name));
            sym.is_some_and(|sym| self.low.local(sym).is_some())
        };
        // The new names must mean nothing in the script up to the end of this
        // command; the text after it may not have arrived yet.
        let end = rd.node(self.command).end;
        let used = |name: &str| {
            let mut symbols = 0..rd.symbol_count() as u32;
            let here = |symbol| {
                rd.first_seen(symbol) < end
                    && rd.symbol(self.script.as_bytes(), symbol) == name.as_bytes()
            };
            self.low.knows(syms, name) || symbols.any(here)
        };
        // A part of a defined function is in no `assert`.
        let stands = self.command_name() == "assert"
            && !in_binding
            && positive
            && whole(x)
            && whole(n)
            && !(divided..divisor).any(local)
            && !used("q")
            && !used("r");
        stands.then(|| {
            format!(
                "{DIVISION}, then assert `(= {x} (+ (* {n} q) r))`, \
                 `(<= 0 r)` and `(< r {n})`, and use {result}"
            )
        })
    }

    /// How to write the refused `xor` or `abs` with supported operators: the
    /// expression itself rewritten when its parts can be quoted whole, and the
    /// general form otherwise.
    pub(super) fn rewritten(&self, operator: &str) -> Option<String> {
        let general = match operator {
            "xor" => "write `(not (= p q))` in place of `(xor p q)`, and nest it for more formulas",
            "abs" => "write `(ite (< x 0) (- x) x)` in place of `(abs x)`",
            _ => return None,
        };
        let parts = self.position().map(|at| self.items(at.list));
        let quoted: Option<Vec<&str>> = parts.and_then(|parts| {
            let parts = parts.get(1..)?.iter();
            // A part with a comment has a line break, so it is not whole.
            let quoted = parts.map(|&id| &self.script[range(self.rd, self.script, id)]);
            quoted
                .map(|part| (whole(part) && quotable(part)).then_some(part))
                .collect()
        });
        let written = match (operator, quoted.as_deref()) {
            // `xor` is left-associative: `(xor p q r)` is `(xor (xor p q) r)`.
            ("xor", Some([first, rest @ ..])) if !rest.is_empty() => {
                rest.iter().fold((*first).to_owned(), |left, right| {
                    format!("(not (= {left} {right}))")
                })
            }
            ("abs", Some([x])) => format!("(ite (< {x} 0) (- {x}) {x})"),
            _ => return Some(general.to_owned()),
        };
        match whole(&written) {
            true => Some(format!("write `{written}` instead")),
            false => Some(general.to_owned()),
        }
    }

    /// The report of `name`, which has no meaning that its place allows.
    pub(super) fn undeclared(&self, name: &str) -> Diagnostic {
        let quoted = word(name);
        let unknown = |message| mistake("unknown-symbol", message);
        let (Some(node), Some(at)) = (self.node, self.position()) else {
            return unknown(format!("`{quoted}` is not declared"));
        };
        let infix = self.infix(at);
        let first = at.role == Role::Head;
        let other_role = if first {
            self.value_first(at, name, infix.as_ref())
        } else {
            self.without_arguments(name)
        };
        if let Some(diagnostic) = other_role {
            return diagnostic;
        }
        if self.is_beside_its_binding(node) {
            return unknown(format!("`{quoted}` has no value here"))
                .label("the names of a `let` can be used only in its body");
        }
        let syms = &self.session.syms;
        if syms.is_type(name) {
            return unknown(format!("`{quoted}` is a type, not a constant or function"));
        }
        let label = self.label(node, name);
        // A label that `pop` removed is still called a label.
        let is_label = |at| label.is_some_and(|label| self.rd.node(label).start == at);
        let popped = |&sym: &u32| syms.popped(sym) && !syms.declared_at(sym).is_some_and(is_label);
        if let Some(sym) = syms.find(name).filter(popped) {
            let removed = unknown(format!("`{quoted}` is no longer declared"));
            let removed = removed.label("`pop` removed its declaration");
            return self.beside(removed, syms.declared_at(sym), "declared here");
        }
        if is_reserved_word(name) {
            let role = ["constant", "function or operator"][usize::from(first)];
            return unknown(format!("`{quoted}` is not the name of a {role} here"));
        }
        if let Some(label) = label {
            let is = format!("`{quoted}` is a `:named` label");
            if first {
                // SMT-LIB gives a label no arguments.
                return self.next_to(unknown(format!("{is}, not a function")), label, LABELLED);
            }
            let message = format!("{is}, which is not supported in a formula");
            let refused = Diagnostic::new(Kind::Unsupported, "unsupported-expression", message);
            let refused = self.next_to(refused, label, LABELLED);
            let define = format!("(define-fun {} () TYPE ...)", Symbol(name));
            return match whole(&define) {
                true => refused.help(format!(
                    "repeat the expression, or define it first with `{define}`"
                )),
                false => refused.help("repeat the expression"),
            };
        }
        // Before an operator in the wrong place, a value was meant.
        let value = !first || infix.is_some();
        if let Some(diagnostic) = self.foreign(at, name, value) {
            return diagnostic;
        }
        let unknown = unknown(format!("`{quoted}` is not declared"))
            .label("no constant or function has this name");
        match self.similar(name, value, &unknown) {
            Some(diagnostic) => diagnostic,
            None => match self.declaration(at, name, infix.as_ref()) {
                Some(help) => unknown.help(help),
                None => unknown,
            },
        }
    }

    /// The last place before `node` where a `:named` gives the label `name`.
    pub(super) fn label(&self, node: u32, name: &str) -> Option<u32> {
        let mut labels = (1..node).rev().filter(|&id| self.is_label(id));
        labels.find(|&id| self.name(id) == Some(name))
    }

    /// Whether a `:named` gives the name at node `id` as a label.
    fn is_label(&self, id: u32) -> bool {
        self.rd.kind(id - 1) == NodeKind::Keyword
            && self.rd.node(id - 1).next == id
            && self.name(id).is_some()
            && self.script[range(self.rd, self.script, id - 1)] == *":named"
    }

    /// The operator after the item at `at`, when that is the first of a list.
    fn infix(&self, at: Position) -> Option<Infix> {
        let (rd, syms, node) = (self.rd, &self.session.syms, at.node);
        let text = |id: u32| &self.script[range(rd, self.script, id)];
        let second = items(rd, at.list)
            .nth(1)
            .filter(|_| at.role == Role::Head)?;
        let name = self.name(second)?;
        let translated = translated(text(second));
        if self.low.knows(syms, name) || (translated.is_none() && !is_operator(name)) {
            return None;
        }
        let operator = translated.unwrap_or(name);
        let takes = operands(syms, operator);
        let wants = takes.as_ref().and_then(|takes| takes.sort);
        let binary =
            takes.is_some_and(|takes| takes.supported && takes.least <= 2 && takes.most > 1);
        let third = rd.node(second).next;
        let swapped = || {
            if !binary || third == NONE || rd.node(third).next != NONE {
                return None;
            }
            // A part with a comment has a line break, so it is not whole.
            let swapped = format!("({operator} {} {})", text(node), text(third));
            if !whole(&swapped) {
                return None;
            }
            let [left, right] = [node, third].map(|id| self.low.sort_of(syms, id));
            let unknown = |id| rd.kind(id) != NodeKind::Numeral;
            let nonlinear = operator == "*" && unknown(node) && unknown(third);
            let fit = left.is_some() && left == right && (wants.is_none() || wants == left);
            (fit && !nonlinear).then_some(swapped)
        };
        Some(Infix {
            wants,
            swapped: swapped(),
        })
    }

    /// The report of a constant or another value that stands first in its
    /// brackets, where an operator or a function must.
    fn value_first(&self, at: Position, name: &str, infix: Option<&Infix>) -> Option<Diagnostic> {
        let syms = &self.session.syms;
        let sort = self.low.value_sort(syms, name)?;
        let sym = syms.find(name)?;
        let how = match syms.meaning(sym) {
            _ if self.low.local(sym).is_some() => None,
            Meaning::Const { .. } => Some("declared"),
            Meaning::Def(_) => Some("defined"),
            _ => None,
        };
        // A constant has a declaration; a `let` name, a parameter, `true` and
        // `false` have none.
        let (noun, here) = match how {
            Some(_) => ("constant", ""),
            None => ("value", " here"),
        };
        let is = format!("`{}` is a {noun}{here}", word(name));
        if let Some(infix) = infix {
            return Some(infix.misplaced(format!("{is}, so it cannot come first")));
        }
        let given = items(self.rd, at.list).skip(1).count();
        let refused =
            mistake("not-a-function", format!("{is}, not a function")).label(match given {
                0 => format!("a {noun} is written without brackets"),
                given => format!("applied to {} here", arguments(given)),
            });
        Some(match how {
            Some(how) => {
                let origin = format!("{how} as a constant of type {}", syms.sort_name(sort));
                self.beside(refused, syms.declared_at(sym), &shorten(&origin))
            }
            None => refused,
        })
    }

    /// The report of a function or an operator that stands for a value.
    fn without_arguments(&self, name: &str) -> Option<Diagnostic> {
        let syms = &self.session.syms;
        let sym = syms.find(name)?;
        let takes = match syms.meaning(sym) {
            Meaning::Func { signature, .. } => syms.signature(*signature).len(),
            Meaning::Macro(template) => self.low.parameters(*template),
            _ if is_operator(name) => 0,
            _ => return None,
        };
        let quoted = word(name);
        let message = match takes {
            0 => format!("`{quoted}` is an operator and needs arguments"),
            takes => format!("`{quoted}` is a function and needs {}", arguments(takes)),
        };
        let missing = mistake("missing-arguments", message).label("used without arguments");
        Some(self.beside(missing, syms.declared_at(sym), "declared here"))
    }

    /// The report of an unknown name that is a number or an operator in other
    /// languages. It stands for a `value` or for a function.
    fn foreign(&self, at: Position, name: &str, value: bool) -> Option<Diagnostic> {
        let quoted = word(name);
        if let Some(operator) = translated(self.text) {
            let mistake = mistake("unknown-symbol", format!("`{quoted}` is not an operator"));
            return Some(match value {
                true => mistake,
                false => mistake
                    .help(format!("use `{operator}`"))
                    .replacement(operator),
            });
        }
        let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
        let number = self.text.strip_prefix('-')?;
        let (whole_part, fraction) = number.split_once('.').unwrap_or((number, "0"));
        if whole_part.is_empty() || !digits(whole_part) || !digits(fraction) {
            return None;
        }
        let message = format!("`{quoted}` is read as a name, not a number");
        let mistake = mistake("negative-number", message);
        let written = format!("(- {number})");
        // In brackets of its own, the name alone cannot be replaced.
        let marked = match value {
            true => at.node,
            false if items(self.rd, at.list).nth(1).is_none() => at.list,
            false => return Some(mistake),
        };
        Some(match digits(number) && whole(&written) {
            true => mistake
                .at(place(self.script, range(self.rd, self.script, marked)))
                .help(format!("write `{written}`"))
                .replacement(written),
            false => mistake,
        })
    }

    /// The report `unknown` of `name` with the name that was probably meant: one
    /// of a `value`, or one of a function or operator.
    fn similar(&self, name: &str, value: bool, unknown: &Diagnostic) -> Option<Diagnostic> {
        let syms = &self.session.syms;
        let negated = self.text.strip_prefix('-').filter(|_| value);
        if let Some(rest) =
            negated.filter(|rest| self.low.value_sort(syms, rest) == Some(Sort::Int))
        {
            return Some(did_you_mean(
                unknown.clone(),
                format!("(- {})", Symbol(rest)),
            ));
        }
        let is_local = |sym: &u32| self.low.local(*sym).is_some();
        let near = if value {
            let locals = self.low.locals().map(|sym| syms.name(sym));
            let constants = syms.named(|m| matches!(m, Meaning::Const { .. } | Meaning::Def(_)));
            nearest(name, locals.chain(constants).chain(["true", "false"]))
        } else {
            let functions = syms.named(|m| matches!(m, Meaning::Func { .. } | Meaning::Macro(_)));
            nearest(name, functions.chain(OPERATORS))
        }?;
        let sym = syms.find(near);
        let hidden = sym.as_ref().is_some_and(is_local);
        // In `count+1`, the near name is a part and not what was meant.
        let within = self.text == name && name.split(joins).any(|part| part == near);
        if within || (hidden && !value) {
            return None;
        }
        let declared = sym
            .filter(|_| !hidden)
            .and_then(|sym| syms.declared_at(sym));
        let guess = did_you_mean(unknown.clone(), Symbol(near).to_string());
        Some(self.beside(guess, declared, "a similar name"))
    }

    /// How to declare the unknown `name` at `node`, if that alone would do.
    fn declaration(&self, at: Position, name: &str, infix: Option<&Infix>) -> Option<String> {
        // `x+1` is one name, but probably meant as an expression.
        if self.text == name && name.contains(joins) {
            return None;
        }
        let name = Symbol(name).to_string();
        if !whole(&name) {
            return None;
        }
        let wanted = match infix {
            Some(infix) => infix.wants,
            None if at.role != Role::Head => self.wanted(at),
            // A constant is written without brackets.
            None if items(self.rd, at.list).nth(1).is_none() => return None,
            None => {
                let declare = format!("(declare-fun {name} (TYPE ...) TYPE)");
                return Some(format!("{DECLARE} with `{declare}`"));
            }
        };
        Some(match wanted {
            Some(sort) => {
                let sort = self.session.syms.sort_name(sort);
                format!("{DECLARE}, for example `(declare-const {name} {sort})`")
            }
            None => format!("{DECLARE} with `(declare-const {name} TYPE)`"),
        })
    }

    /// The type that the place `at` needs, when the operator or command around
    /// it says so by itself.
    fn wanted(&self, at: Position) -> Option<Sort> {
        match at.role {
            Role::Formula => (self.command_name() == "assert").then_some(Sort::Bool),
            Role::Argument(index) => match self.name(items(self.rd, at.list).next()?)? {
                "ite" => (index == 1).then_some(Sort::Bool),
                operator => operands(&self.session.syms, operator)?.sort,
            },
            _ => None,
        }
    }

    /// Where the refused part stands in the formula of an `assert` or the body
    /// of a `define-fun`, or nothing when it is elsewhere in the command.
    pub(super) fn position(&self) -> Option<Position> {
        let node = self.node?;
        self.around(node).last().filter(|at| at.node == node)
    }

    /// The items that hold `node`, from the whole formula inwards, and `node`.
    /// The walk passes each item of the command at most once.
    fn around(&self, node: u32) -> impl Iterator<Item = Position> + '_ {
        let formula = match self.command_name() {
            "assert" => items(self.rd, self.command).nth(1),
            "define-fun" => items(self.rd, self.command).nth(4),
            _ => None,
        };
        let whole = formula.map(|formula| Position {
            node: formula,
            list: self.command,
            role: Role::Formula,
        });
        std::iter::successors(whole, move |at| {
            let list = at.node;
            let mut word = None;
            // Nodes are numbered in the order of the text.
            let before = items(self.rd, list).enumerate().take_while(|&(_, item)| {
                #[cfg(test)]
                super::tests::step(1);
                item <= node
            });
            let (index, item) = before
                .inspect(|&(index, item)| {
                    if index == 0 {
                        word = self.name(item);
                    }
                })
                .last()?;
            let role = match (at.role, word, index) {
                (Role::Bindings, ..) => Role::Binding,
                (Role::Binding, _, 0) => Role::Name,
                (Role::Binding, _, 1) => Role::Value,
                (Role::Binding | Role::Head | Role::Name | Role::Attribute, ..) => Role::Attribute,
                (_, _, 0) => Role::Head,
                (_, Some("let"), 1) => Role::Bindings,
                (_, Some("let"), 2) => Role::Body,
                (_, Some("!"), 1) => Role::Annotated,
                (_, Some("let" | "!"), _) => Role::Attribute,
                _ => Role::Argument(index),
            };
            Some(Position {
                node: item,
                list,
                role,
            })
        })
    }

    /// Whether the name at `node` stands in the bindings of a `let` that binds
    /// it.
    fn is_beside_its_binding(&self, node: u32) -> bool {
        let mut lets = self.around(node).filter(|at| at.role == Role::Bindings);
        lets.any(|bindings| self.bound_in(bindings.node, node).is_some())
    }

    /// The first place in `list`, the bindings of a `let` or the parameters of a
    /// `define-fun`, of the name at `node`.
    fn bound_in(&self, list: u32, node: u32) -> Option<u32> {
        let id = |node| (self.rd.kind(node) == NodeKind::Symbol).then(|| self.rd.node(node).data);
        let mut names = items(self.rd, list).filter_map(|pair| items(self.rd, pair).next());
        names.find(|&name| id(name).is_some() && id(name) == id(node))
    }

    /// The report of `name`, which a labelled expression takes from a `let` or
    /// from the parameters around it.
    pub(super) fn labelled(&self, name: &str) -> Diagnostic {
        let (rd, node) = (self.rd, self.node.unwrap_or(self.command));
        let by_let = self.around(node).any(|at| {
            let bindings = items(rd, at.list).nth(1).filter(|_| at.role == Role::Body);
            bindings.is_some_and(|list| self.bound_in(list, node).is_some())
        });
        let (binder, value) = match by_let {
            true => ("which a `let` around it binds", "only inside the `let`"),
            false => (
                "a parameter of the function",
                "only where the function is used",
            ),
        };
        let name = word(name);
        let message = format!("a `:named` expression cannot use `{name}`, {binder}");
        let refused = mistake("label-scope", message).label(format!("has a value {value}"));
        // Around the outermost `let` of a function there are still parameters.
        let parameters = items(rd, self.command)
            .nth(2)
            .filter(|_| self.command_name() != "assert");
        let refused = match parameters.and_then(|list| items(rd, list).next()) {
            Some(_) => refused.help("leave the label out"),
            None => refused.help("leave the label out, or put it on the outermost `let`"),
        };
        let annotated = self.around(node).filter(|at| at.role == Role::Annotated);
        let labels =
            annotated.filter_map(|at| items(rd, at.list).skip(2).find(|&id| self.is_label(id)));
        match labels.last() {
            Some(label) => self.next_to(refused, label, LABELLED),
            None => refused,
        }
    }

    /// The report of `name`, which a `let` or the parameters of a `define-fun`
    /// hold twice.
    pub(super) fn repeated(&self, name: &str) -> Diagnostic {
        let name = word(name);
        let (rd, node) = (self.rd, self.node.unwrap_or(self.command));
        let lets = self.around(node).filter(|at| at.role == Role::Bindings);
        let (list, message, how) = match lets.last() {
            Some(at) => {
                let message = format!("one `let` gives `{name}` two values");
                (Some(at.node), message, "given a value")
            }
            None => {
                let message = format!("two parameters are named `{name}`");
                (items(rd, self.command).nth(2), message, "named")
            }
        };
        let first = list.and_then(|list| self.bound_in(list, node));
        let again = mistake("name-taken", message).label(format!("{how} again here"));
        match first {
            Some(first) => self.next_to(again, first, &format!("{how} here first")),
            None => again,
        }
    }

    /// The report of an expression that lacks the form its operator needs, for
    /// the part `at`; `what` names it, as a [`Refusal::Malformed`] does.
    pub(super) fn malformed_term(&self, what: &str, at: Position) -> Diagnostic {
        let shape = |message: &str| mistake("term-shape", message.to_owned());
        let given = self.items(at.node);
        let form = "(let ((NAME VALUE) ...) BODY)";
        let miscounted = |subject, parts, given| {
            let mut mistake = self.miscounted(subject, parts, given);
            mistake.code = "term-shape";
            mistake
        };
        match what {
            "let" => {
                let parts = &["a list of bindings", "one body"];
                miscounted("`let`", parts, given.get(1..).unwrap_or_default()).expected(form)
            }
            "let binding" => {
                let parts = &["a name", "a value"];
                miscounted("a binding of `let`", parts, &given).expected(BINDING)
            }
            "list" if at.role == Role::Bindings => {
                shape("the bindings of `let` must be in brackets").expected(form)
            }
            "list" => {
                shape("each binding of `let` must be in brackets with its value").expected(BINDING)
            }
            "annotation" => {
                let mistake = shape("`!` needs an expression, then attributes")
                    .expected("(! EXPRESSION :ATTRIBUTE VALUE ...)");
                // The refused part is the expression or one of its attributes.
                let attribute = at.role == Role::Attribute;
                let list = if attribute { at.list } else { at.node };
                let mut given = items(self.rd, list).skip(1);
                match (given.next(), given.next()) {
                    (Some(first), _) if self.rd.kind(first) == NodeKind::Keyword => mistake
                        .at(place(self.script, range(self.rd, self.script, list)))
                        .label("the expression must come first"),
                    _ if attribute => mistake.label("this is not an attribute"),
                    (Some(_), None) => mistake.label("the attributes are missing"),
                    _ => mistake,
                }
            }
            "symbol" if at.role == Role::Name => {
                let text = self.quote(at.node);
                shape(&format!("a name is needed here, not `{text}`")).expected(BINDING)
            }
            "symbol" => match self.infix(at) {
                Some(infix) => infix.misplaced(MUST_START.to_owned()),
                None => shape(MUST_START).label("this is not a name"),
            },
            _ => shape("an expression cannot be empty"),
        }
    }
}

#[cfg(test)]
mod tests;
