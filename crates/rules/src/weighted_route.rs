//! Cold construction of the relational recursive minimum over weighted links.
use ergodis_contract::{
    datalog::Slot,
    rule_contract::Error,
    weighted::{
        Addend, PreparedWeightedAtom, PreparedWeightedFacts, PreparedWeightedRule,
        PreparedWeightedSource, RelationKind, TypedValue, WeightedRelation, MAX_WEIGHTED_DOMAIN,
    },
};

/// Bind integer node/weight digits and expose the prepared source to its caller.
/// Links are flat triples (from, to, weight); sources are zero-cost node IDs.
/// The callback admits or encodes the source with the canonical contract.
pub fn with_source<T, E: From<Error>>(
    domain: u32,
    links: &[u32],
    sources: &[u32],
    use_source: impl FnOnce(&PreparedWeightedSource<'_>) -> Result<T, E>,
) -> Result<T, E> {
    if domain == 0 || domain > MAX_WEIGHTED_DOMAIN || !links.len().is_multiple_of(3) {
        return Err(Error::Source.into());
    }
    let values: Vec<TypedValue> = (0..domain)
        .map(|value| TypedValue::Integer(i64::from(value)))
        .collect();
    let relations = [
        WeightedRelation {
            name: "cost",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
        WeightedRelation {
            name: "link",
            key_arity: 3,
            kind: RelationKind::Structural,
            input: true,
        },
    ];
    let head_slots = [Slot::Variable(1)];
    let from_slots = [Slot::Variable(0)];
    let link_slots = [Slot::Variable(0), Slot::Variable(1), Slot::Variable(2)];
    let body = [
        PreparedWeightedAtom {
            relation: 0,
            slots: &from_slots,
        },
        PreparedWeightedAtom {
            relation: 1,
            slots: &link_slots,
        },
    ];
    let addends = [Addend::BodyField {
        body_atom: 1,
        column: 2,
    }];
    let rules = [PreparedWeightedRule {
        head: PreparedWeightedAtom {
            relation: 0,
            slots: &head_slots,
        },
        body: &body,
        variables: 3,
        addends: &addends,
    }];
    let source_costs = vec![0u32; sources.len()];
    let facts = [
        PreparedWeightedFacts {
            tuples: sources,
            costs: Some(&source_costs),
        },
        PreparedWeightedFacts {
            tuples: links,
            costs: None,
        },
    ];
    let prepared = PreparedWeightedSource {
        domain,
        values: &values,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };

    use_source(&prepared)
}
