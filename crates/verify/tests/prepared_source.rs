//! The prepared source as bytes: its canonical encoding, its decoder, and the
//! checker entry points that admit the bytes for themselves.
//!
//! The certificates here come from a naive reference producer written in this
//! file, not from the demand-driven evaluator. It lists each round's
//! derivations in reverse, which is a valid order no round-major producer
//! that works through the rules in order emits, and a test requires its
//! certificates to differ from the evaluator's on every fixture, whose digests
//! `crates/rules/tests/demand_prepared.rs` pins. Further certificates are
//! built by hand: valid ones in a depth-first order and with ranks that are
//! not the least, and single-field mutations of every kind that must be
//! refused. The non-canonical encodings are built by hand too. The byte
//! layout is restated by a writer in this file from the documented grammar,
//! and the first test pins
//! that restatement to the encoder's output, so every hand-built encoding
//! below is an encoding of the documented format rather than of whatever the
//! encoder happens to write.

use ergodis_contract::datalog::{
    self, admit_prepared, decode_prepared, encode_prepared, prepared_identity, AdmissionRefusal,
    Admitted, PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
    MAX_PREPARED_BYTES, MAX_RELATIONS, MAX_RULES,
};
use ergodis_contract::derivation::{
    decode_derivation_certificate, premise_stride, DerivationCertificate,
    Rejection as DerivationRejection, DERIVATION_SCHEMA, MAX_CERTIFICATE_BYTES,
};
use ergodis_contract::ranked::{
    decode_ranked_certificate, RankedCertificate, RankedRelation, Rejection as RankedRejection,
    RANKED_SCHEMA,
};
use ergodis_contract::rule_contract::{self as contract, Error, Program, Term};
use ergodis_verify::{datalog_record::Source, derivation, ranked};
use std::collections::BTreeSet;

/// A grounded-language fixture's rules and facts under the Datalog schema. The
/// prepared form never reads the wire schema; the wire door requires this one.
fn datalog(bytes: &[u8]) -> Program {
    let mut program = contract::decode_program(bytes).unwrap();
    program.schema = datalog::DATALOG_SCHEMA.to_owned();
    program
}

fn closure() -> Program {
    datalog(include_bytes!("../../rules/tests/closure.json"))
}

fn same_generation() -> Program {
    datalog(include_bytes!("../../rules/tests/same_generation.json"))
}

fn mutual_recursion() -> Program {
    contract::decode_program(include_bytes!("../../rules/tests/mutual_recursion.json")).unwrap()
}

fn fixtures() -> [Program; 3] {
    [closure(), same_generation(), mutual_recursion()]
}

/// `identity_of` over the JSON of the demand-driven evaluator's derivation
/// and ranked certificates of each fixture's prepared plan, in `fixtures()`
/// order. `crates/rules/tests/demand_prepared.rs` pins the same values
/// against the evaluator itself.
const EVALUATOR_CERTIFICATES: [(&str, &str); 3] = [
    (
        "5360dca7bb92cab93b1ce08e2917eca1660c8f7965d8e76e131865aedcd541b6",
        "e34e608216ed6b55660dd7a64a23cc0f0b1d1876475f36f873cc08cec24c1767",
    ),
    (
        "45356bc3b92b2834ddcad94414e8451a43fe9345cd26a4d21c3c7d047827903e",
        "97d921fcbd4041036621ccb2df2db031a2b4d5b4c18f57a33ed2dc741a105660",
    ),
    (
        "935469a0048ac0d21394ddef552724ee6f18b027ac5c75241d761582054680f3",
        "00258c122ab44ebb52a514bcfdcb928ca2d26d79115315b74685187cfcf99512",
    ),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// An atom's relation and its slots, each slot a tag byte and a word.
type AtomParts = (u32, Vec<(u8, u32)>);

/// A prepared source in owned parts, from which both a `PreparedSource` and a
/// hand-written encoding are built. Nothing here is validated: a test states
/// an invalid source as readily as a valid one.
#[derive(Clone)]
struct Parts {
    domain: u32,
    /// Name bytes, arity, input flag byte.
    relations: Vec<(Vec<u8>, u8, u8)>,
    /// Variable count, then the head and the body atoms.
    rules: Vec<(u8, Vec<AtomParts>)>,
    /// Per relation, the tuple values concatenated, in the order written.
    facts: Vec<Vec<u32>>,
}

impl Parts {
    /// The prepared form of a wire program: relations by index, variables
    /// numbered by first occurrence in body order, present tuples in source
    /// order.
    fn of(program: &Program) -> Self {
        let index_of = |name: &str| {
            program
                .relations
                .iter()
                .position(|r| r.name == name)
                .unwrap() as u32
        };
        let mut rules = Vec::new();
        for rule in &program.rules {
            let mut variables: Vec<String> = Vec::new();
            let mut resolve = |atom: &contract::Atom| {
                let slots = atom
                    .terms
                    .iter()
                    .map(|term| match term {
                        Term::Constant(value) => (0u8, *value),
                        Term::Variable(name) => {
                            let at =
                                variables.iter().position(|v| v == name).unwrap_or_else(|| {
                                    variables.push(name.clone());
                                    variables.len() - 1
                                });
                            (1u8, at as u32)
                        }
                    })
                    .collect();
                (index_of(&atom.relation), slots)
            };
            let body: Vec<_> = rule.body.iter().map(&mut resolve).collect();
            let head = resolve(&rule.head);
            let mut atoms = vec![head];
            atoms.extend(body);
            rules.push((variables.len() as u8, atoms));
        }
        let mut facts = vec![Vec::new(); program.relations.len()];
        for fact in &program.facts {
            if fact.cost == 1 {
                facts[index_of(&fact.relation) as usize].extend_from_slice(&fact.tuple);
            }
        }
        Self {
            domain: program.domain,
            relations: program
                .relations
                .iter()
                .map(|r| (r.name.as_bytes().to_vec(), r.arity, u8::from(r.input)))
                .collect(),
            rules,
            facts,
        }
    }

    /// The encoding of these parts, written from the documented grammar with
    /// each relation's fact count taken as its values over its arity.
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let word = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&value.to_le_bytes());
        word(&mut out, self.domain);
        word(&mut out, self.relations.len() as u32);
        for (name, arity, input) in &self.relations {
            word(&mut out, name.len() as u32);
            out.extend_from_slice(name);
            out.push(*arity);
            out.push(*input);
        }
        word(&mut out, self.rules.len() as u32);
        for (variables, atoms) in &self.rules {
            out.push(*variables);
            out.push((atoms.len() - 1) as u8);
            for (relation, slots) in atoms {
                word(&mut out, *relation);
                out.push(slots.len() as u8);
                for &(tag, value) in slots {
                    out.push(tag);
                    word(&mut out, value);
                }
            }
        }
        for (values, (_, arity, _)) in self.facts.iter().zip(&self.relations) {
            let arity = usize::from(*arity).max(1);
            word(&mut out, (values.len() / arity) as u32);
            for &value in values {
                word(&mut out, value);
            }
        }
        out
    }

    /// Admit these parts through `admit_prepared`. A name that is not UTF-8
    /// cannot be a `PreparedSource` name and is handed over as the empty name,
    /// which is not an identifier either.
    fn admit(&self) -> Result<Admitted, Error> {
        let relations: Vec<PreparedRelation<'_>> = self
            .relations
            .iter()
            .map(|(name, arity, input)| PreparedRelation {
                name: std::str::from_utf8(name).unwrap_or(""),
                arity: *arity,
                input: *input != 0,
            })
            .collect();
        let slots: Vec<Vec<Vec<Slot>>> = self
            .rules
            .iter()
            .map(|(_, atoms)| {
                atoms
                    .iter()
                    .map(|(_, slots)| {
                        slots
                            .iter()
                            .map(|&(tag, value)| match tag {
                                0 => Slot::Constant(value),
                                _ => Slot::Variable(u8::try_from(value).unwrap_or(u8::MAX)),
                            })
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let atoms: Vec<Vec<PreparedAtom<'_>>> = self
            .rules
            .iter()
            .zip(&slots)
            .map(|((_, atoms), slots)| {
                atoms
                    .iter()
                    .zip(slots)
                    .map(|((relation, _), slots)| PreparedAtom {
                        relation: *relation,
                        slots,
                    })
                    .collect()
            })
            .collect();
        let rules: Vec<PreparedRule<'_>> = self
            .rules
            .iter()
            .zip(&atoms)
            .map(|((variables, _), atoms)| PreparedRule {
                head: atoms[0],
                body: &atoms[1..],
                variables: *variables,
            })
            .collect();
        let facts: Vec<&[u32]> = self.facts.iter().map(Vec::as_slice).collect();
        admit_prepared(&PreparedSource {
            domain: self.domain,
            relations: &relations,
            rules: &rules,
            facts: &facts,
        })
    }
}

/// A naive reference producer: rounds of full re-evaluation by nested loops
/// over each body atom's tuples, adding a round's new heads at its end. Each
/// round's derivations are listed in the reverse of the order they were found
/// in — last rule first, and within a rule last match first — and every rank
/// is the round number.
fn reference(admitted: &Admitted) -> (DerivationCertificate, RankedCertificate) {
    let relation_count = admitted.relations().len();
    // Per relation: (tuple, premise reference, rank).
    let mut store: Vec<Vec<(Vec<u32>, u32, u32)>> = vec![Vec::new(); relation_count];
    for fact in admitted.facts() {
        store[fact.relation as usize].push((admitted.tuple(fact).to_vec(), fact.index + 1, 0));
    }
    let mut rules = Vec::new();
    let mut premises = Vec::new();
    let mut tuples = Vec::new();
    let mut listed: Vec<RankedRelation> = (0..relation_count)
        .map(|_| RankedRelation {
            tuples: Vec::new(),
            ranks: Vec::new(),
        })
        .collect();
    let mut round = 0u32;
    loop {
        round += 1;
        let mut fresh: Vec<(u32, Vec<u32>, Vec<u32>, u32)> = Vec::new();
        for (index, rule) in admitted.rules().iter().enumerate() {
            let mut matches = Vec::new();
            let mut bindings = vec![u32::MAX; usize::from(rule.variables)];
            let mut chosen = Vec::new();
            search(
                &store,
                &rule.body,
                0,
                &mut bindings,
                &mut chosen,
                &mut matches,
            );
            for (bindings, references) in matches {
                let head: Vec<u32> = rule
                    .head
                    .slots
                    .iter()
                    .map(|slot| match *slot {
                        Slot::Constant(value) => value,
                        Slot::Variable(variable) => bindings[usize::from(variable)],
                    })
                    .collect();
                let relation = rule.head.relation;
                let known = store[relation as usize].iter().any(|(t, _, _)| *t == head)
                    || fresh
                        .iter()
                        .any(|(r, t, _, _)| *r == relation && *t == head);
                if !known {
                    fresh.push((relation, head, references, index as u32));
                }
            }
        }
        if fresh.is_empty() {
            break;
        }
        // Every premise of a round's derivation is from an earlier round, so
        // any order within the round is valid; the reverse of discovery order
        // is the one used.
        for (relation, head, references, rule) in fresh.into_iter().rev() {
            let position = rules.len() as u32;
            rules.push(rule);
            let stride = premise_stride(references.len());
            let mut block = references.clone();
            block.resize(stride, 0);
            premises.extend(block);
            tuples.extend_from_slice(&head);
            listed[relation as usize].tuples.extend_from_slice(&head);
            listed[relation as usize].ranks.push(round);
            store[relation as usize].push((head, admitted.fact_count() + 1 + position, round));
        }
    }
    (
        DerivationCertificate {
            schema: DERIVATION_SCHEMA.to_owned(),
            source_id: admitted.source_id(),
            fact_count: admitted.fact_count(),
            rules,
            premises,
            tuples,
        },
        RankedCertificate {
            schema: RANKED_SCHEMA.to_owned(),
            source_id: admitted.source_id(),
            relations: listed,
        },
    )
}

type Match = (Vec<u32>, Vec<u32>);

fn search(
    store: &[Vec<(Vec<u32>, u32, u32)>],
    body: &[datalog::AtomRef],
    level: usize,
    bindings: &mut Vec<u32>,
    chosen: &mut Vec<u32>,
    out: &mut Vec<Match>,
) {
    if level == body.len() {
        out.push((bindings.clone(), chosen.clone()));
        return;
    }
    let atom = &body[level];
    for (tuple, reference, _) in &store[atom.relation as usize] {
        let saved = bindings.clone();
        let fits = atom
            .slots
            .iter()
            .zip(tuple)
            .all(|(slot, &value)| match *slot {
                Slot::Constant(constant) => constant == value,
                Slot::Variable(variable) => {
                    let bound = &mut bindings[usize::from(variable)];
                    if *bound == u32::MAX {
                        *bound = value;
                        true
                    } else {
                        *bound == value
                    }
                }
            });
        if fits {
            chosen.push(*reference);
            search(store, body, level + 1, bindings, chosen, out);
            chosen.pop();
        }
        *bindings = saved;
    }
}

// This deliberately small interpreter reads the source parts directly. It
// enumerates body tuples without using admission's joins or either checker's
// unification and completeness routines.
fn tiny_closure(parts: &Parts) -> Vec<Vec<Vec<u32>>> {
    assert!((1..=4).contains(&parts.domain));
    assert!(parts.relations.len() <= 5 && parts.rules.len() <= 4);
    assert!(parts.rules.iter().all(|(_, atoms)| atoms.len() <= 5));
    let mut sets: Vec<BTreeSet<Vec<u32>>> = parts
        .facts
        .iter()
        .zip(&parts.relations)
        .map(|(values, (_, arity, _))| {
            values
                .chunks(usize::from(*arity))
                .map(<[u32]>::to_vec)
                .collect()
        })
        .collect();
    fn visit(
        atoms: &[AtomParts],
        at: usize,
        sets: &[BTreeSet<Vec<u32>>],
        bindings: &[Option<u32>],
        heads: &mut BTreeSet<Vec<u32>>,
    ) {
        if at == atoms.len() {
            let head = &atoms[0];
            heads.insert(
                head.1
                    .iter()
                    .map(|&(tag, value)| {
                        if tag == 0 {
                            value
                        } else {
                            bindings[value as usize].expect("safe rule")
                        }
                    })
                    .collect(),
            );
            return;
        }
        let (relation, slots) = &atoms[at];
        for tuple in &sets[*relation as usize] {
            let mut next = bindings.to_vec();
            let mut fits = true;
            for (&(tag, value), &item) in slots.iter().zip(tuple) {
                if tag == 0 {
                    fits &= value == item;
                } else {
                    let bound = &mut next[value as usize];
                    if let Some(prior) = *bound {
                        fits &= prior == item;
                    } else {
                        *bound = Some(item);
                    }
                }
            }
            if fits {
                visit(atoms, at + 1, sets, &next, heads);
            }
        }
    }
    loop {
        let mut additions: Vec<BTreeSet<Vec<u32>>> = vec![BTreeSet::new(); sets.len()];
        for (variables, atoms) in &parts.rules {
            visit(
                atoms,
                1,
                &sets,
                &vec![None; usize::from(*variables)],
                &mut additions[atoms[0].0 as usize],
            );
        }
        let mut changed = false;
        for (set, fresh) in sets.iter_mut().zip(additions) {
            let old = set.len();
            set.extend(fresh);
            changed |= set.len() != old;
        }
        if !changed {
            return sets
                .into_iter()
                .map(|set| set.into_iter().collect())
                .collect();
        }
    }
}

fn tiny_source() -> Parts {
    // e={0,1}, f={1}; p(x):-e(x), q(x):-p(x),f(x), and the
    // three-body r(x):-e(x),p(x),f(x). A redundant p(x):-p(x)
    // makes the dependency graph cyclic without adding a tuple.
    let variable = |index| (1, index);
    Parts {
        domain: 3,
        relations: vec![
            (b"e".to_vec(), 1, 1),
            (b"f".to_vec(), 1, 1),
            (b"p".to_vec(), 1, 0),
            (b"q".to_vec(), 1, 0),
            (b"r".to_vec(), 1, 0),
        ],
        rules: vec![
            (1, vec![(2, vec![variable(0)]), (0, vec![variable(0)])]),
            (
                1,
                vec![
                    (3, vec![variable(0)]),
                    (2, vec![variable(0)]),
                    (1, vec![variable(0)]),
                ],
            ),
            (1, vec![(2, vec![variable(0)]), (2, vec![variable(0)])]),
            (
                1,
                vec![
                    (4, vec![variable(0)]),
                    (0, vec![variable(0)]),
                    (2, vec![variable(0)]),
                    (1, vec![variable(0)]),
                ],
            ),
        ],
        facts: vec![vec![0, 1], vec![1], vec![], vec![], vec![]],
    }
}

fn tiny_binary_source() -> Parts {
    let variable = |index| (1, index);
    let constant = |value| (0, value);
    Parts {
        domain: 3,
        relations: vec![
            (b"e".to_vec(), 1, 1),
            (b"pair".to_vec(), 2, 1),
            (b"gate".to_vec(), 1, 1),
            (b"mark".to_vec(), 1, 0),
            (b"out".to_vec(), 2, 0),
        ],
        rules: vec![
            (1, vec![(3, vec![variable(0)]), (0, vec![variable(0)])]),
            (
                2,
                vec![
                    (4, vec![variable(0), variable(1)]),
                    (1, vec![variable(0), variable(1)]),
                    (2, vec![variable(1)]),
                    (3, vec![variable(0)]),
                    (1, vec![variable(1), variable(1)]),
                ],
            ),
            (
                1,
                vec![
                    (4, vec![variable(0), variable(0)]),
                    (1, vec![variable(0), variable(0)]),
                    (3, vec![variable(0)]),
                ],
            ),
            (
                0,
                vec![
                    (3, vec![constant(2)]),
                    (2, vec![constant(1)]),
                    (0, vec![constant(0)]),
                ],
            ),
        ],
        facts: vec![vec![0, 1], vec![0, 0, 0, 1, 1, 1], vec![1], vec![], vec![]],
    }
}

fn tiny_cyclic_binary_source() -> Parts {
    let variable = |index| (1, index);
    let constant = |value| (0, value);
    Parts {
        domain: 3,
        relations: vec![
            (b"seed".to_vec(), 1, 1),
            (b"edge".to_vec(), 2, 1),
            (b"p".to_vec(), 1, 0),
            (b"q".to_vec(), 1, 0),
            (b"out".to_vec(), 1, 0),
        ],
        rules: vec![
            (1, vec![(2, vec![variable(0)]), (0, vec![variable(0)])]),
            (
                2,
                vec![
                    (3, vec![variable(1)]),
                    (2, vec![variable(0)]),
                    (1, vec![variable(0), variable(1)]),
                    (2, vec![variable(0)]),
                    (1, vec![variable(0), variable(1)]),
                ],
            ),
            (
                2,
                vec![
                    (2, vec![variable(1)]),
                    (3, vec![variable(0)]),
                    (1, vec![variable(0), variable(1)]),
                ],
            ),
            (
                0,
                vec![
                    (4, vec![constant(2)]),
                    (3, vec![constant(1)]),
                    (2, vec![constant(2)]),
                ],
            ),
        ],
        facts: vec![vec![0], vec![0, 1, 1, 2], vec![], vec![], vec![]],
    }
}

fn tiny_program(parts: &Parts) -> Program {
    let relations: Vec<contract::Relation> = parts
        .relations
        .iter()
        .map(|(name, arity, input)| contract::Relation {
            name: String::from_utf8(name.clone()).unwrap(),
            arity: *arity,
            input: *input != 0,
        })
        .collect();
    let atom = |(relation, slots): &AtomParts| contract::Atom {
        relation: relations[*relation as usize].name.clone(),
        terms: slots
            .iter()
            .map(|&(tag, value)| {
                if tag == 0 {
                    Term::Constant(value)
                } else {
                    Term::Variable(format!("x{value}"))
                }
            })
            .collect(),
    };
    let rules = parts
        .rules
        .iter()
        .map(|(_, atoms)| contract::Rule {
            head: atom(&atoms[0]),
            body: atoms[1..].iter().map(&atom).collect(),
        })
        .collect();
    Program {
        schema: datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: parts.domain,
        relations,
        facts: parts
            .facts
            .iter()
            .enumerate()
            .flat_map(|(r, values)| {
                values
                    .chunks(usize::from(parts.relations[r].1))
                    .map(move |tuple| contract::Fact {
                        relation: String::from_utf8(parts.relations[r].0.clone()).unwrap(),
                        tuple: tuple.to_vec(),
                        cost: 1,
                    })
            })
            .collect(),
        rules,
        symmetries: Vec::new(),
    }
}

/// The encoder writes the documented grammar, the identity is its hash under
/// the prepared tag, and the two fixtures' prepared identities are pinned to
/// recorded values. Decoding the bytes gives back the admitted source, field
/// for field, and encoding that gives back the bytes.
#[test]
fn the_encoding_round_trips_and_keeps_the_recorded_identities() {
    let recorded = [
        (
            closure(),
            "7f987bdd2981d40cbdd1c91bd178a2f60c4749ed6893770a867150bfbebb6082",
        ),
        (
            same_generation(),
            "0e333c4144dabdd3d79b1ec7cf65e042ea89d639a425606a12dabaa32e93d2f2",
        ),
    ];
    for (program, identity) in recorded {
        let parts = Parts::of(&program);
        let admitted = parts.admit().unwrap();
        assert_eq!(hex(&admitted.source_id()), identity);
        let bytes = encode_prepared(&admitted).unwrap();
        // The fixtures list their facts sorted and distinct, so the
        // restatement of the grammar writes the canonical encoding directly.
        assert_eq!(bytes, parts.encode());
        assert_eq!(prepared_identity(&bytes), admitted.source_id());
        let decoded = decode_prepared(&bytes).unwrap();
        assert_eq!(decoded, admitted);
        assert_eq!(encode_prepared(&decoded).unwrap(), bytes);
    }
}

/// The encoding is of the admitted form: the same tuples handed over in
/// another order, or with repeats, admit to the same bytes, while the decoder
/// refuses those unsorted or repeated forms as encodings.
#[test]
fn the_encoding_is_of_the_fact_set_and_only_its_canonical_form_decodes() {
    let canonical = Parts::of(&closure());
    let bytes = encode_prepared(&canonical.admit().unwrap()).unwrap();
    let mut reversed = canonical.clone();
    let edges: Vec<Vec<u32>> = reversed.facts[0]
        .chunks(2)
        .rev()
        .map(<[u32]>::to_vec)
        .collect();
    reversed.facts[0] = edges.concat();
    let mut repeated = canonical.clone();
    let first = repeated.facts[0][..2].to_vec();
    repeated.facts[0].extend_from_slice(&first);
    for variant in [&reversed, &repeated] {
        assert_eq!(encode_prepared(&variant.admit().unwrap()).unwrap(), bytes);
        assert_eq!(
            decode_prepared(&variant.encode()).err(),
            Some(Error::Encoding)
        );
    }
}

#[test]
fn every_truncation_and_every_extension_is_refused() {
    for program in fixtures() {
        let bytes = encode_prepared(&Parts::of(&program).admit().unwrap()).unwrap();
        for end in 0..bytes.len() {
            assert!(
                decode_prepared(&bytes[..end]).is_err(),
                "prefix of {end} bytes"
            );
        }
        for extra in [0u8, 1, 0xff] {
            let mut longer = bytes.clone();
            longer.push(extra);
            assert_eq!(decode_prepared(&longer).err(), Some(Error::Encoding));
        }
    }
}

/// A single changed byte is either refused or is the canonical encoding of
/// another source, whose identity the decoder recomputes from the changed
/// bytes; it is never accepted as the original source.
#[test]
fn every_single_byte_change_is_refused_or_names_another_source() {
    for program in fixtures() {
        let admitted = Parts::of(&program).admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        for position in 0..bytes.len() {
            for mask in [0x01u8, 0x80, 0xff] {
                let mut changed = bytes.clone();
                changed[position] ^= mask;
                if let Ok(other) = decode_prepared(&changed) {
                    assert_ne!(other.source_id(), admitted.source_id());
                    assert_eq!(other.source_id(), prepared_identity(&changed));
                    assert_eq!(encode_prepared(&other).unwrap(), changed);
                }
            }
        }
    }
}

/// Byte-level refusals, and every admission refusal reached through the bytes
/// with the value `admit_prepared` returns for the same source.
#[test]
fn the_decoder_refuses_what_admission_refuses_with_admissions_values() {
    let base = Parts::of(&closure());
    let mut sources: Vec<(&str, Parts)> = Vec::new();
    let mut add = |label, edit: &dyn Fn(&mut Parts)| {
        let mut parts = base.clone();
        edit(&mut parts);
        sources.push((label, parts));
    };
    add("domain zero", &|p| p.domain = 0);
    add("domain above the arity-four bound", &|p| {
        p.domain = datalog::max_domain_for_arity(4) + 1;
        for relation in &mut p.relations {
            relation.1 = 4;
        }
    });
    add("a nullary relation", &|p| p.relations[1].1 = 0);
    add("an arity above the bound", &|p| p.relations[1].1 = 5);
    add("a name that is not an identifier", &|p| {
        p.relations[1].0 = b"9path".to_vec()
    });
    add("a name that is not UTF-8", &|p| {
        p.relations[1].0 = vec![0xff, 0xfe]
    });
    add("a duplicate name", &|p| p.relations[1].0 = b"edge".to_vec());
    add("a head over an input relation", &|p| p.rules[0].1[0].0 = 0);
    add("a relation index out of range", &|p| p.rules[1].1[2].0 = 9);
    add("a slot count that is not the arity", &|p| {
        p.rules[0].1[1].1.pop();
    });
    add("a constant outside the domain", &|p| {
        p.rules[0].1[1].1[0] = (0, p.domain)
    });
    add("an empty body", &|p| p.rules[0].1.truncate(1));
    add("a body above the bound", &|p| {
        let atom = p.rules[0].1[1].clone();
        p.rules[0].1.extend(std::iter::repeat_n(atom, 4));
    });
    add("a variable count above the bound", &|p| p.rules[0].0 = 9);
    add("a variable count the slots do not use", &|p| {
        p.rules[0].0 = 3
    });
    add("a head variable no body atom binds", &|p| {
        p.rules[0].1[0].1[1] = (1, 2);
        p.rules[0].0 = 3;
    });
    add("variables out of first-occurrence order", &|p| {
        p.rules[0].1[1].1 = vec![(1, 1), (1, 0)];
        p.rules[0].1[0].1 = vec![(1, 1), (1, 0)];
    });
    add("a variable word above 255", &|p| {
        p.rules[0].1[1].1[1] = (1, 256)
    });
    add("a fact value outside the domain", &|p| {
        p.facts[0][0] = p.domain
    });
    add("rules above the bound", &|p| {
        let rule = p.rules[0].clone();
        p.rules = vec![rule; MAX_RULES + 1];
    });
    add("relations above the bound", &|p| {
        p.relations = (0..=MAX_RELATIONS)
            .map(|i| (format!("r{i}").into_bytes(), 1, 1))
            .collect();
        p.rules.clear();
        p.facts = vec![Vec::new(); MAX_RELATIONS + 1];
    });
    add("no relations", &|p| {
        p.relations.clear();
        p.rules.clear();
        p.facts.clear();
    });
    for (label, parts) in &sources {
        let expected = parts.admit().err();
        assert!(expected.is_some(), "{label}: admission accepts it");
        assert_eq!(decode_prepared(&parts.encode()).err(), expected, "{label}");
    }

    // Conditions that exist only in the bytes.
    let bytes = base.encode();
    let mut flag = base.clone();
    flag.relations[0].2 = 2;
    assert_eq!(decode_prepared(&flag.encode()).err(), Some(Error::Encoding));
    let mut tag = base.clone();
    tag.rules[0].1[1].1[0].0 = 2;
    assert_eq!(decode_prepared(&tag.encode()).err(), Some(Error::Encoding));
    // A fact count the remaining bytes cannot hold is refused before any
    // buffer is sized from it.
    let mut count = bytes.clone();
    let edges = base.facts[0].len() / 2;
    let at = bytes.len() - 4 - base.facts[1].len() * 4 - edges * 8 - 4;
    assert_eq!(
        u32::from_le_bytes(count[at..at + 4].try_into().unwrap()),
        edges as u32
    );
    count[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode_prepared(&count).err(), Some(Error::Encoding));
}

/// The input bound decides alone: a valid encoding padded to one byte over
/// the bound would otherwise be refused for its trailing bytes with
/// `Error::Encoding`, and is refused with `Error::Budget`. The padding is
/// zeroed memory that nothing reads, so the pages are never touched.
#[test]
fn the_input_bound_refuses_before_anything_is_read() {
    let bytes = encode_prepared(&Parts::of(&closure()).admit().unwrap()).unwrap();
    let mut padded = vec![0u8; MAX_PREPARED_BYTES + 1];
    padded[..bytes.len()].copy_from_slice(&bytes);
    assert!(
        matches!(decode_prepared(&padded), Err(Error::DatalogBudget(datalog::BudgetRefusal {
        bound: datalog::BudgetBound::PreparedBytes,
        object: datalog::BudgetObject::PreparedEncoding,
        limit: Some(limit), observed, unit: datalog::BudgetUnit::Bytes, knob: None, ..
    })) if limit == MAX_PREPARED_BYTES as u64 && observed == (MAX_PREPARED_BYTES + 1) as u64)
    );
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(decode_prepared(&longer).err(), Some(Error::Encoding));
}

#[test]
fn unsorted_invalid_fact_reports_its_own_relation_and_row() {
    let mut parts = Parts::of(&closure());
    parts.rules.clear();
    parts.domain = 4;
    parts.relations[1].1 = 3;
    parts.facts[0] = vec![4, 0, 0, 1];
    parts.facts[1].clear();
    assert_eq!(
        decode_prepared(&parts.encode()).err(),
        Some(Error::DatalogSource(datalog::SourceRefusal {
            object: datalog::SourceObject::PreparedFact {
                relation_index: 0,
                row_index: 0,
            },
            requirement: datalog::SourceRequirement::FactValuesInDomain,
        }))
    );
}

/// A relation or rule count above its budget is refused with
/// `Error::Budget` on a short input, before any list is sized from it. A
/// count within the budget that the remaining input cannot hold is
/// `Error::Encoding`, again before any list is sized.
#[test]
fn the_shape_counts_are_refused_before_anything_is_sized() {
    let word = |value: u32| value.to_le_bytes();
    for count in [MAX_RELATIONS as u32 + 1, 0x8000_0002, u32::MAX] {
        let bytes = [word(1), word(count)].concat();
        assert!(
            matches!(decode_prepared(&bytes), Err(Error::DatalogBudget(datalog::BudgetRefusal {
            bound: datalog::BudgetBound::RelationCount, limit: Some(limit),
            observed, unit: datalog::BudgetUnit::Items, ..
        })) if limit == MAX_RELATIONS as u64 && observed == u64::from(count)),
            "{count}"
        );
    }
    let bytes = [word(1), word(MAX_RELATIONS as u32)].concat();
    assert_eq!(decode_prepared(&bytes).err(), Some(Error::Encoding));

    // The closure's encoding up to and including its rule count, with the
    // count replaced.
    let parts = Parts::of(&closure());
    let mut shape = parts.clone();
    shape.rules.clear();
    shape.facts = vec![Vec::new(); parts.relations.len()];
    let prefix = shape.encode();
    let at = prefix.len() - 4 * parts.relations.len() - 4;
    assert_eq!(&prefix[at..at + 4], &word(0));
    for count in [MAX_RULES as u32 + 1, 0x8000_0000, u32::MAX] {
        let mut bytes = prefix[..at].to_vec();
        bytes.extend_from_slice(&word(count));
        assert!(
            matches!(decode_prepared(&bytes), Err(Error::DatalogBudget(datalog::BudgetRefusal {
            bound: datalog::BudgetBound::RuleCount, limit: Some(limit),
            observed, unit: datalog::BudgetUnit::Items, ..
        })) if limit == MAX_RULES as u64 && observed == u64::from(count)),
            "{count}"
        );
    }
    let mut bytes = prefix[..at].to_vec();
    bytes.extend_from_slice(&word(MAX_RULES as u32));
    assert_eq!(decode_prepared(&bytes).err(), Some(Error::Encoding));
}

/// Both certificate decoders refuse input above `MAX_CERTIFICATE_BYTES` with
/// `Error::Budget`; one byte less of the same malformed JSON is refused as
/// malformed, with `Error::Source`. The input is zeroed memory after a JSON
/// object's opening brace, so the parse stops at the first zero and the
/// pages are never touched.
#[test]
fn the_certificate_decoders_refuse_input_above_their_bound() {
    let mut oversized = vec![0u8; MAX_CERTIFICATE_BYTES + 1];
    oversized[0] = b'{';
    let at_bound = &oversized[..MAX_CERTIFICATE_BYTES];
    assert_eq!(
        decode_derivation_certificate(&oversized).err(),
        Some(Error::Budget)
    );
    assert_eq!(
        decode_ranked_certificate(&oversized).err(),
        Some(Error::Budget)
    );
    assert_eq!(
        decode_derivation_certificate(at_bound).err(),
        Some(Error::Source)
    );
    assert_eq!(
        decode_ranked_certificate(at_bound).err(),
        Some(Error::Source)
    );
}

/// `encode_prepared` returns only bytes the decoder accepts and decodes to
/// the admitted source: an `Admitted` whose identity is not its encoding's is
/// refused, one whose facts are not laid out as a prepared admission lays them
/// out is refused before anything is written, and a self-consistent
/// hand-built one whose bytes the decoder refuses is refused with the
/// decoder's value. A wire admission is refused; this fixture's, which lists
/// an absent fact, by its layout.
#[test]
fn only_a_prepared_admission_is_encoded() {
    let program = closure();
    let wire = datalog::admit(&program).unwrap();
    assert!(matches!(
        encode_prepared(&wire),
        Err(Error::DatalogSource(datalog::SourceRefusal {
            object: datalog::SourceObject::PreparedEncoding,
            requirement: datalog::SourceRequirement::FactCountMatchesRecords,
        }))
    ));
    let mut relabelled = Parts::of(&program).admit().unwrap().into_parts();
    relabelled.source_id = wire.source_id();
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(relabelled)).err(),
        Some(Error::DatalogBinding(datalog::BindingRefusal {
            object: datalog::BindingObject::PreparedEncoding,
            reason: datalog::BindingReason::IdentityMismatch
        }))
    );
    let mut edited = Parts::of(&program).admit().unwrap().into_parts();
    edited.domain += 1;
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(edited)).err(),
        Some(Error::DatalogBinding(datalog::BindingRefusal {
            object: datalog::BindingObject::PreparedEncoding,
            reason: datalog::BindingReason::IdentityMismatch
        }))
    );
    let mut prepared = Parts::of(&program).admit().unwrap().into_parts();
    prepared.facts.swap(0, 1);
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(prepared)).err(),
        Some(Error::DatalogSource(datalog::SourceRefusal {
            object: datalog::SourceObject::PreparedFact {
                relation_index: 0,
                row_index: 0
            },
            requirement: datalog::SourceRequirement::FactIndexMatches,
        }))
    );
    let mut prepared = Parts::of(&program).admit().unwrap().into_parts();
    prepared.facts[0].relation = 1;
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(prepared)).err(),
        Some(Error::DatalogSource(datalog::SourceRefusal {
            object: datalog::SourceObject::PreparedFactRecord {
                index: 1,
                relation_index: 0,
            },
            requirement: datalog::SourceRequirement::FactRelationOrder,
        }))
    );
    let mut prepared = Parts::of(&program).admit().unwrap().into_parts();
    prepared.fact_count += 1;
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(prepared)).err(),
        Some(Error::DatalogSource(datalog::SourceRefusal {
            object: datalog::SourceObject::PreparedEncoding,
            requirement: datalog::SourceRequirement::FactCountMatchesRecords,
        }))
    );
    let mut prepared = Parts::of(&program).admit().unwrap().into_parts();
    prepared.tuples.push(0);
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(prepared)).err(),
        Some(Error::DatalogSource(datalog::SourceRefusal {
            object: datalog::SourceObject::PreparedEncoding,
            requirement: datalog::SourceRequirement::FactPoolLengthMatches,
        }))
    );

    // The first two edges swapped: the layout is intact and the identity is
    // made to be the hash of the swapped bytes, which are not canonical.
    let mut swapped = Parts::of(&program);
    let edges = swapped.facts[0].clone();
    swapped.facts[0][..2].copy_from_slice(&edges[2..4]);
    swapped.facts[0][2..4].copy_from_slice(&edges[..2]);
    let mut prepared = Parts::of(&program).admit().unwrap().into_parts();
    prepared.tuples[..4].copy_from_slice(&swapped.facts[0][..4]);
    prepared.source_id = prepared_identity(&swapped.encode());
    assert_eq!(
        decode_prepared(&swapped.encode()).err(),
        Some(Error::Encoding)
    );
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(prepared)).err(),
        Some(Error::Encoding)
    );

    // A derived field edited so that it no longer follows from the rest: the
    // bytes decode, but not to this `Admitted`.
    let mut prepared = Parts::of(&program).admit().unwrap().into_parts();
    prepared.relations[1].universe += 1;
    assert_eq!(
        encode_prepared(&datalog::Admitted::from_parts_unchecked(prepared)).err(),
        Some(Error::DatalogBinding(datalog::BindingRefusal {
            object: datalog::BindingObject::PreparedEncoding,
            reason: datalog::BindingReason::RoundTripMismatch
        }))
    );
}

/// The reference producer's certificates differ from the demand-driven
/// evaluator's on every fixture, are accepted by both checkers from the bytes
/// alone, and establish what the in-process path establishes.
#[test]
fn certificates_are_checked_from_the_bytes_alone() {
    for (program, evaluator) in fixtures().into_iter().zip(EVALUATOR_CERTIFICATES) {
        let admitted = Parts::of(&program).admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        let (certificate, ranked_certificate) = reference(&admitted);
        assert!(!certificate.rules.is_empty());
        let digest = |json: Vec<u8>| hex(&contract::identity_of(&json));
        assert_ne!(
            digest(serde_json::to_vec(&certificate).unwrap()),
            evaluator.0
        );
        assert_ne!(
            digest(serde_json::to_vec(&ranked_certificate).unwrap()),
            evaluator.1
        );
        let relations = derivation::check(Source::Prepared(&bytes), &certificate).unwrap();
        assert_eq!(
            relations,
            derivation::check_admitted(&admitted, &certificate).unwrap()
        );
        assert_eq!(
            ranked::check(Source::Prepared(&bytes), &ranked_certificate).unwrap(),
            ranked::check_admitted(&admitted, &ranked_certificate).unwrap()
        );
        // The sorted fallback representation gives the same verdict.
        assert_eq!(
            derivation::check_bounded(Source::Prepared(&bytes), &certificate, 0).unwrap(),
            relations
        );
        assert_eq!(
            derivation::check_bounded(Source::Prepared(&bytes), &certificate, u64::MAX).unwrap(),
            relations
        );
        assert!(ranked::check_bounded(Source::Prepared(&bytes), &ranked_certificate, 0).is_ok());
        assert_eq!(
            ranked::check_bounded(Source::Prepared(&bytes), &ranked_certificate, u64::MAX).unwrap(),
            ranked::check(Source::Prepared(&bytes), &ranked_certificate).unwrap()
        );
        // The wire door refuses the prepared certificate: the identities
        // differ.
        assert_eq!(
            derivation::check(Source::Wire(&program), &certificate).err(),
            Some(DerivationRejection::Binding)
        );
    }
}

#[test]
fn oversized_direct_limit_is_clamped_for_a_sparse_large_universe() {
    let domain = (ergodis_verify::DIRECT_LIMIT + 1) as u32;
    let variable = Term::Variable("x".to_owned());
    let program = Program {
        schema: datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            contract::Relation {
                name: "edge".to_owned(),
                arity: 1,
                input: true,
            },
            contract::Relation {
                name: "path".to_owned(),
                arity: 1,
                input: false,
            },
        ],
        facts: vec![contract::Fact {
            relation: "edge".to_owned(),
            tuple: vec![0],
            cost: 1,
        }],
        rules: vec![contract::Rule {
            head: contract::Atom {
                relation: "path".to_owned(),
                terms: vec![variable.clone()],
            },
            body: vec![contract::Atom {
                relation: "edge".to_owned(),
                terms: vec![variable],
            }],
        }],
        symmetries: Vec::new(),
    };
    let admitted = datalog::admit(&program).unwrap();
    assert!(admitted
        .relations()
        .iter()
        .any(|relation| u64::from(domain) > ergodis_verify::DIRECT_LIMIT
            && relation.universe > ergodis_verify::DIRECT_LIMIT));
    let prepared = Parts::of(&program).admit().unwrap();
    let bytes = encode_prepared(&prepared).unwrap();
    let (derivations, ranks) = reference(&prepared);
    derivation::check_bounded(Source::Prepared(&bytes), &derivations, u64::MAX).unwrap();
    ranked::check_bounded(Source::Prepared(&bytes), &ranks, u64::MAX).unwrap();
}

/// The wire door admits the Datalog schema only. A certificate of the Datalog
/// program is accepted; the same certificate rebound to the identity the
/// program had when both admissions shared the grounded schema is refused,
/// under either schema, and so is the grounded-schema program itself.
#[test]
fn the_wire_door_binds_to_the_datalog_identity_only() {
    for program in fixtures() {
        let admitted = datalog::admit(&program).unwrap();
        let (certificate, ranked_certificate) = reference(&admitted);
        let relations = derivation::check(Source::Wire(&program), &certificate).unwrap();
        assert_eq!(
            ranked::check(Source::Wire(&program), &ranked_certificate)
                .unwrap()
                .len(),
            relations.len()
        );
        let mut grounded = program.clone();
        grounded.schema = contract::SCHEMA.to_owned();
        assert_eq!(datalog::admit(&grounded).err(), Some(Error::Schema));
        let shared = contract::identity_of(&contract::encode_source(&grounded).unwrap());
        assert_ne!(shared, admitted.source_id());
        let mut legacy = certificate.clone();
        legacy.source_id = shared;
        let mut legacy_ranked = ranked_certificate.clone();
        legacy_ranked.source_id = shared;
        assert_eq!(
            derivation::check(Source::Wire(&program), &legacy).err(),
            Some(DerivationRejection::Binding)
        );
        assert_eq!(
            ranked::check(Source::Wire(&program), &legacy_ranked).err(),
            Some(RankedRejection::Binding)
        );
        // The grounded schema is refused at admission, and the refusal keeps
        // its reason through either checker.
        let schema = AdmissionRefusal::Schema;
        for certificate in [&legacy, &certificate] {
            assert_eq!(
                derivation::check(Source::Wire(&grounded), certificate).err(),
                Some(DerivationRejection::Admission(schema))
            );
        }
        assert_eq!(
            ranked::check(Source::Wire(&grounded), &legacy_ranked).err(),
            Some(RankedRejection::Admission(schema))
        );
    }
}

/// Derivations `order` lists, in that order, with every derivation reference
/// renumbered to its new position. `order` is a permutation of the
/// derivation indices.
fn reorder(
    certificate: &DerivationCertificate,
    admitted: &Admitted,
    order: &[usize],
) -> DerivationCertificate {
    let blocks = blocks(certificate, admitted);
    let mut position = vec![0u32; order.len()];
    for (new, &old) in order.iter().enumerate() {
        position[old] = new as u32;
    }
    let facts = certificate.fact_count;
    let mut out = certificate.clone();
    out.rules.clear();
    out.premises.clear();
    out.tuples.clear();
    for &old in order {
        let (premises, tuple) = &blocks[old];
        out.rules.push(certificate.rules[old]);
        out.premises.extend(premises.iter().map(|&reference| {
            if reference > facts {
                facts + 1 + position[(reference - facts - 1) as usize]
            } else {
                reference
            }
        }));
        out.tuples.extend_from_slice(tuple);
    }
    out
}

/// Each derivation's premise block and listed tuple.
fn blocks(certificate: &DerivationCertificate, admitted: &Admitted) -> Vec<(Vec<u32>, Vec<u32>)> {
    let mut premise = 0usize;
    let mut tuple = 0usize;
    certificate
        .rules
        .iter()
        .map(|&rule| {
            let rule = &admitted.rules()[rule as usize];
            let stride = premise_stride(rule.body.len());
            let arity = rule.head.slots.len();
            let block = (
                certificate.premises[premise..premise + stride].to_vec(),
                certificate.tuples[tuple..tuple + arity].to_vec(),
            );
            premise += stride;
            tuple += arity;
            block
        })
        .collect()
}

/// A depth-first order: repeatedly the latest-listed derivation whose
/// premises are all already listed. Each derivation is followed as soon as
/// possible by what it enables, across rounds, which no round-major producer
/// emits once a derivation enables another.
fn depth_first(certificate: &DerivationCertificate, admitted: &Admitted) -> Vec<usize> {
    let facts = certificate.fact_count;
    let needs: Vec<Vec<usize>> = blocks(certificate, admitted)
        .into_iter()
        .map(|(premises, _)| {
            premises
                .into_iter()
                .filter(|&reference| reference > facts)
                .map(|reference| (reference - facts - 1) as usize)
                .collect()
        })
        .collect();
    let mut listed = vec![false; needs.len()];
    let mut order = Vec::with_capacity(needs.len());
    while order.len() < needs.len() {
        let next = (0..needs.len())
            .rev()
            .find(|&i| !listed[i] && needs[i].iter().all(|&j| listed[j]))
            .unwrap();
        listed[next] = true;
        order.push(next);
    }
    order
}

/// The relations a check establishes, each as a sorted set of tuples, so two
/// certificates of one least model compare equal whatever order they list it
/// in.
fn as_sets(relations: Vec<Vec<u32>>, admitted: &Admitted) -> Vec<Vec<Vec<u32>>> {
    relations
        .iter()
        .zip(admitted.relations())
        .map(|(rows, relation)| {
            let mut tuples: Vec<Vec<u32>> = rows
                .chunks(usize::from(relation.arity))
                .map(<[u32]>::to_vec)
                .collect();
            tuples.sort_unstable();
            tuples
        })
        .collect()
}

/// Valid certificates no round-major producer emits, built by hand from the
/// reference certificates, are accepted through the bytes on every fixture:
/// the derivations in a depth-first order, and ranks that are not the least
/// ones. The same certificates with one derivation moved ahead of a premise,
/// or one rank no longer above its premises', are refused.
#[test]
fn hand_built_certificates_are_accepted_and_their_breakages_refused() {
    for program in fixtures() {
        let admitted = Parts::of(&program).admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        let (certificate, ranked_certificate) = reference(&admitted);
        let expected = as_sets(
            derivation::check(Source::Prepared(&bytes), &certificate).unwrap(),
            &admitted,
        );

        let order = depth_first(&certificate, &admitted);
        let identity: Vec<usize> = (0..order.len()).collect();
        assert_ne!(order, identity, "the depth-first order is the listed one");
        let deep = reorder(&certificate, &admitted, &order);
        assert_eq!(
            as_sets(
                derivation::check(Source::Prepared(&bytes), &deep).unwrap(),
                &admitted
            ),
            expected
        );
        // Move a derivation that has a derived premise to the front: it now
        // refers to a later derivation.
        let facts = certificate.fact_count;
        let dependent = blocks(&deep, &admitted)
            .iter()
            .position(|(premises, _)| premises.iter().any(|&reference| reference > facts))
            .unwrap();
        let mut early: Vec<usize> = vec![dependent];
        early.extend((0..order.len()).filter(|&i| i != dependent));
        let broken = reorder(&deep, &admitted, &early);
        assert_eq!(
            derivation::check(Source::Prepared(&bytes), &broken).err(),
            Some(DerivationRejection::Rank(0))
        );

        // Ranks three times the round plus a varying offset below three are
        // still above every premise's rank.
        let mut spread = ranked_certificate.clone();
        for listed in &mut spread.relations {
            for (i, rank) in listed.ranks.iter_mut().enumerate() {
                *rank = 3 * *rank + (i as u32 % 3);
            }
        }
        assert_ne!(spread, ranked_certificate);
        assert_eq!(
            as_sets(
                ranked::check(Source::Prepared(&bytes), &spread).unwrap(),
                &admitted
            ),
            expected
        );
        // A tuple of the highest rank set to the lowest a derived tuple can
        // have: its premises include derived tuples, so it is unjustified.
        let (relation, index) = spread
            .relations
            .iter()
            .enumerate()
            .flat_map(|(r, listed)| {
                listed
                    .ranks
                    .iter()
                    .enumerate()
                    .map(move |(i, &k)| (k, r, i))
            })
            .max()
            .map(|(_, r, i)| (r, i))
            .unwrap();
        let mut flattened = spread.clone();
        flattened.relations[relation].ranks[index] = 1;
        assert_eq!(
            ranked::check(Source::Prepared(&bytes), &flattened).err(),
            Some(RankedRejection::Unjustified(relation as u32, index as u32))
        );
    }
}

/// A certificate of one prepared source is refused against the bytes of
/// another, including a source that differs from it by one fact, and bytes
/// the decoder refuses refuse every certificate.
#[test]
fn a_certificate_binds_to_its_own_source_bytes() {
    let a = Parts::of(&closure());
    let mut b_one_fact = a.clone();
    b_one_fact.facts[0].extend_from_slice(&[4, 0]);
    let b_other = Parts::of(&same_generation());
    let admitted = a.admit().unwrap();
    let (certificate, ranked_certificate) = reference(&admitted);
    for b in [&b_one_fact, &b_other] {
        let bytes = encode_prepared(&b.admit().unwrap()).unwrap();
        assert_eq!(
            derivation::check(Source::Prepared(&bytes), &certificate).err(),
            Some(DerivationRejection::Binding)
        );
        assert_eq!(
            ranked::check(Source::Prepared(&bytes), &ranked_certificate).err(),
            Some(RankedRejection::Binding)
        );
    }
    let bytes = encode_prepared(&admitted).unwrap();
    for refused in [&bytes[..bytes.len() - 1], &[]] {
        // The checkers return the decoder's own refusal, not a bare binding.
        let reason = AdmissionRefusal::from(decode_prepared(refused).unwrap_err());
        assert_eq!(
            derivation::check(Source::Prepared(refused), &certificate).err(),
            Some(DerivationRejection::Admission(reason))
        );
        assert_eq!(
            ranked::check(Source::Prepared(refused), &ranked_certificate).err(),
            Some(RankedRejection::Admission(reason))
        );
    }
}

/// Every single-field mutation of a derivation certificate is refused
/// through the bytes, with the rejection the in-process path gives.
#[test]
fn mutated_derivation_certificates_are_refused_through_the_bytes() {
    for program in fixtures() {
        let admitted = Parts::of(&program).admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        let (good, _) = reference(&admitted);
        let mut mutants: Vec<(String, DerivationCertificate)> = Vec::new();
        let mut push = |label: String, edit: &dyn Fn(&mut DerivationCertificate)| {
            let mut certificate = good.clone();
            edit(&mut certificate);
            mutants.push((label, certificate));
        };
        push("schema".into(), &|c| c.schema.push('x'));
        push("identity".into(), &|c| c.source_id[0] ^= 1);
        push("fact count".into(), &|c| c.fact_count += 1);
        push("last derivation dropped".into(), &|c| {
            let rule = c.rules.pop().unwrap();
            let stride = premise_stride(admitted.rules()[rule as usize].body.len());
            c.premises.truncate(c.premises.len() - stride);
            let arity = admitted.rules()[rule as usize].head.slots.len();
            c.tuples.truncate(c.tuples.len() - arity);
        });
        push("first derivation repeated".into(), &|c| {
            let rule = c.rules[0];
            let stride = premise_stride(admitted.rules()[rule as usize].body.len());
            let arity = admitted.rules()[rule as usize].head.slots.len();
            c.rules.push(rule);
            c.premises.extend(c.premises[..stride].to_vec());
            c.tuples.extend(c.tuples[..arity].to_vec());
        });
        push("a trailing premise".into(), &|c| c.premises.push(1));
        push("a trailing tuple value".into(), &|c| c.tuples.push(0));
        for i in 0..good.rules.len() {
            push(format!("rule {i} out of range"), &|c| {
                c.rules[i] = admitted.rules().len() as u32
            });
        }
        for i in 0..good.premises.len() {
            push(format!("premise {i} plus one"), &|c| c.premises[i] += 1);
            push(format!("premise {i} zero"), &|c| {
                c.premises[i] = if c.premises[i] == 0 { 1 } else { 0 }
            });
        }
        for i in 0..good.tuples.len() {
            push(format!("tuple value {i}"), &|c| {
                c.tuples[i] = (c.tuples[i] + 1) % admitted.domain()
            });
        }
        for (label, certificate) in &mutants {
            let through_bytes = derivation::check(Source::Prepared(&bytes), certificate);
            assert!(through_bytes.is_err(), "{label} accepted");
            assert_eq!(
                through_bytes,
                derivation::check_admitted(&admitted, certificate),
                "{label}"
            );
        }
    }
}

/// Every single-field mutation of a ranked certificate is refused through
/// the bytes, with the rejection the in-process path gives.
#[test]
fn mutated_ranked_certificates_are_refused_through_the_bytes() {
    for program in fixtures() {
        let admitted = Parts::of(&program).admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        let (_, good) = reference(&admitted);
        let mut mutants: Vec<(String, RankedCertificate)> = Vec::new();
        let mut push = |label: String, edit: &dyn Fn(&mut RankedCertificate)| {
            let mut certificate = good.clone();
            edit(&mut certificate);
            mutants.push((label, certificate));
        };
        push("schema".into(), &|c| c.schema.push('x'));
        push("identity".into(), &|c| c.source_id[31] ^= 1);
        push("a relation dropped".into(), &|c| {
            c.relations.pop();
        });
        for (r, listed) in good.relations.iter().enumerate() {
            let arity = usize::from(admitted.relations()[r].arity);
            if admitted.relations()[r].input {
                push(format!("a tuple listed for input relation {r}"), &|c| {
                    c.relations[r].tuples.extend(vec![0; arity]);
                    c.relations[r].ranks.push(1);
                });
                continue;
            }
            let count = listed.ranks.len();
            for i in 0..count {
                push(format!("relation {r} rank {i} zero"), &|c| {
                    c.relations[r].ranks[i] = 0
                });
                if listed.ranks[i] > 1 {
                    push(format!("relation {r} rank {i} lowered"), &|c| {
                        c.relations[r].ranks[i] = 1
                    });
                }
                push(format!("relation {r} tuple {i} dropped"), &|c| {
                    c.relations[r].tuples.drain(i * arity..(i + 1) * arity);
                    c.relations[r].ranks.remove(i);
                });
                push(format!("relation {r} tuple {i} repeated"), &|c| {
                    let tuple = c.relations[r].tuples[i * arity..(i + 1) * arity].to_vec();
                    c.relations[r].tuples.extend(tuple);
                    c.relations[r].ranks.push(listed.ranks[i]);
                });
            }
            if count > 0 {
                push(format!("relation {r} a rank missing"), &|c| {
                    c.relations[r].ranks.pop();
                });
            }
        }
        for (label, certificate) in &mutants {
            let through_bytes = ranked::check(Source::Prepared(&bytes), certificate);
            assert!(through_bytes.is_err(), "{label} accepted");
            assert_eq!(
                through_bytes,
                ranked::check_admitted(&admitted, certificate),
                "{label}"
            );
        }
    }
}

/// All 64 assignments of input subsets over a three-value domain, with five
/// unary relations and four rules, are checked against a direct set
/// interpreter. The two rule shapes have three- and four-body joins, alongside
/// a recursive dependency and a two-body join.
#[test]
fn tiny_certificates_equal_an_independent_closure() {
    let full = tiny_source();
    assert_eq!(
        tiny_closure(&full),
        vec![
            vec![vec![0], vec![1]],
            vec![vec![1]],
            vec![vec![0], vec![1]],
            vec![vec![1]],
            vec![vec![1]],
        ]
    );
    for four_body in [false, true] {
        for e_mask in 0..8u32 {
            for f_mask in 0..8u32 {
                let mut parts = full.clone();
                if four_body {
                    // The fourth condition is independent of the first three:
                    // some input masks derive r(x) only when f contains 1.
                    parts.rules[3].1.push((1, vec![(0, 1)]));
                }
                parts.facts[0] = (0..3).filter(|&v| e_mask & (1 << v) != 0).collect();
                parts.facts[1] = (0..3).filter(|&v| f_mask & (1 << v) != 0).collect();
                let expected = tiny_closure(&parts);
                let admitted = parts.admit().unwrap();
                let bytes = encode_prepared(&admitted).unwrap();
                let (trace, ranks) = reference(&admitted);
                let wire = tiny_program(&parts);
                let wire_admitted = datalog::admit(&wire).unwrap();
                let (wire_trace, wire_ranks) = reference(&wire_admitted);
                for limit in [0, u64::MAX] {
                    assert_eq!(
                        as_sets(
                            derivation::check_bounded(Source::Prepared(&bytes), &trace, limit)
                                .unwrap(),
                            &admitted
                        ),
                        expected
                    );
                    assert_eq!(
                        as_sets(
                            ranked::check_bounded(Source::Prepared(&bytes), &ranks, limit).unwrap(),
                            &admitted
                        ),
                        expected
                    );
                    assert_eq!(
                        as_sets(
                            derivation::check_bounded(Source::Wire(&wire), &wire_trace, limit)
                                .unwrap(),
                            &wire_admitted
                        ),
                        expected
                    );
                    assert_eq!(
                        as_sets(
                            ranked::check_bounded(Source::Wire(&wire), &wire_ranks, limit).unwrap(),
                            &wire_admitted
                        ),
                        expected
                    );
                }
            }
        }
    }
}

/// Binary facts exercise four-body joins with a nonadjacent shared variable,
/// repeated relation occurrences, repeated variables, constants, and a
/// disconnected condition. Two variants empty different body relations
/// without changing the admitted rule shapes. The second source has a
/// positive cycle whose later rounds reach a constant head.
#[test]
fn tiny_nonbinary_certificates_equal_an_independent_closure() {
    let binary = tiny_binary_source();
    let cyclic = tiny_cyclic_binary_source();
    assert_eq!(
        tiny_closure(&binary)[4],
        vec![vec![0, 0], vec![0, 1], vec![1, 1]]
    );
    assert_eq!(tiny_closure(&cyclic)[4], vec![vec![2]]);
    let mut empty_gate = binary.clone();
    empty_gate.facts[2].clear();
    let mut empty_pair = binary.clone();
    empty_pair.facts[1].clear();
    for (name, parts) in [
        ("binary", binary),
        ("empty gate", empty_gate),
        ("empty pair", empty_pair),
        ("cyclic binary", cyclic),
    ] {
        let expected = tiny_closure(&parts);
        let admitted = parts.admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        let (trace, ranks) = reference(&admitted);
        let wire = tiny_program(&parts);
        let wire_admitted = datalog::admit(&wire).unwrap();
        let (wire_trace, wire_ranks) = reference(&wire_admitted);
        for limit in [0, u64::MAX] {
            assert_eq!(
                as_sets(
                    derivation::check_bounded(Source::Prepared(&bytes), &trace, limit).unwrap(),
                    &admitted
                ),
                expected,
                "{name}, trace bytes, limit={limit}"
            );
            assert_eq!(
                as_sets(
                    ranked::check_bounded(Source::Prepared(&bytes), &ranks, limit).unwrap(),
                    &admitted
                ),
                expected,
                "{name}, ranks bytes, limit={limit}"
            );
            assert_eq!(
                as_sets(
                    derivation::check_bounded(Source::Wire(&wire), &wire_trace, limit).unwrap(),
                    &wire_admitted
                ),
                expected,
                "{name}, trace wire, limit={limit}"
            );
            assert_eq!(
                as_sets(
                    ranked::check_bounded(Source::Wire(&wire), &wire_ranks, limit).unwrap(),
                    &wire_admitted
                ),
                expected,
                "{name}, ranks wire, limit={limit}"
            );
        }
    }
}

/// The certificates retain valid support for every listed tuple. Removing
/// just the final head leaves the fourth rule unclosed; retaining only the
/// first derived tuple leaves the second rule unclosed, despite the cycle.
#[test]
fn tiny_cyclic_nary_omissions_report_the_original_rule_index() {
    let parts = tiny_cyclic_binary_source();
    let admitted = parts.admit().unwrap();
    let bytes = encode_prepared(&admitted).unwrap();
    let wire = tiny_program(&parts);
    let wire_admitted = datalog::admit(&wire).unwrap();
    let (trace, ranks) = reference(&admitted);
    let (wire_trace, wire_ranks) = reference(&wire_admitted);
    assert_eq!(trace.rules, vec![0, 1, 2, 3]);
    assert_eq!(ranks.relations[2].tuples, vec![0, 2]);
    assert_eq!(ranks.relations[3].tuples, vec![1]);
    assert_eq!(ranks.relations[4].tuples, vec![2]);
    let omissions = |trace: &DerivationCertificate, ranks: &RankedCertificate| {
        let mut no_final_trace = trace.clone();
        no_final_trace.rules.pop();
        no_final_trace
            .premises
            .truncate(no_final_trace.premises.len() - premise_stride(2));
        no_final_trace.tuples.pop();
        let mut no_final_ranks = ranks.clone();
        no_final_ranks.relations[4].tuples.clear();
        no_final_ranks.relations[4].ranks.clear();

        let mut first_only_trace = trace.clone();
        first_only_trace.rules.truncate(1);
        first_only_trace.premises.truncate(premise_stride(1));
        first_only_trace.tuples.truncate(1);
        let mut first_only_ranks = ranks.clone();
        for relation in &mut first_only_ranks.relations[2..] {
            relation.tuples.clear();
            relation.ranks.clear();
        }
        first_only_ranks.relations[2].tuples.push(0);
        first_only_ranks.relations[2].ranks.push(1);
        [
            ("final head", no_final_trace, no_final_ranks, 3),
            ("cycle predecessor", first_only_trace, first_only_ranks, 1),
        ]
    };
    for limit in [0, u64::MAX] {
        assert!(derivation::check_bounded(Source::Prepared(&bytes), &trace, limit).is_ok());
        assert!(ranked::check_bounded(Source::Prepared(&bytes), &ranks, limit).is_ok());
        assert!(derivation::check_bounded(Source::Wire(&wire), &wire_trace, limit).is_ok());
        assert!(ranked::check_bounded(Source::Wire(&wire), &wire_ranks, limit).is_ok());
        for ((name, trace, ranks, rule), (wire_name, wire_trace, wire_ranks, wire_rule)) in
            omissions(&trace, &ranks)
                .into_iter()
                .zip(omissions(&wire_trace, &wire_ranks))
        {
            assert_eq!((name, rule), (wire_name, wire_rule));
            assert_eq!(
                derivation::check_bounded(Source::Prepared(&bytes), &trace, limit).err(),
                Some(DerivationRejection::Incomplete(rule)),
                "{name}, trace bytes, limit={limit}"
            );
            assert_eq!(
                ranked::check_bounded(Source::Prepared(&bytes), &ranks, limit).err(),
                Some(RankedRejection::Incomplete(rule)),
                "{name}, ranks bytes, limit={limit}"
            );
            assert_eq!(
                derivation::check_bounded(Source::Wire(&wire), &wire_trace, limit).err(),
                Some(DerivationRejection::Incomplete(rule)),
                "{name}, trace wire, limit={limit}"
            );
            assert_eq!(
                ranked::check_bounded(Source::Wire(&wire), &wire_ranks, limit).err(),
                Some(RankedRejection::Incomplete(rule)),
                "{name}, ranks wire, limit={limit}"
            );
        }
    }
}

/// Both head-producing rules lack required tuples in the first case, so the
/// reported index must be the earlier rule. The second case retains the first
/// rule's heads and isolates the later rule's missing diagonal tuple.
#[test]
fn tiny_binary_omissions_use_source_rule_order() {
    let parts = tiny_binary_source();
    let admitted = parts.admit().unwrap();
    let bytes = encode_prepared(&admitted).unwrap();
    let wire = tiny_program(&parts);
    let wire_admitted = datalog::admit(&wire).unwrap();
    let (_, ranks) = reference(&admitted);
    let (_, wire_ranks) = reference(&wire_admitted);
    let omissions = |ranks: &RankedCertificate| {
        let mut both_missing = ranks.clone();
        both_missing.relations[4].tuples.clear();
        both_missing.relations[4].ranks.clear();
        let mut later_only = ranks.clone();
        let position = later_only.relations[4]
            .tuples
            .chunks_exact(2)
            .position(|tuple| tuple == [0, 0])
            .unwrap();
        later_only.relations[4]
            .tuples
            .drain(position * 2..position * 2 + 2);
        later_only.relations[4].ranks.remove(position);
        [(both_missing, 1), (later_only, 2)]
    };
    for limit in [0, u64::MAX] {
        assert!(ranked::check_bounded(Source::Prepared(&bytes), &ranks, limit).is_ok());
        assert!(ranked::check_bounded(Source::Wire(&wire), &wire_ranks, limit).is_ok());
        for ((bad, rule), (wire_bad, wire_rule)) in
            omissions(&ranks).into_iter().zip(omissions(&wire_ranks))
        {
            assert_eq!(rule, wire_rule);
            assert_eq!(
                ranked::check_bounded(Source::Prepared(&bytes), &bad, limit).err(),
                Some(RankedRejection::Incomplete(rule)),
                "prepared, rule={rule}, limit={limit}"
            );
            assert_eq!(
                ranked::check_bounded(Source::Wire(&wire), &wire_bad, limit).err(),
                Some(RankedRejection::Incomplete(rule)),
                "wire, rule={rule}, limit={limit}"
            );
        }
    }
}

/// The wide head's last key is u64::MAX when the domain is 65,536. Its two
/// variable positions and two constant positions also exercise the mixed
/// radix projection at smaller domains, including domain one.
#[test]
fn ranked_completeness_checks_mixed_four_column_heads() {
    for (domain, variable) in [(1, 0), (3, 1), (65_536, 65_535)] {
        let constant = domain - 1;
        let parts = Parts {
            domain,
            relations: vec![(b"e".to_vec(), 1, 1), (b"h".to_vec(), 4, 0)],
            rules: vec![(
                1,
                vec![
                    (1, vec![(1, 0), (0, constant), (1, 0), (0, constant)]),
                    (0, vec![(1, 0)]),
                ],
            )],
            facts: vec![vec![variable], vec![]],
        };
        let expected = vec![variable, constant, variable, constant];
        let admitted = parts.admit().unwrap();
        let bytes = encode_prepared(&admitted).unwrap();
        let wire = tiny_program(&parts);
        let wire_admitted = datalog::admit(&wire).unwrap();
        let (_, ranked) = reference(&admitted);
        let (_, wire_ranked) = reference(&wire_admitted);
        assert_eq!(ranked.relations[1].tuples, expected);
        assert_eq!(wire_ranked.relations[1].tuples, expected);
        let limits: &[u64] = if domain == 65_536 {
            &[0]
        } else {
            &[0, u64::MAX]
        };
        for &limit in limits {
            assert!(ranked::check_bounded(Source::Prepared(&bytes), &ranked, limit).is_ok());
            assert!(ranked::check_bounded(Source::Wire(&wire), &wire_ranked, limit).is_ok());
            let mut omitted = ranked.clone();
            omitted.relations[1].tuples.clear();
            omitted.relations[1].ranks.clear();
            let mut wire_omitted = wire_ranked.clone();
            wire_omitted.relations[1].tuples.clear();
            wire_omitted.relations[1].ranks.clear();
            assert_eq!(
                ranked::check_bounded(Source::Prepared(&bytes), &omitted, limit).err(),
                Some(RankedRejection::Incomplete(0)),
                "domain={domain}, prepared, limit={limit}"
            );
            assert_eq!(
                ranked::check_bounded(Source::Wire(&wire), &wire_omitted, limit).err(),
                Some(RankedRejection::Incomplete(0)),
                "domain={domain}, wire, limit={limit}"
            );
        }
    }
}

/// The first two four-column atoms bind variables 0 through 6. The guard
/// binds variable 7, then checks its repeated occurrence. Its first candidate
/// disagrees on that repetition; its second derives the mixed head below. A
/// fourth atom probes the same guard with variable 7 already bound.
#[test]
fn ranked_completeness_checks_eighth_variable_after_a_failed_guard_row() {
    let var = |index| (1, index);
    let constant = |value| (0, value);
    let parts = Parts {
        domain: 3,
        relations: vec![
            (b"a".to_vec(), 4, 1),
            (b"b".to_vec(), 4, 1),
            (b"guard".to_vec(), 4, 1),
            (b"head".to_vec(), 4, 0),
        ],
        rules: vec![(
            8,
            vec![
                (3, vec![var(7), constant(2), var(0), var(7)]),
                (0, vec![var(0), var(1), var(2), var(3)]),
                (1, vec![var(4), var(5), var(6), var(0)]),
                (2, vec![var(0), var(7), var(7), constant(2)]),
                (2, vec![var(0), var(7), var(7), constant(2)]),
            ],
        )],
        facts: vec![
            vec![0, 1, 2, 0],
            vec![1, 2, 0, 0],
            vec![0, 0, 1, 2, 0, 1, 1, 2],
            vec![],
        ],
    };
    let expected = vec![1, 2, 0, 1];
    let admitted = parts.admit().unwrap();
    assert_eq!(admitted.rules()[0].variables, 8);
    let bytes = encode_prepared(&admitted).unwrap();
    let wire = tiny_program(&parts);
    let wire_admitted = datalog::admit(&wire).unwrap();
    let (_, ranked) = reference(&admitted);
    let (_, wire_ranked) = reference(&wire_admitted);
    assert_eq!(ranked.relations[3].tuples, expected);
    assert_eq!(wire_ranked.relations[3].tuples, expected);
    for limit in [0, u64::MAX] {
        assert!(ranked::check_bounded(Source::Prepared(&bytes), &ranked, limit).is_ok());
        assert!(ranked::check_bounded(Source::Wire(&wire), &wire_ranked, limit).is_ok());
        let mut omitted = ranked.clone();
        omitted.relations[3].tuples.clear();
        omitted.relations[3].ranks.clear();
        let mut wire_omitted = wire_ranked.clone();
        wire_omitted.relations[3].tuples.clear();
        wire_omitted.relations[3].ranks.clear();
        assert_eq!(
            ranked::check_bounded(Source::Prepared(&bytes), &omitted, limit).err(),
            Some(RankedRejection::Incomplete(0)),
            "prepared, limit={limit}"
        );
        assert_eq!(
            ranked::check_bounded(Source::Wire(&wire), &wire_omitted, limit).err(),
            Some(RankedRejection::Incomplete(0)),
            "wire, limit={limit}"
        );
    }
}

/// Each mutation changes one property of an otherwise valid trace. Exact
/// refusals distinguish support, reference order, shape and completeness.
#[test]
fn tiny_trace_mutations_have_their_intended_rejections() {
    let admitted = tiny_source().admit().unwrap();
    let bytes = encode_prepared(&admitted).unwrap();
    let (good, _) = reference(&admitted);
    assert_eq!(good.rules, vec![0, 0, 3, 1]);
    assert_eq!(good.fact_count, 3);
    let mut cases: Vec<(&str, DerivationCertificate, DerivationRejection)> = Vec::new();
    let mut add = |name, edit: &dyn Fn(&mut DerivationCertificate), rejection| {
        let mut bad = good.clone();
        edit(&mut bad);
        cases.push((name, bad, rejection));
    };
    add(
        "source identity",
        &|c| c.source_id[0] ^= 1,
        DerivationRejection::Binding,
    );
    add(
        "fact count",
        &|c| c.fact_count += 1,
        DerivationRejection::Binding,
    );
    add(
        "rule index",
        &|c| c.rules[0] = 4,
        DerivationRejection::Rule(0),
    );
    add(
        "missing premise",
        &|c| c.premises[0] = 0,
        DerivationRejection::Premise(0),
    );
    add(
        "wrong relation",
        &|c| c.premises[0] = 3,
        DerivationRejection::Unification(0),
    );
    add(
        "future premise",
        &|c| c.premises[0] = 4,
        DerivationRejection::Rank(0),
    );
    add(
        "wrong head",
        &|c| c.tuples[0] = 2,
        DerivationRejection::Head(0),
    );
    add(
        "trailing value",
        &|c| c.tuples.push(0),
        DerivationRejection::Coverage,
    );
    add(
        "missing closure tuple",
        &|c| {
            c.rules.pop();
            c.premises.truncate(c.premises.len() - premise_stride(2));
            c.tuples.pop();
        },
        DerivationRejection::Incomplete(1),
    );
    add(
        "duplicate derivation",
        &|c| {
            c.rules.push(good.rules[0]);
            c.premises
                .extend_from_slice(&good.premises[..premise_stride(1)]);
            c.tuples.push(good.tuples[0]);
        },
        DerivationRejection::Duplicate(4),
    );
    let nary_premise = premise_stride(1) * 2 + 2;
    add(
        "three-body premise",
        &|c| c.premises[nary_premise] = 0,
        DerivationRejection::Premise(2),
    );
    for (name, bad, expected) in cases {
        for limit in [0, u64::MAX] {
            assert_eq!(
                derivation::check_bounded(Source::Prepared(&bytes), &bad, limit).err(),
                Some(expected),
                "{name}, limit={limit}"
            );
        }
    }
    let mut four_body = tiny_source();
    four_body.rules[3].1.push((1, vec![(0, 1)]));
    let admitted = four_body.admit().unwrap();
    let bytes = encode_prepared(&admitted).unwrap();
    let (mut bad, _) = reference(&admitted);
    assert_eq!(bad.rules, vec![0, 0, 3, 1]);
    bad.premises[premise_stride(1) * 2 + 3] = 0;
    for limit in [0, u64::MAX] {
        assert_eq!(
            derivation::check_bounded(Source::Prepared(&bytes), &bad, limit).err(),
            Some(DerivationRejection::Premise(2))
        );
    }
}

/// Ranked mutations exercise coverage, duplicate detection, unsupported
/// tuples, rank order and closed-world completeness independently.
#[test]
fn tiny_ranked_mutations_have_their_intended_rejections() {
    let admitted = tiny_source().admit().unwrap();
    let bytes = encode_prepared(&admitted).unwrap();
    let (_, good) = reference(&admitted);
    assert_eq!(good.relations[2].tuples, vec![1, 0]);
    let mut cases: Vec<(&str, RankedCertificate, RankedRejection)> = Vec::new();
    let mut add = |name, edit: &dyn Fn(&mut RankedCertificate), rejection| {
        let mut bad = good.clone();
        edit(&mut bad);
        cases.push((name, bad, rejection));
    };
    add(
        "source identity",
        &|c| c.source_id[0] ^= 1,
        RankedRejection::Binding,
    );
    add(
        "relation count",
        &|c| {
            c.relations.pop();
        },
        RankedRejection::Binding,
    );
    add(
        "zero rank",
        &|c| c.relations[2].ranks[0] = 0,
        RankedRejection::Coverage(2),
    );
    add(
        "missing rank",
        &|c| {
            c.relations[2].ranks.pop();
        },
        RankedRejection::Coverage(2),
    );
    add(
        "input tuple",
        &|c| {
            c.relations[0].tuples.push(2);
            c.relations[0].ranks.push(1);
        },
        RankedRejection::Duplicate(0, 0),
    );
    add(
        "duplicate tuple",
        &|c| {
            c.relations[2].tuples.push(1);
            c.relations[2].ranks.push(1);
        },
        RankedRejection::Duplicate(2, 2),
    );
    add(
        "unsupported tuple",
        &|c| {
            c.relations[2].tuples.push(2);
            c.relations[2].ranks.push(1);
        },
        RankedRejection::Unjustified(2, 2),
    );
    add(
        "rank below premise",
        &|c| c.relations[3].ranks[0] = 1,
        RankedRejection::Unjustified(3, 0),
    );
    add(
        "missing closure tuple",
        &|c| {
            c.relations[2].tuples.pop();
            c.relations[2].ranks.pop();
        },
        RankedRejection::Incomplete(0),
    );
    for (name, bad, expected) in cases {
        for limit in [0, u64::MAX] {
            assert_eq!(
                ranked::check_bounded(Source::Prepared(&bytes), &bad, limit).err(),
                Some(expected),
                "{name}, limit={limit}"
            );
        }
    }
}

#[test]
#[ignore = "recorded-check counter/profile probe; shape and repeats selected before checking"]
fn recorded_check_profile() {
    use std::io::Write;
    let repetitions = std::env::var("ERGODIS_PROFILE_REPETITIONS")
        .unwrap()
        .parse::<u32>()
        .unwrap();
    let rows = std::env::var("ERGODIS_PROFILE_ROWS")
        .unwrap()
        .parse::<u32>()
        .unwrap();
    let mut parts = tiny_source();
    if rows != 0 {
        parts.domain = rows + 1;
        parts.rules.truncate(1);
        parts.facts[0] = (0..rows).collect();
    }
    let admitted = parts.admit().unwrap();
    let (certificate, _) = reference(&admitted);
    let encoding = encode_prepared(&admitted).unwrap();
    let mut encoded_record = Vec::with_capacity(2_048);
    let mut sink = std::io::sink();
    let mut last = None;
    let mut checksum = 0_usize;
    for _ in 0..repetitions {
        let verified = derivation::check_recorded(
            Source::Prepared(&encoding),
            &certificate,
            ergodis_verify::DIRECT_LIMIT,
        )
        .unwrap();
        checksum += verified.relations().iter().map(Vec::len).sum::<usize>();
        encoded_record.clear();
        serde_json::to_writer(&mut encoded_record, verified.record()).unwrap();
        sink.write_all(&encoded_record).unwrap();
        sink.flush().unwrap();
        last = Some(verified);
    }
    let verified = last.unwrap();
    let mut record = verified.record().clone();
    let implementation = (record.contract, record.checker);
    record.contract.fill(0);
    record.checker.fill(0);
    println!(
        "{}",
        serde_json::json!({
            "clock":"includes JSON", "checks":repetitions,"rows":rows,"checksum":checksum,
            "derivations":certificate.rules.len(),"relations":verified.relations().iter().map(Vec::len).collect::<Vec<_>>(),
            "source_bytes":encoding.len(),"record":record,"implementation":implementation,
        })
    );
}
