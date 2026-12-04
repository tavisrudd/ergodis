use ergodis_contract::datalog::{
    admit_prepared, admit_prepared_facts, admit_prepared_facts_without_identity,
    encode_prepared_facts, PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
};

const SLOTS: &[Slot] = &[Slot::Variable(0), Slot::Variable(1)];
const SOURCE: PreparedSource<'static> = PreparedSource {
    domain: 4,
    relations: &[
        PreparedRelation {
            name: "edge",
            arity: 2,
            input: true,
        },
        PreparedRelation {
            name: "path",
            arity: 2,
            input: false,
        },
    ],
    rules: &[PreparedRule {
        head: PreparedAtom {
            relation: 1,
            slots: SLOTS,
        },
        body: &[PreparedAtom {
            relation: 0,
            slots: SLOTS,
        }],
        variables: 2,
    }],
    facts: &[&[2, 3, 0, 1, 2, 3], &[]],
};

#[test]
fn binding_preserves_the_checked_source_after_moving_its_facts() {
    let source = admit_prepared_facts(&SOURCE).unwrap();
    let expected_encoding = encode_prepared_facts(&source).unwrap();
    let expected_admission = admit_prepared(&SOURCE).unwrap();

    for admission in [
        admit_prepared_facts_without_identity(&SOURCE).unwrap(),
        source,
    ] {
        let binding = admission.binding();
        let facts = admission.into_facts();
        let rows: Vec<&[u32]> = facts.iter().map(|relation| relation.as_ref()).collect();

        assert_eq!(binding.source_id(), expected_admission.source_id());
        assert_eq!(binding.encode(&rows).unwrap(), expected_encoding);
        assert_eq!(binding.admitted(&rows).unwrap(), expected_admission);
    }
}

#[test]
fn binding_refuses_changed_facts_and_relation_lengths() {
    let binding = admit_prepared_facts(&SOURCE).unwrap().binding();
    let original = &[0, 1, 2, 3];
    let invalid: [(&str, &[&[u32]]); 6] = [
        ("changed tuple with the same length", &[&[0, 2, 2, 3], &[]]),
        ("reordered tuples", &[&[2, 3, 0, 1], &[]]),
        ("missing relation", &[original]),
        ("extra relation", &[original, &[], &[]]),
        ("short relation", &[&[0, 1, 2], &[]]),
        ("long relation", &[&[0, 1, 1, 2, 2, 3], &[]]),
    ];
    for (case, rows) in invalid {
        assert!(binding.encode(rows).is_err(), "{case}");
        assert!(binding.admitted(rows).is_err(), "{case}");
    }
}
