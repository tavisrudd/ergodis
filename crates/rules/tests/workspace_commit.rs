//! The demand workspace reserves from the caller's bound and commits from the
//! rows.
//!
//! Three properties are asserted here.
//!
//! 1. A workspace reserved at the default row bound for a program that derives
//!    a few thousand tuples commits a small fraction of what it reserves. The
//!    reservation is an anonymous mapping, so the kernel backs a page where a
//!    row lands and nowhere else.
//! 2. A second evaluation into the same workspace commits almost nothing more.
//!    The reset between evaluations walks the rows the previous one wrote
//!    rather than the capacity, so it cannot touch a page those rows did not.
//! 3. Repeated evaluation is exact: the rows, the work counts and the
//!    certificate bytes of the second evaluation equal the first's, under every
//!    policy and at a row bound far above the rows. That is what makes the
//!    high-water reset a reset and not a leak of the previous evaluation's
//!    state, and it is the test a wrong reset fails.

#[cfg(any(target_os = "linux", feature = "instrument"))]
use ergodis_contract::datalog::DATALOG_SCHEMA;
#[cfg(feature = "instrument")]
use ergodis_contract::rule_contract::Error;
#[cfg(any(target_os = "linux", feature = "instrument"))]
use ergodis_contract::rule_contract::{self as contract, Fact, Program, Relation};
#[cfg(any(target_os = "linux", feature = "instrument"))]
use ergodis_rules::demand::{Policy, MAX_ROWS};
#[cfg(any(target_os = "linux", feature = "instrument"))]
use ergodis_rules::Demand;

/// A closure program over `domain` whose edges are a simple chain of `nodes`,
/// so the tuple universe is `domain^2` and the relation is small.
#[cfg(any(target_os = "linux", feature = "instrument"))]
fn chain_closure(domain: u32, nodes: u32) -> Program {
    closure_of(domain, (0..nodes - 1).map(|x| (x, x + 1)).collect())
}

/// A closure program over `domain` whose edges are `count` disjoint pairs, so
/// its closure is the edge set itself. Used with `count` equal to a chain's
/// edge count, it is a program of the **same shape** — same relations, same
/// fact count, same arities — whose closure is far smaller, which is what lets
/// one workspace be reused across the two.
#[cfg(feature = "instrument")]
fn matching_closure(domain: u32, count: u32) -> Program {
    closure_of(domain, (0..count).map(|i| (2 * i, 2 * i + 1)).collect())
}

/// A chain closure over `domain`, plus a third relation whose rule joins
/// **both** columns of the growing `path` relation.
///
/// That join's key is two columns, so the index over `path` has a key space of
/// `domain^2` and a bucket head of `domain^2` slots — 64 MiB at a domain of
/// 4,096 — while the program derives a few hundred rows. A table that large
/// against its rows is the regime `RESET_FILL_BYTES_PER_ROW` decides, where a
/// linear fill would commit the whole table and the walk commits nothing. Every
/// other program in this crate's tests has a table within a small factor of its
/// rows, where both arms of the rule cost about the same and neither commits
/// anything the rows have not.
#[cfg(all(feature = "instrument", target_os = "linux"))]
fn wide_key_closure(domain: u32, nodes: u32) -> Program {
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "path".to_owned(),
                arity: 2,
                input: false,
            },
            Relation {
                name: "both".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: (0..nodes - 1)
            .map(|x| Fact {
                relation: "edge".to_owned(),
                tuple: vec![x, x + 1],
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules(
            "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z). \
             both(x,y) :- edge(x,y), path(x,y).",
        )
        .unwrap(),
        symmetries: Vec::new(),
    }
}

#[cfg(any(target_os = "linux", feature = "instrument"))]
fn closure_of(domain: u32, edges: Vec<(u32, u32)>) -> Program {
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "path".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: edges
            .into_iter()
            .map(|(x, y)| Fact {
                relation: "edge".to_owned(),
                tuple: vec![x, y],
                cost: 1,
            })
            .collect(),
        rules: contract::parse_rules("path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).")
            .unwrap(),
        symmetries: Vec::new(),
    }
}

/// This process's resident set in bytes, from the kernel's own counter.
#[cfg(target_os = "linux")]
fn resident_bytes() -> u64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = statm.split_whitespace().nth(1).unwrap().parse().unwrap();
    pages * 4096
}

#[cfg(target_os = "linux")]
#[test]
fn a_default_bound_workspace_commits_a_small_fraction_of_what_it_reserves() {
    // Domain 4,096 and arity two is a tuple universe of 2^24, so the default
    // row bound reserves the full row capacity for the derived relation.
    let plan = Demand::builder(chain_closure(4096, 64))
        .max_rows(MAX_ROWS)
        .policy(Policy::Auto)
        .build()
        .unwrap();
    let reserved = plan.workspace_bytes();
    assert!(
        reserved > 400_000_000,
        "this program must reserve enough for the ratio to mean something: {reserved}"
    );

    let before = resident_bytes();
    let mut workspace = plan.workspace().unwrap();
    let first = plan.evaluate_into(&mut workspace).unwrap();
    let after_first = resident_bytes();
    assert_eq!(first.derived, 64 * 63 / 2);

    let committed = after_first.saturating_sub(before);
    assert!(
        committed * 20 < reserved,
        "committed {committed} against reserved {reserved}"
    );

    // A second evaluation resets by the rows the first wrote, so it commits
    // almost nothing beyond them.
    let second = plan.evaluate_into(&mut workspace).unwrap();
    let after_second = resident_bytes();
    assert_eq!(first, second);
    let grew = after_second.saturating_sub(after_first);
    assert!(
        grew * 20 < reserved,
        "second evaluation committed {grew} against reserved {reserved}"
    );
}

#[cfg(target_os = "linux")]
#[cfg(feature = "instrument")]
#[test]
fn a_bucket_head_large_against_its_rows_is_never_returned_to_empty_by_a_fill() {
    // What `RESET_FILL_BYTES_PER_ROW` decides, asserted directly. The test above
    // binds the *reservation* not being committed and cannot see this rule: its
    // whole workspace-table footprint is a 2 MiB bitmap and a 16 KiB head, so
    // filling every table on every reset commits 2.2 MB against its 26.9 MB
    // threshold. Here the bucket head is 64 MiB over a few hundred rows, which
    // is the regime the rule exists for, and a reset that fills it commits the
    // whole table.
    //
    // The first evaluation is the discriminator and that is a property of the
    // rule rather than a choice: a fresh workspace's row count is zero, so the
    // inverted rule `bytes > 64 * rows` fills on the *first* reset too, and by
    // the second there is nothing left to commit. The second evaluation's delta
    // is asserted as well, because it is what the reset rule decides once the
    // workspace is in steady state.
    let plan = Demand::builder(wide_key_closure(4096, 20))
        .max_rows(MAX_ROWS)
        .policy(Policy::Auto)
        .build()
        .unwrap();

    // The program's shape is the point of the test, so it is asserted rather
    // than assumed: one dynamic direct-addressed index whose head is 2^24
    // slots.
    let head = plan
        .index_plans()
        .into_iter()
        .filter(|index| index.grows)
        .max_by_key(|index| index.slots)
        .expect("the program must have an index over a relation that grows");
    assert!(head.direct, "the program's index must be direct-addressed");
    assert_eq!(head.key_space, 1 << 24);
    assert_eq!(head.slots, 1 << 24);
    let head_bytes = 4 * u64::from(head.slots);

    let before = resident_bytes();
    let mut workspace = plan.workspace().unwrap();
    let first = plan.evaluate_into(&mut workspace).unwrap();
    let after_first = resident_bytes();
    assert_eq!(first.derived, 20 * 19 / 2 + 19);

    let committed = after_first.saturating_sub(before);
    assert!(
        committed * 4 < head_bytes,
        "the first evaluation committed {committed} bytes against a {head_bytes}-byte \
         bucket head, so the reset filled the head rather than walking the rows"
    );

    let second = plan.evaluate_into(&mut workspace).unwrap();
    let after_second = resident_bytes();
    assert_eq!(first, second);
    let grew = after_second.saturating_sub(after_first);
    assert!(
        grew * 8 < head_bytes,
        "the second evaluation committed {grew} bytes against a {head_bytes}-byte bucket head"
    );
}

#[cfg(feature = "instrument")]
#[test]
fn repeated_evaluation_at_a_bound_far_above_the_rows_is_exact_under_every_policy() {
    let program = chain_closure(1024, 48);
    for policy in [
        Policy::Auto,
        Policy::Direct,
        Policy::Sparse,
        Policy::SparseIndexes,
        Policy::SparseMembership,
    ] {
        let plan = Demand::builder(program.clone())
            .max_rows(MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let mut workspace = plan.workspace().unwrap();
        let mut seen: Option<(_, Vec<Vec<u32>>, Vec<u8>)> = None;
        for round in 0..4 {
            let evaluation = plan.evaluate_into(&mut workspace).unwrap();
            let rows: Vec<Vec<u32>> = (0..program.relations.len() as u32)
                .map(|r| plan.rows(&workspace, r).unwrap().to_vec())
                .collect();
            let certificate = plan.certificate(&workspace).unwrap();
            plan.verify(&certificate).unwrap();
            let bytes = serde_json::to_vec(&certificate).unwrap();
            match &seen {
                None => seen = Some((evaluation, rows, bytes)),
                Some(first) => {
                    assert_eq!(first.0, evaluation, "{policy:?} work counts, round {round}");
                    assert_eq!(first.1, rows, "{policy:?} rows, round {round}");
                    assert_eq!(first.2, bytes, "{policy:?} certificate, round {round}");
                }
            }
        }
        assert_eq!(seen.unwrap().0.derived, 48 * 47 / 2);
    }
}

#[cfg(feature = "instrument")]
#[test]
fn a_reused_workspace_agrees_with_a_fresh_one_under_every_policy() {
    // The reset's own negative control: whatever the previous evaluation left
    // behind, the next one must produce what a workspace that never held it
    // produces. A reset that clears too little fails here and nowhere else.
    let first = chain_closure(1024, 48);
    let second = matching_closure(1024, 47);
    for policy in [Policy::Auto, Policy::Sparse, Policy::SparseMembership] {
        let plan = Demand::builder(first.clone())
            .max_rows(MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let mut reused = plan.workspace().unwrap();
        plan.evaluate_into(&mut reused).unwrap();

        // A different, smaller program of the same shape, evaluated into the
        // workspace the larger one just filled.
        let smaller = Demand::builder(second.clone())
            .max_rows(MAX_ROWS)
            .policy(policy)
            .build()
            .unwrap();
        let evaluation = smaller.evaluate_into(&mut reused).unwrap();
        let reused_rows: Vec<Vec<u32>> = (0..second.relations.len() as u32)
            .map(|r| smaller.rows(&reused, r).unwrap().to_vec())
            .collect();
        let reused_certificate =
            serde_json::to_vec(&smaller.certificate(&reused).unwrap()).unwrap();

        let mut fresh = smaller.workspace().unwrap();
        let fresh_evaluation = smaller.evaluate_into(&mut fresh).unwrap();
        let fresh_rows: Vec<Vec<u32>> = (0..second.relations.len() as u32)
            .map(|r| smaller.rows(&fresh, r).unwrap().to_vec())
            .collect();
        let fresh_certificate = serde_json::to_vec(&smaller.certificate(&fresh).unwrap()).unwrap();

        assert_eq!(evaluation, fresh_evaluation, "{policy:?} work counts");
        assert_eq!(reused_rows, fresh_rows, "{policy:?} rows");
        assert_eq!(
            reused_certificate, fresh_certificate,
            "{policy:?} certificate"
        );
        assert_eq!(evaluation.derived, 47);
    }
}

#[cfg(feature = "instrument")]
#[test]
fn a_same_shape_program_over_a_different_domain_is_refused_rather_than_evaluated() {
    // Workspace reuse across programs is an intended capability and the test
    // above establishes it, but it varies only the fact set. Vary the *domain*
    // and the reset stops being exact: it walks the previous evaluation's rows
    // and recomputes each key with the current plan's domain, so it clears the
    // wrong slots and leaves the rest of the previous evaluation behind. The
    // symptom is not a wrong answer — a stale bucket head makes `next[row]`
    // point at the row itself and the chain never terminates — so the refusal
    // has to come from `shape()`, and this test is what binds it.
    //
    // Before `shape()` compared the domain, this sequence evaluated A and B
    // correctly and then did not terminate on the third call, past a 60-second
    // cap on pristine shipped code.
    let bound = 1 << 20;
    let over_4096 = Demand::builder(chain_closure(4096, 20))
        .max_rows(bound)
        .policy(Policy::Sparse)
        .build()
        .unwrap();
    let over_2048 = Demand::builder(matching_closure(2048, 19))
        .max_rows(bound)
        .policy(Policy::Sparse)
        .build()
        .unwrap();

    // Same table shape: same relations, same arities, same fact count, same row
    // capacity, and each plan's own workspace is accepted by its own plan.
    assert_eq!(
        over_4096.workspace_bytes(),
        over_2048.workspace_bytes(),
        "the two plans must reserve the same workspace for the refusal to be about the domain"
    );

    let mut shared = over_4096.workspace().unwrap();
    let first = over_4096.evaluate_into(&mut shared).unwrap();
    assert_eq!(first.derived, 190);

    // The different-domain plan is refused on the ordinary result path.
    assert_eq!(
        over_2048.evaluate_into(&mut shared).unwrap_err(),
        Error::DatalogBinding(ergodis_contract::datalog::BindingRefusal {
            object: ergodis_contract::datalog::BindingObject::Workspace,
            reason: ergodis_contract::datalog::BindingReason::WorkspaceShapeMismatch,
        }),
        "a workspace reserved over domain 4,096 must not be evaluated into by a plan over 2,048"
    );

    // And the original plan still owns its workspace, unchanged by the refusal.
    let third = over_4096.evaluate_into(&mut shared).unwrap();
    assert_eq!(third, first);

    // The refusal is about the domain and nothing else: each plan evaluates
    // into its own workspace.
    let mut fresh = over_2048.workspace().unwrap();
    assert_eq!(over_2048.evaluate_into(&mut fresh).unwrap().derived, 19);
}
