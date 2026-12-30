//! Admission of a grounded source whose products are not listed.
//!
//! `rule_contract::ground` lists every product, sixteen bytes for each choice
//! of labels for a rule's variables, so its bounds are small. The equations
//! are the same here, with the same slots and the same product numbers, but a
//! rule stays in the form of its atoms. An evaluator and a checker each find
//! the products from the atoms by their own arithmetic.
//!
//! Product numbers count the rules in order and, within a rule, the choices of
//! labels for its variables. The variables are ordered by name and the last
//! one changes fastest.

use crate::datalog::Slot;
use crate::rule_contract::{
    self, base_values, encode_source, identity_of, place_relations, rule_variables, Atom, Bounds,
    Carrier, Certificate, Error, Fact, Layout, Program, Relation, Rule, Term, MAX_RELATIONS,
    MAX_RULES,
};
use crate::support::SupportCertificate;
use serde::de::{DeserializeOwned, Deserializer, Error as _, SeqAccess, Visitor};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;

/// The most labels. The slots of a relation and the products of a rule, at
/// most its cube, then fit 32 bits before the bounds below are applied.
pub const MAX_DOMAIN: u32 = 1024;
/// The most slots, including the unit. A certificate has a value for each.
pub const MAX_SCALARS: usize = 1 << 20;
/// The most products of all rules together. Nothing stores them, so this
/// bounds time: an evaluation and a check each visit a product a few times.
pub const MAX_PRODUCTS: usize = 1 << 28;
pub const MAX_FACTS: usize = 1 << 18;
/// The most bytes of the canonical serialization of a source. The most facts
/// fit, whatever their names, labels and costs are.
pub const MAX_BYTES: usize = 1 << 25;
/// The most bytes of a certificate document. A support certificate at the
/// most slots, written without spaces, is smaller.
pub const MAX_CERTIFICATE_BYTES: usize = 1 << 26;

const BOUNDS: Bounds = Bounds {
    domain: MAX_DOMAIN,
    scalars: MAX_SCALARS,
    facts: MAX_FACTS,
    products: MAX_PRODUCTS,
};

/// An atom whose relation starts at slot `start`. Its tuples follow in
/// lexicographic order. Only the first `arity` terms count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedAtom {
    pub start: u32,
    pub arity: u8,
    pub terms: [Slot; 3],
}

/// A rule whose products have the numbers from `first` on. A rule with one
/// condition has the unit as its right factor, an atom without terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedRule {
    pub first: u32,
    pub variables: u8,
    pub head: PlacedAtom,
    pub left: PlacedAtom,
    pub right: PlacedAtom,
}

/// An admitted source: the value of each slot that the facts give, and the
/// rules over slots. Slots are those of `rule_contract::Grounded`.
#[derive(Clone, Debug)]
pub struct Unlisted {
    carrier: Carrier,
    domain: u32,
    inputs: Vec<u32>,
    rules: Vec<PlacedRule>,
    products: u32,
    source_id: [u8; 32],
}

impl Unlisted {
    pub const fn carrier(&self) -> Carrier {
        self.carrier
    }
    pub const fn domain(&self) -> u32 {
        self.domain
    }
    /// The input values in the carrier's wire encoding, the unit last.
    pub fn inputs(&self) -> &[u32] {
        &self.inputs
    }
    pub fn rules(&self) -> &[PlacedRule] {
        &self.rules
    }
    /// The number of products of all rules.
    pub const fn products(&self) -> u32 {
        self.products
    }
    /// The identity that `rule_contract::ground` gives the same source.
    pub const fn source_id(&self) -> [u8; 32] {
        self.source_id
    }
}

fn place_atom(
    atom: &Atom,
    layout: &Layout<'_>,
    domain: u32,
    variables: &BTreeSet<&str>,
) -> Result<PlacedAtom, Error> {
    let &(start, arity, _) = layout.get(atom.relation.as_str()).ok_or(Error::Source)?;
    if atom.terms.len() != usize::from(arity) {
        return Err(Error::Source);
    }
    let mut terms = [Slot::Constant(0); 3];
    for (placed, term) in terms.iter_mut().zip(&atom.terms) {
        *placed = match term {
            Term::Constant(label) if *label < domain => Slot::Constant(*label),
            Term::Constant(_) => return Err(Error::Source),
            Term::Variable(name) => {
                let index = variables.iter().position(|variable| variable == name);
                Slot::Variable(index.ok_or(Error::Source)? as u8)
            }
        };
    }
    Ok(PlacedAtom {
        start: start as u32,
        arity,
        terms,
    })
}

/// Admit a source up to the bounds of this module. Declared symmetries are
/// refused with `Error::Budget`, because checking one takes the list of
/// products. The bounds on slots and products are checked before the slots are
/// allocated, and with the others they keep the serialization below `MAX_BYTES`.
pub fn admit(program: &Program) -> Result<Unlisted, Error> {
    let (carrier, layout, slots) = place_relations(program, &BOUNDS)?;
    if !program.symmetries.is_empty() {
        return Err(Error::Budget);
    }
    let unit = PlacedAtom {
        start: slots as u32,
        arity: 0,
        terms: [Slot::Constant(0); 3],
    };
    let mut rules = Vec::with_capacity(program.rules.len());
    let mut products = 0;
    for rule in &program.rules {
        let (variables, count) = rule_variables(rule, &layout, program.domain, products, &BOUNDS)?;
        let place = |atom| place_atom(atom, &layout, program.domain, &variables);
        rules.push(PlacedRule {
            first: products as u32,
            variables: variables.len() as u8,
            head: place(&rule.head)?,
            left: place(&rule.body[0])?,
            right: rule.body.get(1).map_or(Ok(unit), place)?,
        });
        products += count;
    }
    let inputs = base_values(program, carrier, &layout, slots)?;
    let encoded = encode_source(program)?;
    if encoded.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    Ok(Unlisted {
        carrier,
        domain: program.domain,
        inputs,
        rules,
        products: products as u32,
        source_id: identity_of(&encoded),
    })
}

fn decode<T: DeserializeOwned>(bytes: &[u8], most: usize) -> Result<T, Error> {
    if bytes.len() > most {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}

/// `rule_contract::decode_program` up to this module's `MAX_BYTES`.
pub fn decode_program(bytes: &[u8]) -> Result<Program, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    parse_program(bytes).map_err(|_| Error::Source)
}

/// Parse a program document. One that is too large for
/// `rule_contract::decode_program` is refused at the first item past a bound,
/// so that lists which `admit` would refuse are never held.
pub fn parse_program(bytes: &[u8]) -> serde_json::Result<Program> {
    if bytes.len() <= rule_contract::MAX_BYTES {
        return serde_json::from_slice(bytes);
    }
    let large: LargeProgram = serde_json::from_slice(bytes)?;
    Ok(Program {
        schema: large.schema,
        semiring: large.semiring,
        stability: large.stability,
        domain: large.domain,
        relations: large.relations,
        facts: large.facts,
        rules: large.rules,
        symmetries: large.symmetries,
    })
}

/// The fields of `Program`, with a bound on each list.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LargeProgram {
    schema: String,
    semiring: String,
    stability: u32,
    domain: u32,
    #[serde(deserialize_with = "relations")]
    relations: Vec<Relation>,
    #[serde(deserialize_with = "facts")]
    facts: Vec<Fact>,
    #[serde(deserialize_with = "rules")]
    rules: Vec<Rule>,
    #[serde(deserialize_with = "symmetries")]
    symmetries: Vec<Vec<u32>>,
}

fn relations<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Relation>, D::Error> {
    let refusal = format!("relations has more than {MAX_RELATIONS} items");
    deserializer.deserialize_seq(AtMost(MAX_RELATIONS, refusal, PhantomData))
}

fn facts<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Fact>, D::Error> {
    let refusal = format!("facts has more than {MAX_FACTS} items");
    deserializer.deserialize_seq(AtMost(MAX_FACTS, refusal, PhantomData))
}

fn rules<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Rule>, D::Error> {
    let refusal = format!("rules has more than {MAX_RULES} items");
    deserializer.deserialize_seq(AtMost(MAX_RULES, refusal, PhantomData))
}

fn symmetries<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Vec<u32>>, D::Error> {
    let most = rule_contract::MAX_BYTES;
    let refusal = format!("symmetries must be empty in a document of more than {most} bytes");
    deserializer.deserialize_seq(AtMost(0, refusal, PhantomData))
}

/// Reads a list of at most this many items, or refuses it with the message.
struct AtMost<T>(usize, String, PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for AtMost<T> {
    type Value = Vec<T>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a sequence")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Vec<T>, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = list.next_element()? {
            if items.len() == self.0 {
                return Err(A::Error::custom(self.1));
            }
            items.push(item);
        }
        Ok(items)
    }
}

/// `rule_contract::decode_certificate` up to `MAX_CERTIFICATE_BYTES`.
pub fn decode_certificate(bytes: &[u8]) -> Result<Certificate, Error> {
    decode(bytes, MAX_CERTIFICATE_BYTES)
}

/// `rule_contract::decode_support_certificate` up to `MAX_CERTIFICATE_BYTES`.
pub fn decode_support_certificate(bytes: &[u8]) -> Result<SupportCertificate, Error> {
    decode(bytes, MAX_CERTIFICATE_BYTES)
}
