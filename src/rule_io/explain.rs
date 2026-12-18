//! Why a rule text is refused, by place. `parse_rules` decides what a rule
//! is. This module reads a refused text once more, keeps every position, and
//! says at most one thing about each rule. It never accepts anything.

mod tokens;

use self::tokens::{closing, pieces, step, tokens, Sign, Token};
use super::text::usable;
use super::{Diagnostic, Kind, LimitValue, Report};
use crate::document::mistakes::counted;
use ergodis_contract::rule_contract::{parse_rules, MAX_IDENTIFIER_BYTES};
use ergodis_report::{escaped, shorten, Span, MAX_SHOWN};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use Sign::*;

const NAMES: &str = "a name has only unaccented letters, digits and `_`, and starts with a letter";

/// A mistake whose positions are not yet lines and columns, which would cost
/// a pass over the text for each.
struct Mistake {
    range: Range<usize>,
    related: Option<(Range<usize>, String)>,
    limit: Option<u64>,
    diagnostic: Diagnostic,
}

impl Mistake {
    fn new(
        kind: Kind,
        code: &'static str,
        message: impl Into<String>,
        range: Range<usize>,
    ) -> Self {
        Self {
            range,
            related: None,
            limit: None,
            diagnostic: Diagnostic::new(kind, code, message),
        }
    }
    fn shape(message: impl Into<String>, range: Range<usize>) -> Self {
        Self::new(Kind::Input, "rule-shape", message, range)
    }
    fn unsupported(code: &'static str, message: impl Into<String>, range: Range<usize>) -> Self {
        Self::new(Kind::Unsupported, code, message, range)
    }
    fn limit(code: &'static str, message: String, range: Range<usize>, most: u64) -> Self {
        Self {
            limit: Some(most),
            ..Self::new(Kind::Limit, code, message, range)
        }
    }
    fn label(self, label: impl Into<String>) -> Self {
        self.with(|diagnostic| diagnostic.label(label))
    }
    fn with(mut self, more: impl FnOnce(Diagnostic) -> Diagnostic) -> Self {
        self.diagnostic = more(self.diagnostic);
        self
    }
    fn placed(self, text: &str) -> Diagnostic {
        let place = |range| Span::new("rules", text, range);
        let diagnostic = self.diagnostic.at(place(self.range));
        match self.related {
            Some((range, message)) => diagnostic.related(place(range), message),
            None => diagnostic,
        }
    }
}

/// A relation with its arguments: `edge(x, y)`.
struct Atom<'a> {
    range: Range<usize>,
    name: &'a str,
    arguments: Vec<(&'a str, Range<usize>)>,
}

impl<'a> Atom<'a> {
    fn variables(&self) -> impl Iterator<Item = &(&'a str, Range<usize>)> {
        let arguments = self.arguments.iter();
        arguments.filter(|(text, _)| text.starts_with(|c: char| c.is_ascii_alphabetic()))
    }
    fn written(&self) -> String {
        let arguments: Vec<&str> = self.arguments.iter().map(|(text, _)| *text).collect();
        format!("{}({})", self.name, arguments.join(", "))
    }
}

/// The place of every relation, by rule, in a text that `parse_rules` read.
/// The left side comes first.
pub(super) fn relations(text: &str) -> Vec<Vec<Range<usize>>> {
    let (tokens, mut mistakes, stopped) = tokens(text);
    let pieces = pieces(&tokens, &mut mistakes, stopped);
    let names = pieces.into_iter().map(|(range, _)| {
        let pairs = tokens[range].windows(2);
        let names = pairs.filter(|pair| pair[1].sign == Open);
        names.map(|pair| pair[0].range()).collect()
    });
    names.collect()
}

/// What is wrong with the rules: wrong types alone, then at most five other
/// mistakes in the order of the text, then one limit.
/// `given` are the relations of the facts.
pub(super) fn report(text: &str, integers: bool, given: &[&str]) -> Report {
    let (mut report, mut limit) = (Report::default(), None);
    for mistake in mistakes(text, integers, given) {
        if let Some(most) = mistake.limit {
            limit.get_or_insert((mistake, most));
        } else if report.diagnostics.len() < MAX_SHOWN {
            report.push(mistake.placed(text));
        } else {
            report.omitted += 1;
        }
    }
    match limit {
        Some((mistake, most)) if report.is_empty() => {
            Report::limit(mistake.placed(text), Some(LimitValue::Count(most)))
        }
        _ => report,
    }
}

fn mistakes(text: &str, integers: bool, given: &[&str]) -> Vec<Mistake> {
    let (tokens, mut mistakes, stopped) = tokens(text);
    let pieces = pieces(&tokens, &mut mistakes, stopped);
    let words = tokens.iter().filter(|token| token.sign == Name);
    let mut taken: BTreeSet<&str> = words.map(|token| &text[token.range()]).collect();
    taken.extend(given);
    let mut arities = BTreeMap::<&str, (usize, Range<usize>)>::new();
    let (mut disputed, mut mixed) = (BTreeSet::new(), Vec::new());
    for (range, period) in pieces {
        let tokens = &tokens[range];
        let mut reader = Reader {
            text,
            taken: &mut taken,
            tokens,
            next: 0,
            period,
        };
        let atoms = match reader.rule() {
            Ok(atoms) => atoms,
            Err(mistake) => {
                mistakes.push(*mistake);
                continue;
            }
        };
        let arguments = || atoms.iter().flat_map(|atom| &atom.arguments);
        let integer = arguments().find(|(text, _)| text.starts_with(|c: char| c.is_ascii_digit()));
        if let Some((integer, range)) = integer.filter(|_| !integers) {
            let message =
                format!("this rule has the integer label {integer}, but the facts use text");
            let mistake = Mistake::new(Kind::Type, "mixed-labels", message, range.clone());
            let expected = "labels that are all text or all integers";
            mixed.push(mistake.with(|diagnostic| diagnostic.expected(expected)));
        }
        if let Some(mistake) = reader.unusable(&atoms) {
            mistakes.push(mistake);
            continue;
        }
        // Only a rule without a mistake of its own says how long a relation
        // is, and a relation with two lengths is one mistake.
        for atom in &atoms {
            let found = atom.arguments.len();
            let (first, place) = arities
                .entry(atom.name)
                .or_insert((found, atom.range.clone()));
            if *first != found && disputed.insert(atom.name) {
                let name = atom.name;
                let has = counted(*first, "argument");
                let message = format!("`{name}` has {has} in one place and {found} in another");
                let range = atom.range.clone();
                let mistake = Mistake::new(Kind::Input, "argument-count", message, range);
                mistakes.push(Mistake {
                    related: Some((place.clone(), has)),
                    ..mistake.label(counted(found, "argument"))
                });
            }
        }
    }
    if !mixed.is_empty() {
        return mixed;
    }
    mistakes.sort_by_key(|mistake| mistake.range.start);
    mistakes
}

type Read<T> = Result<T, Box<Mistake>>;

/// Reads the tokens of one rule up to its first mistake.
struct Reader<'a, 'b> {
    text: &'a str,
    /// Every name in the rules, the facts and earlier advice.
    taken: &'b mut BTreeSet<&'a str>,
    tokens: &'a [Token],
    next: usize,
    period: Option<Token>,
}

impl<'a> Reader<'a, '_> {
    fn sign(&self, ahead: usize) -> Option<Sign> {
        self.tokens.get(self.next + ahead).map(|token| token.sign)
    }
    fn written(&self, range: Range<usize>) -> String {
        let words: Vec<&str> = self.text[range].split_whitespace().collect();
        shorten(&words.join(" "))
    }
    /// All of the rule, with its period.
    fn whole(&self) -> Range<usize> {
        let first = self.tokens.first().or(self.period.as_ref());
        let last = self.period.as_ref().or(self.tokens.last());
        first.map_or(0, |token| token.start)..last.map_or(0, |token| token.end)
    }
    /// From the token at `first` to the last one before a comma, an arrow or
    /// the closing bracket around it.
    fn part(&self, first: usize) -> &'a [Token] {
        let mut depth = 0;
        let ends = |token: &Token| {
            step();
            match token.sign {
                Open => depth += 1,
                Close => depth -= 1,
                _ => {}
            }
            depth < 0 || depth == 0 && matches!(token.sign, Comma | Arrow)
        };
        let rest = &self.tokens[first..];
        &rest[..rest.iter().position(ends).unwrap_or(rest.len())]
    }

    fn rule(&mut self) -> Read<Vec<Atom<'a>>> {
        let Some(first) = self.tokens.first() else {
            let message = "there is no rule before this `.`";
            return Err(Mistake::shape(message, self.whole()).into());
        };
        let is_atom = first.sign == Name && closing(self.tokens) == self.tokens.len();
        let arrow = self.tokens.iter().any(|token| token.sign == Arrow);
        if is_atom && !arrow && self.tokens.len() > 1 {
            let atom = self.written(first.start..self.tokens[self.tokens.len() - 1].end);
            let name = self.written(first.range());
            let message = format!("`{atom}` is a fact, not a rule");
            let help = format!("leave it out here and give it in the facts, under \"{name}\"");
            let mistake = Mistake::new(Kind::Input, "fact-in-rules", message, self.whole());
            return Err(mistake.with(|diagnostic| diagnostic.help(help)).into());
        }
        let mut atoms = vec![self.atom(true)?];
        while let Some(token) = self.tokens.get(self.next) {
            let wanted = if atoms.len() == 1 { Arrow } else { Comma };
            if token.sign != wanted {
                return Err(self.after(&atoms, token).into());
            }
            self.next += 1;
            atoms.push(self.atom(false)?);
        }
        if self.period.is_some() {
            return Ok(atoms);
        }
        let last = atoms[atoms.len() - 1].range.clone();
        let message = "this rule does not end with `.`";
        let mistake = Mistake::new(Kind::Input, "missing-period", message, last);
        let mistake = mistake.label("expected `.` after this");
        Err(mistake.with(|d| d.help("end every rule with `.`")).into())
    }

    /// The mistake at `token`, which follows the last of `atoms`.
    fn after(&self, atoms: &[Atom], token: &Token) -> Mistake {
        let last = &atoms[atoms.len() - 1];
        let condition = self.part(self.next);
        if atoms.len() > 1 && condition.iter().any(|token| token.sign == Comparison) {
            let end = condition[condition.len() - 1].end;
            return comparison(last.range.start..end);
        }
        let expected = match (atoms.len(), token.sign) {
            (1, _) => "`:-`",
            (_, Arrow) => return Mistake::shape("this rule has a second `:-`", token.range()),
            _ => "`,` or `.`",
        };
        let last = self.written(last.range.clone());
        Mistake::shape(format!("expected {expected} after `{last}`"), token.range())
    }

    fn atom(&mut self, left: bool) -> Read<Atom<'a>> {
        let Some(&token) = self.tokens.get(self.next) else {
            return Err(Box::new(match self.period {
                Some(period) => {
                    let message = "a condition is missing before this `.`";
                    Mistake::shape(message, period.range())
                }
                None => Mistake::shape("this rule ends before its last condition", self.whole()),
            }));
        };
        let text = &self.text[token.range()];
        let nested =
            (self.sign(1), self.sign(2), self.sign(3)) == (Some(Open), Some(Name), Some(Open));
        let negated = match token.sign {
            Name if text.eq_ignore_ascii_case("not") => self.sign(1) == Some(Name) || nested,
            sign => sign == Not && matches!(self.sign(1), Some(Name | Open)),
        };
        if negated {
            let message = format!("`{text}` is not supported");
            let mistake = Mistake::unsupported("unsupported-negation", message, token.range());
            return Err(mistake.label("rules can only add facts").into());
        }
        if token.sign == Name && self.sign(1) == Some(Open) {
            self.next += 2;
            let arguments = self.arguments()?;
            return Ok(Atom {
                range: token.start..self.tokens[self.next - 1].end,
                name: text,
                arguments,
            });
        }
        let part = self.part(self.next);
        if !left && part.iter().any(|token| token.sign == Comparison) {
            return Err(comparison(token.start..part[part.len() - 1].end).into());
        }
        let relation = "expected a relation such as `edge(x, y)`";
        Err(Box::new(match token.sign {
            Arrow if left => Mistake::shape("this rule has nothing before `:-`", token.range()),
            Comma | Arrow if !left => {
                let message = format!("a condition is missing before this `{text}`");
                Mistake::shape(message, token.range())
            }
            Word if self.sign(1) == Some(Open) => {
                Mistake::shape(relation, token.range()).label(NAMES)
            }
            Name | Word => {
                Mistake::shape(relation, token.range()).label("no arguments in brackets")
            }
            Other => unexpected(text, "in a rule", token),
            _ => Mistake::shape(relation, token.range()),
        }))
    }

    /// The arguments after an open bracket, and the bracket that closes it.
    fn arguments(&mut self) -> Read<Vec<(&'a str, Range<usize>)>> {
        let mut arguments = Vec::new();
        if self.sign(0) == Some(Close) {
            self.next += 1;
            return Ok(arguments);
        }
        // The brackets of a rule match, so this ends at one that closes.
        while let Some(&token) = self.tokens.get(self.next) {
            let text = &self.text[token.range()];
            if let Some(mistake) = self.argument(token, text) {
                return Err(mistake.into());
            }
            arguments.push((text, token.range()));
            let Some(&after) = self.tokens.get(self.next + 1) else {
                break;
            };
            self.next += 2;
            let sign = &self.text[after.range()];
            match after.sign {
                Comma => {}
                Close => break,
                Other | Period | Arrow => {
                    return Err(unexpected(sign, "inside brackets", after).into())
                }
                _ => {
                    let message = format!("expected `,` or `)` after `{}`", shorten(text));
                    return Err(Mistake::shape(message, after.range()).into());
                }
            }
        }
        Ok(arguments)
    }

    /// What is wrong with the argument that starts at `token`.
    fn argument(&mut self, token: Token, text: &str) -> Option<Mistake> {
        let part = self.part(self.next);
        let end = part.last().map_or(token.end, |last| last.end);
        let range = || token.start..end;
        let operator = part.get(1).map(|token| token.sign);
        let fitting = "expected a variable or an integer";
        Some(match (token.sign, operator) {
            (Name | Integer, Some(Comparison)) => comparison(range()),
            (Name | Integer, Some(Arithmetic)) => {
                let message = "arithmetic is not supported in a rule";
                Mistake::unsupported("unsupported-expression", message, range())
            }
            (Name, Some(Open)) => {
                let message = "an argument cannot have arguments of its own";
                Mistake::shape(message, range()).label(fitting)
            }
            (Integer, _) if text.parse::<u32>().is_err() => integer(text, token.range()),
            (Name | Integer, _) => return None,
            (Arithmetic, Some(Integer)) if text == "-" && part.len() == 2 => {
                integer(&self.written(range()).replace(' ', ""), range())
            }
            (Quoted, _) => self.constant(token),
            (Fraction, _) => fraction(token.range()),
            (Arithmetic, Some(Fraction)) if text == "-" && part.len() == 2 => fraction(range()),
            (Comma | Close, _) => {
                let message = format!("an argument is missing before this `{text}`");
                Mistake::shape(message, token.range())
            }
            (Word, _) => Mistake::shape(fitting, token.range()).label(NAMES),
            (Open, _) => Mistake::shape(fitting, token.range()),
            _ => unexpected(text, "inside brackets", token),
        })
    }

    /// A quoted label, with a rule that means the same when there is one.
    fn constant(&mut self, token: Token) -> Mistake {
        let message = "text constants are not supported in a rule";
        let mistake = Mistake::unsupported("unsupported-constant", message, token.range());
        let label = &self.text[token.range()];
        match self.without(label) {
            Some(rule) => mistake.with(|diagnostic| {
                diagnostic.help(format!(
                    "make {label} the only fact of a new relation such as `start`, at cost 0 \
                     where facts have costs, and write `{rule}`"
                ))
            }),
            None => mistake,
        }
    }

    /// The rule with a variable for the quoted `label`, if the label and the
    /// rule can be shown as they are.
    fn without(&mut self, label: &str) -> Option<String> {
        let words: Vec<&str> = label.split_whitespace().collect();
        let exact = words.join(" ") == label && escaped(&shorten(label)) == label;
        let (text, tokens) = (self.text, self.tokens);
        let written = |token: &Token| &text[token.range()];
        let whole = |at: usize| {
            matches!(tokens[at - 1].sign, Open | Comma)
                && (tokens.get(at + 1)).is_some_and(|next| matches!(next.sign, Comma | Close))
        };
        let mut uses = (0..tokens.len()).filter(|&at| written(&tokens[at]) == label);
        if !exact || !uses.all(whole) || self.taken.contains("start") {
            return None;
        }
        let mut names = ["x", "y", "z", "w"].into_iter();
        let variable = names.find(|name| tokens.iter().all(|token| written(token) != *name))?;
        let rule = text[self.whole()].replace(label, variable);
        let (left, right) = rule.split_once(":-")?;
        let rule = format!("{left}:- start({variable}), {right}");
        let rule = rule.split_whitespace().collect::<Vec<_>>().join(" ");
        let rules = parse_rules(&rule).ok()?;
        if rules.len() != 1 || !usable(&rules[0]) || shorten(&rule) != rule {
            return None;
        }
        self.taken.insert("start");
        Some(rule)
    }

    /// What the solver does not take in a rule that has the right form.
    fn unusable(&mut self, atoms: &[Atom]) -> Option<Mistake> {
        let (head, body) = atoms.split_first()?;
        let mut given = Vec::<&str>::new();
        let mut once = BTreeMap::<&str, usize>::new();
        for (name, _) in body.iter().flat_map(Atom::variables) {
            let uses = once.entry(name).or_default();
            *uses += 1;
            if *uses == 1 {
                given.push(name);
            }
        }
        let unbound = || {
            head.variables()
                .filter(|(name, _)| !once.contains_key(name))
        };
        if let Some((name, range)) = unbound().next() {
            let message = format!("`{}` appears only on the left of the rule", shorten(name));
            let mistake = Mistake::new(Kind::Input, "unbound-variable", message, range.clone());
            let mistake = mistake.label("no condition gives it a value");
            let left: BTreeSet<&str> = head.variables().map(|(name, _)| *name).collect();
            let lone = given.iter().filter(|name| once[*name] == 1);
            let mut lone = lone.filter(|name| !left.contains(*name));
            return Some(match (lone.next(), lone.next()) {
                (Some(near), None) if unbound().all(|(other, _)| other == name) => {
                    mistake.with(|d| d.did_you_mean(format_args!("`{}`", shorten(near))))
                }
                _ => mistake,
            });
        }
        if body.len() > 2 {
            let count = body.len();
            let message =
                format!("this rule has {count} conditions, but a rule can have at most 2");
            let range = body[2].range.clone();
            let mistake = Mistake::unsupported("rule-length", message, range);
            let mistake = mistake.label("the third condition");
            return Some(match self.split(head, body) {
                Some(help) => mistake.with(|diagnostic| diagnostic.help(help)),
                None => mistake,
            });
        }
        let mut names = self.tokens.iter().filter(|token| token.sign == Name);
        if let Some(name) = names.find(|name| name.range().len() > MAX_IDENTIFIER_BYTES) {
            let found = name.range().len();
            let message = format!(
                "this name has {found} characters, but a name can have at most {MAX_IDENTIFIER_BYTES}"
            );
            let most = MAX_IDENTIFIER_BYTES as u64;
            return Some(Mistake::limit("name-length", message, name.range(), most));
        }
        if let Some(atom) = atoms.iter().find(|atom| atom.arguments.len() > 3) {
            let found = counted(atom.arguments.len(), "argument");
            let message = format!(
                "`{}` has {found}, but a relation can have at most 3",
                atom.name
            );
            let range = atom.range.clone();
            return Some(Mistake::limit("arguments", message, range, 3).label(found));
        }
        if given.len() > 3 {
            let found = given.len();
            let message = format!("this rule has {found} variables, but a rule can have at most 3");
            let (last, others) = given.split_last()?;
            let names = shorten(&format!("{} and {last}", others.join(", ")));
            return Some(Mistake::limit("rule-variables", message, self.whole(), 3).label(names));
        }
        None
    }

    /// Two rules that derive the same as one with three conditions.
    fn split(&mut self, head: &Atom, body: &[Atom]) -> Option<String> {
        let [first, second, third] = body else {
            return None;
        };
        if body.iter().any(|atom| atom.arguments.len() > 3) {
            return None;
        }
        let name = ["q", "r", "s", "t"]
            .into_iter()
            .find(|name| !self.taken.contains(name))?;
        let mut shared = Vec::new();
        for (variable, _) in first.variables().chain(second.variables()) {
            let mut later = head.variables().chain(third.variables());
            if later.any(|(used, _)| used == variable) && !shared.contains(variable) {
                shared.push(*variable);
            }
        }
        let half = format!("{name}({})", shared.join(", "));
        let [head, first, second, third] = [head, first, second, third].map(Atom::written);
        let one = format!("{half} :- {first}, {second}.");
        let two = format!("{head} :- {half}, {third}.");
        let rules = parse_rules(&format!("{one}{two}")).ok()?;
        let fits = rules.iter().all(usable) && one.len() + two.len() <= 160;
        if fits {
            self.taken.insert(name);
        }
        fits.then(|| format!("split it: `{one}` then `{two}`"))
    }
}

fn comparison(range: Range<usize>) -> Mistake {
    let message = "comparisons are not supported in a rule";
    let help = "pass the tuples that satisfy it as facts of their own relation";
    Mistake::unsupported("unsupported-comparison", message, range)
        .with(|diagnostic| diagnostic.help(help))
}

fn fraction(range: Range<usize>) -> Mistake {
    let message = "fractions are not supported in a rule";
    Mistake::unsupported("unsupported-literal", message, range)
}

fn integer(text: &str, range: Range<usize>) -> Mistake {
    let message = format!(
        "{} is outside the integers of a rule, which go from 0 to 4294967295",
        shorten(text)
    );
    Mistake::new(Kind::Input, "number-range", message, range)
}

fn unexpected(text: &str, place: &str, token: Token) -> Mistake {
    let message = format!("`{text}` has no meaning {place}");
    Mistake::new(Kind::Input, "unexpected-character", message, token.range())
        .label("not allowed here")
}

#[cfg(test)]
mod tests;
