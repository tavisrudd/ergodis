//! Deterministic export from the stratifier's prepared layer shape to the
//! core's Datalog wire program.
//!
//! This is a cold serialization boundary. The source already owns resolved
//! relation indices, rule slots and flat fact slices; the export gives those
//! values the names and owned vectors required by the core wire contract.
//! Core Datalog admission is the fragment gate for both the prepared source
//! and the resulting wire program, so this module does not maintain a second
//! copy of the core's arity, body or variable limits.

use ergodis_contract::datalog::{self, Admitted, AtomRef, PreparedAtom, PreparedSource, Slot};
use ergodis_contract::rule_contract::{self, Atom, Fact, Program, Relation, Rule, Term};

/// Why a prepared layer could not be exported as an admitted Datalog program.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The source did not satisfy the core's prepared Datalog contract.
    #[error("prepared Datalog source was refused: {0}")]
    PreparedAdmission(#[source] rule_contract::Error),
    /// The exported program did not satisfy the core's Datalog wire contract.
    #[error("exported Datalog program was refused: {0}")]
    WireAdmission(#[source] rule_contract::Error),
    /// Both forms were admitted, but their normalized relations, rules or
    /// fact sets differed. This indicates an export representation defect.
    #[error("prepared and wire Datalog admissions disagree")]
    AdmissionMismatch,
}

/// Convert a prepared layer into the core's canonical Datalog wire shape.
///
/// Relations and rules retain the layer's order. Rule variables use stable
/// names derived from their prepared indices. Facts retain their emitted order
/// and multiplicity so `rule_contract::encode_source` has a deterministic,
/// reviewable input. Admission compares fact sets semantically; it sorts and
/// deduplicates prepared facts for the evaluator, while wire identities bind
/// the fact list as encoded. Consequently, a prepared source and an equivalent
/// wire program need not have the same identity.
pub fn from_prepared(source: &PreparedSource<'_>) -> Result<Program, Error> {
    let prepared = datalog::admit_prepared(source).map_err(Error::PreparedAdmission)?;

    let relations = source
        .relations
        .iter()
        .map(|relation| Relation {
            name: relation.name.to_owned(),
            arity: relation.arity,
            input: relation.input,
        })
        .collect();

    let facts = source
        .relations
        .iter()
        .zip(source.facts)
        .flat_map(|(relation, rows)| {
            rows.chunks_exact(usize::from(relation.arity))
                .map(move |tuple| Fact {
                    relation: relation.name.to_owned(),
                    tuple: tuple.to_vec(),
                    cost: 1,
                })
        })
        .collect();

    let rules = source
        .rules
        .iter()
        .map(|rule| Rule {
            head: atom_of(source, rule.head),
            body: rule
                .body
                .iter()
                .map(|atom| atom_of(source, *atom))
                .collect(),
        })
        .collect();

    let program = Program {
        schema: datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: source.domain,
        relations,
        facts,
        rules,
        symmetries: Vec::new(),
    };

    check_wire_meaning(&prepared, program)
}

/// Export a layer from its canonical prepared bytes. This is the transfer
/// artifact's route: the bytes are the exact source the producer certified,
/// so the wire program is derived from that admitted layer rather than from a
/// second traversal of the relational IR.
pub fn from_encoding(bytes: &[u8]) -> Result<Program, Error> {
    let prepared = datalog::decode_prepared(bytes).map_err(Error::PreparedAdmission)?;
    let relations = prepared
        .relations()
        .iter()
        .map(|relation| Relation {
            name: relation.name.clone(),
            arity: relation.arity,
            input: relation.input,
        })
        .collect();
    let facts = prepared
        .facts()
        .iter()
        .map(|fact| Fact {
            relation: prepared.relations()[fact.relation as usize].name.clone(),
            tuple: prepared.tuple(fact).to_vec(),
            cost: 1,
        })
        .collect();
    let rules = prepared
        .rules()
        .iter()
        .map(|rule| Rule {
            head: admitted_atom(&prepared, &rule.head),
            body: rule
                .body
                .iter()
                .map(|atom| admitted_atom(&prepared, atom))
                .collect(),
        })
        .collect();
    let program = Program {
        schema: datalog::DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: prepared.domain(),
        relations,
        facts,
        rules,
        symmetries: Vec::new(),
    };
    check_wire_meaning(&prepared, program)
}

fn admitted_atom(source: &Admitted, atom: &AtomRef) -> Atom {
    Atom {
        relation: source.relations()[atom.relation as usize].name.clone(),
        terms: atom
            .slots
            .iter()
            .map(|slot| match *slot {
                Slot::Constant(value) => Term::Constant(value),
                Slot::Variable(index) => Term::Variable(variable_name(index)),
            })
            .collect(),
    }
}

fn check_wire_meaning(prepared: &Admitted, program: Program) -> Result<Program, Error> {
    let wire = datalog::admit(&program).map_err(Error::WireAdmission)?;
    if !same_admitted_meaning(prepared, &wire) {
        return Err(Error::AdmissionMismatch);
    }
    Ok(program)
}

fn atom_of(source: &PreparedSource<'_>, atom: PreparedAtom<'_>) -> Atom {
    Atom {
        relation: source.relations[atom.relation as usize].name.to_owned(),
        terms: atom
            .slots
            .iter()
            .map(|slot| match *slot {
                Slot::Constant(value) => Term::Constant(value),
                Slot::Variable(index) => Term::Variable(variable_name(index)),
            })
            .collect(),
    }
}

fn variable_name(index: u8) -> String {
    format!("v{index}")
}

fn same_admitted_meaning(left: &datalog::Admitted, right: &datalog::Admitted) -> bool {
    if left.domain() != right.domain()
        || left.relations() != right.relations()
        || left.rules() != right.rules()
    {
        return false;
    }

    if left.facts().len() != right.facts().len() {
        return false;
    }
    // Prepared admission stores facts in relation-major tuple order. Wire
    // admission preserves the program's first occurrence order, so sort only
    // indices into its admitted facts rather than copying every tuple.
    let mut wire_order: Vec<usize> = (0..right.facts().len()).collect();
    wire_order.sort_unstable_by(|&a, &b| {
        let a = &right.facts()[a];
        let b = &right.facts()[b];
        a.relation
            .cmp(&b.relation)
            .then_with(|| right.tuple(a).cmp(right.tuple(b)))
    });
    left.facts().iter().zip(wire_order).all(|(a, b)| {
        let b = &right.facts()[b];
        a.relation == b.relation && left.tuple(a) == right.tuple(b)
    })
}
