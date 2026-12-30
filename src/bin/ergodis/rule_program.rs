//! What is wrong with a `finite-min-plus-rules.v1` document that `rules-cert`
//! refused. The admission of a program answers with a class of mistake alone;
//! this walks a refused document again and names the place.

use ergodis_contract::rule_contract::{Atom, Carrier, Error, Program, Rule, Term, SCHEMA};
use ergodis_contract::unlisted::{parse_program, MAX_BYTES, MAX_DOMAIN};
use ergodis_rules::certify::CertifyError;
use std::collections::{BTreeMap, BTreeSet};

/// `error` with the first mistake of `document` in its place, when one is found.
pub(crate) fn explained(document: &[u8], error: CertifyError) -> anyhow::Error {
    let of_the_document = matches!(
        error.error,
        Error::Source | Error::Schema | Error::Budget | Error::Encoding
    );
    match of_the_document.then(|| mistake(document)).flatten() {
        Some(mistake) => anyhow::Error::msg(mistake),
        None => error.into(),
    }
}

/// Each relation's number of arguments, and whether only facts give it.
type Relations<'a> = BTreeMap<&'a str, (usize, bool)>;

fn mistake(document: &[u8]) -> Option<String> {
    if document.len() > MAX_BYTES {
        return Some(format!(
            "the rule program has {} bytes, but it can have at most {MAX_BYTES}",
            document.len()
        ));
    }
    let program = match parse_program(document) {
        Ok(program) => program,
        Err(error) => {
            return Some(format!(
                "the rule program is not valid: {}",
                in_plain_words(&error)
            ))
        }
    };
    declaration(&program)
        .and_then(|()| relations(&program).and_then(|relations| contents(&program, &relations)))
        .and_then(|()| symmetries(&program))
        .err()
}

/// The parser's words, with what it expected named as JSON and not as Rust.
fn in_plain_words(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let Some((before, rest)) = text.rsplit_once(", expected ") else {
        return text;
    };
    let (expected, place) = rest.rsplit_once(" at line ").unwrap_or((rest, ""));
    let expected = match expected {
        // Only an arity is so small, and its own limit is lower.
        "u8" => "an integer from 0 to 3",
        "u32" => "an integer from 0 to 4294967295",
        "a sequence" => "a list",
        other if other.starts_with("struct ") => "an object",
        other => other,
    };
    // An empty list reaches the parser of an object's fields as a length.
    let before = before.replace("invalid length 0", "invalid type: list");
    let before = before.replace("invalid type: sequence", "invalid type: list");
    match place {
        "" => format!("{before}, expected {expected}"),
        place => format!("{before}, expected {expected} at line {place}"),
    }
}

fn declaration(program: &Program) -> Result<(), String> {
    if program.schema != SCHEMA {
        return Err(format!(
            "schema is {:?}, but it must be {SCHEMA:?}",
            program.schema
        ));
    }
    if Carrier::from_declaration(&program.semiring).is_none() {
        let known = [Carrier::BoundedMinPlus, Carrier::Boolean].map(Carrier::declaration);
        let [costs, boolean] = known;
        let given = &program.semiring;
        return Err(format!(
            "semiring is {given:?}, but it must be {costs:?} or {boolean:?}"
        ));
    }
    if program.stability != 0 {
        return Err(format!(
            "stability is {}, but it must be 0",
            program.stability
        ));
    }
    if !(1..=MAX_DOMAIN).contains(&program.domain) {
        return Err(format!(
            "domain is {}, but it must be from 1 to {MAX_DOMAIN}",
            program.domain
        ));
    }
    Ok(())
}

fn relations(program: &Program) -> Result<Relations<'_>, String> {
    let mut relations = Relations::new();
    if program.relations.is_empty() {
        return Err("relations is an empty list, but a program needs at least one".to_owned());
    }
    for (index, relation) in program.relations.iter().enumerate() {
        let name = &relation.name;
        named(name, &format!("relations[{index}].name"))?;
        if relation.arity > 3 {
            let arity = relation.arity;
            return Err(format!(
                "relations[{index}].arity is {arity}, but it can be at most 3"
            ));
        }
        if relations
            .insert(name, (relation.arity.into(), relation.input))
            .is_some()
        {
            return Err(format!(
                "relations[{index}] declares {name:?} a second time"
            ));
        }
    }
    Ok(relations)
}

/// Refuse a name that is not one of a relation or a variable.
fn named(name: &str, place: &str) -> Result<(), String> {
    let letters = name.starts_with(|first: char| first.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    match letters {
        true => Ok(()),
        false => Err(format!(
            "{place} is {name:?}, but a name has only unaccented letters, digits and '_', \
             and starts with a letter"
        )),
    }
}

fn contents(program: &Program, relations: &Relations<'_>) -> Result<(), String> {
    for (index, fact) in program.facts.iter().enumerate() {
        let place = format!("facts[{index}]");
        arguments(&place, &fact.relation, fact.tuple.len(), relations)?;
        for &label in &fact.tuple {
            in_domain(&format!("{place}.tuple"), label, program.domain)?;
        }
        let boolean = program.semiring == Carrier::Boolean.declaration();
        if boolean && fact.cost > 1 {
            let cost = fact.cost;
            return Err(format!(
                "{place}.cost is {cost}, but with \"boolean\" it must be 0 or 1"
            ));
        }
    }
    for (index, rule) in program.rules.iter().enumerate() {
        check_rule(&format!("rules[{index}]"), rule, relations, program.domain)?;
    }
    Ok(())
}

/// A small program whose symmetries are wrong gets another error, so a refused
/// one with symmetries is too large to have them, or has too many.
fn symmetries(program: &Program) -> Result<(), String> {
    match program.symmetries.len() {
        0 => Ok(()),
        count @ 9.. => Err(format!(
            "symmetries has {count} permutations, but it can have at most 8"
        )),
        _ => Err(
            "symmetries is not empty, but only a small program can declare them: \
             at most 32 labels, 4095 possible tuples and 65536 choices of labels \
             for the variables of its rules; larger programs need an empty list"
                .to_owned(),
        ),
    }
}

fn check_rule(
    place: &str,
    rule: &Rule,
    relations: &Relations<'_>,
    domain: u32,
) -> Result<(), String> {
    if !(1..=2).contains(&rule.body.len()) {
        let count = rule.body.len();
        return Err(format!(
            "{place}.body has {count} conditions, but a rule has 1 or 2"
        ));
    }
    atom(&format!("{place}.head"), &rule.head, relations, domain)?;
    let head = &rule.head.relation;
    if relations[head.as_str()].1 {
        return Err(format!(
            "{place}.head is {head:?}, which has \"input\": true, so only facts can give it"
        ));
    }
    let mut given = BTreeSet::new();
    for (index, condition) in rule.body.iter().enumerate() {
        atom(
            &format!("{place}.body[{index}]"),
            condition,
            relations,
            domain,
        )?;
        given.extend(variables(condition));
    }
    if given.len() > 3 {
        let count = given.len();
        return Err(format!(
            "{place} has {count} variables, but a rule can have at most 3"
        ));
    }
    match variables(&rule.head).find(|variable| !given.contains(variable)) {
        Some(name) => Err(format!(
            "{place}.head has {name:?}, but no condition gives it a value"
        )),
        None => Ok(()),
    }
}

fn variables(atom: &Atom) -> impl Iterator<Item = &str> {
    atom.terms.iter().filter_map(|term| match term {
        Term::Variable(name) => Some(name.as_str()),
        Term::Constant(_) => None,
    })
}

fn atom(place: &str, atom: &Atom, relations: &Relations<'_>, domain: u32) -> Result<(), String> {
    arguments(place, &atom.relation, atom.terms.len(), relations)?;
    let place = format!("{place}.terms");
    atom.terms.iter().try_for_each(|term| match term {
        Term::Variable(name) => named(name, &place),
        Term::Constant(label) => in_domain(&place, *label, domain),
    })
}

fn arguments(
    place: &str,
    relation: &str,
    found: usize,
    relations: &Relations<'_>,
) -> Result<(), String> {
    match relations.get(relation) {
        None => Err(format!(
            "{place} uses {relation:?}, which relations does not declare"
        )),
        Some(&(arity, _)) if arity != found => {
            let arguments = if found == 1 { "argument" } else { "arguments" };
            Err(format!(
                "{place} has {found} {arguments}, but {relation:?} has arity {arity}"
            ))
        }
        Some(_) => Ok(()),
    }
}

fn in_domain(place: &str, label: u32, domain: u32) -> Result<(), String> {
    match label < domain {
        true => Ok(()),
        false => Err(format!(
            "{place} has the label {label}, but a label must be below domain, which is {domain}"
        )),
    }
}
