//! What a rule text must satisfy before facts matter. `parse_rules` decides
//! what a rule is.

use super::{explain, limit, over, Diagnostic, Kind, Report};
use ergodis_contract::rule_contract::{parse_rules, Atom, Rule, Term, MAX_BYTES};
use std::collections::BTreeSet;

const MAX_RULES: usize = 128;

pub(super) fn variables(atom: &Atom) -> impl Iterator<Item = &str> {
    atom.terms.iter().filter_map(|term| match term {
        Term::Variable(name) => Some(name.as_str()),
        Term::Constant(_) => None,
    })
}

/// Whether the solver takes this rule, whatever the other rules are.
pub(super) fn usable(rule: &Rule) -> bool {
    let given: BTreeSet<&str> = rule.body.iter().flat_map(variables).collect();
    let mut atoms = std::iter::once(&rule.head).chain(&rule.body);
    rule.body.len() <= 2
        && given.len() <= 3
        && variables(&rule.head).all(|variable| given.contains(variable))
        && atoms.all(|atom| atom.terms.len() <= 3)
}

/// Each relation's number of arguments, in the order of first use.
pub(super) type Arities = Vec<(String, u8)>;

/// The rules of `text`, and the relations they use. `integers` says whether
/// an integer can be a label, and `given` are the relations of the facts.
pub(super) fn rules(
    text: &str,
    integers: bool,
    given: &[&str],
) -> Result<(Vec<Rule>, Arities), Report> {
    if text.len() > MAX_BYTES {
        let found = text.len();
        let message =
            format!("the rules take {found} bytes, but they can take at most {MAX_BYTES}");
        return Err(limit(over("program-size", message), MAX_BYTES as u64));
    }
    let Ok(rules) = parse_rules(text) else {
        return Err(refused(text, integers, given));
    };
    if rules.is_empty() {
        let message = match text {
            "" => "{0} is empty",
            _ => "{0} has only white space",
        };
        return Err(Diagnostic::new(Kind::Input, "no-rules", message)
            .at(vec!["rules".into()])
            .expected("at least one rule, such as \"path(x, y) :- edge(x, y).\"")
            .into());
    }
    let mut arities = Arities::new();
    for rule in &rules {
        let atoms = || std::iter::once(&rule.head).chain(&rule.body);
        let mut terms = atoms().flat_map(|atom| &atom.terms);
        let mixed = !integers && terms.any(|term| matches!(term, Term::Constant(_)));
        if mixed || !usable(rule) {
            return Err(refused(text, integers, given));
        }
        for atom in atoms() {
            match arities.iter().find(|(name, _)| *name == atom.relation) {
                Some(&(_, arity)) if usize::from(arity) == atom.terms.len() => {}
                Some(_) => return Err(refused(text, integers, given)),
                None => arities.push((atom.relation.clone(), atom.terms.len() as u8)),
            }
        }
    }
    Ok((rules, arities))
}

fn refused(text: &str, integers: bool, given: &[&str]) -> Report {
    let report = explain::report(text, integers, given);
    let found = text.matches('.').count();
    if !report.is_empty() {
        return report;
    }
    // Nothing is wrong with any rule, so each has one period.
    if found > MAX_RULES {
        let message =
            format!("there are {found} rules, but a program can have at most {MAX_RULES}");
        return limit(over("rules", message), MAX_RULES as u64);
    }
    Report::fault("rules refused without a reason")
}
