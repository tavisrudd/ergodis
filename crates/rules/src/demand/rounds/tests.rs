use super::*;
use ergodis_contract::datalog::DATALOG_SCHEMA;
use ergodis_contract::derivation::DerivationCertificate;
use ergodis_contract::rule_contract::{self as contract, Fact, Program, Relation};
use proptest::prelude::*;

const _: () =
    assert!(size_of::<Slot<Filled>>().is_multiple_of(64) && align_of::<Slot<Filled>>() == 64);
const _: () = assert!(size_of::<Slot<Outcome>>().is_multiple_of(64));

#[test]
fn every_exchange_slot_starts_on_a_cache_line() {
    for words in [16, 32, 48, SLOT_WORDS] {
        let exchange = Exchange::with_geometry(3, 1, words, 1).unwrap();
        assert!(exchange.words.is_multiple_of(LANE));
        assert!(exchange.positions.is_multiple_of(LANE));
        // Every backing reserves a cache-line-aligned base and the
        // stagger adds only whole cache lines.
        for (base, stride) in [
            (exchange.entries.as_ptr() as usize, exchange.words),
            (exchange.order.as_ptr() as usize, exchange.positions),
            (exchange.link.as_ptr() as usize, exchange.positions),
            (exchange.row_of.as_ptr() as usize, exchange.positions),
            (exchange.edges.as_ptr() as usize, EDGE_WORDS),
        ] {
            for slot in 0..exchange.slots {
                assert_eq!((base + 4 * stride * slot) % 64, 0);
            }
        }
    }
}

#[test]
fn aligned_placement_keeps_edges_private_and_preserves_every_column() {
    for arity in 1..=MAX_ARITY {
        for body in 1..=MAX_BODY {
            for base in 0..LANE as u32 {
                for count in [0, 1, 15, 16, 17, 30, 31, 32, 49] {
                    let end = base + count;
                    let mut original = Vec::new();
                    let mut marks = Vec::new();
                    for row in 0..count {
                        marks.push(DUP);
                        original.push(marks.len());
                        marks.push(if row == 0 {
                            0
                        } else {
                            TAG | original[row as usize - 1] as u32
                        });
                    }
                    let candidates = marks.len();
                    let stride = arity + body;
                    let entries: Vec<AtomicU32> = (0..candidates * stride)
                        .map(|at| AtomicU32::new((at + 1) as u32))
                        .collect();
                    let link: Vec<AtomicU32> = marks.into_iter().map(AtomicU32::new).collect();
                    let mut rows = Pages::<u32>::zeroed((end as usize + LANE) * arity).unwrap();
                    let mut premises =
                        Pages::<u32>::zeroed((end as usize + LANE) * MAX_BODY).unwrap();
                    let mut next = Pages::<u32>::zeroed(end as usize + LANE).unwrap();
                    let mut row_of = Pages::<u32>::zeroed(candidates).unwrap();
                    let mut edges = Pages::<u32>::zeroed(EDGE_WORDS).unwrap();
                    let rows = as_atomic(&mut rows);
                    let premises = as_atomic(&mut premises);
                    let next = as_atomic(&mut next);
                    let row_of = as_atomic(&mut row_of);
                    let edges = as_atomic(&mut edges);
                    let mut slot = Batch {
                        slot: 0,
                        entries: candidates as u32,
                        starts: [0; MAX_PARTS],
                        ends: [0; MAX_PARTS],
                    };
                    slot.ends[0] = candidates as u32;
                    let views = Views {
                        entries: &entries,
                        order: &[],
                        link: &link,
                        row_of,
                        survivors: &[],
                        edges,
                        survivor_stride: LANE,
                        words: entries.len(),
                        positions: candidates,
                        stride,
                        batch: &[],
                    };
                    let columns = Columns {
                        rows,
                        premises,
                        width: MAX_BODY,
                        body,
                    };
                    let partition = Partition {
                        domain: 1024,
                        arity,
                        slot_mask: 0,
                        shift: 0,
                        parts: 1,
                    };
                    let lo = base.next_multiple_of(LANE as u32);
                    let hi = end / LANE as u32 * LANE as u32;
                    assert_eq!((rows.as_ptr() as usize + lo as usize * arity * 4) % 64, 0);
                    assert_eq!(
                        (premises.as_ptr() as usize + lo as usize * MAX_BODY * 4) % 64,
                        0
                    );
                    assert_eq!((next.as_ptr() as usize + lo as usize * 4) % 64, 0);
                    let (_, allocations) = ergodis_test_alloc::counted(|| {
                        place::<false>(&slot, base, end, &partition, &views, &columns, views.edges);
                    });
                    assert_eq!(allocations, 0);
                    let mut boundary = 0;
                    for row in base..end {
                        let interior = row >= lo && row < hi;
                        boundary += usize::from(!interior);
                        let input = original[(row - base) as usize] * stride;
                        for column in 0..arity {
                            assert_eq!(
                                rows[row as usize * arity + column].load(Relaxed),
                                if interior {
                                    (input + column + 1) as u32
                                } else {
                                    0
                                }
                            );
                        }
                    }
                    assert_eq!(edges[0].load(Relaxed) as usize, boundary);
                    assert!(boundary <= MAX_EDGES);
                    for at in 0..boundary {
                        let edge = EdgeRow::load(views.edges, at);
                        let tuple = load_tuple(views.entries, edge.entry as usize, arity);
                        write_row(
                            edge.row as usize,
                            edge.entry as usize,
                            &tuple,
                            arity,
                            &views,
                            &columns,
                        );
                        next[edge.row as usize]
                            .store(resolved_link(edge.position as usize, &views), Relaxed);
                    }
                    link_rows(&slot, 1, &views, next, lo, hi);
                    for row in base..end {
                        let input = original[(row - base) as usize] * stride;
                        for column in 0..arity {
                            assert_eq!(
                                rows[row as usize * arity + column].load(Relaxed),
                                (input + column + 1) as u32
                            );
                        }
                        for premise in 0..MAX_BODY {
                            assert_eq!(
                                premises[row as usize * MAX_BODY + premise].load(Relaxed),
                                if premise < body {
                                    (input + arity + premise + 1) as u32
                                } else {
                                    0
                                }
                            );
                        }
                        assert_eq!(
                            next[row as usize].load(Relaxed),
                            if row == base { 0 } else { row }
                        );
                    }
                }
            }
        }
    }
}

/// Rules over inputs `a(2)`, `b(2)`, `s(1)` and derived `p(2)`, `q(1)`,
/// `t(2)`, `w(3)`: unary copies, two-atom recursion through a bitmap or a
/// hashed head, three-atom bodies, a first-witness stop, repeated
/// variables, a constant, and a body of two growing atoms.
const RULES: &[&str] = &[
    "p(x,y) :- a(x,y).",
    "p(x,z) :- p(x,y), b(y,z).",
    "p(x,z) :- a(x,y), p(y,z).",
    "q(x) :- s(x).",
    "q(y) :- q(x), a(x,y).",
    "q(x) :- a(x,y), q(y).",
    "t(x,z) :- p(x,y), a(y,w), b(w,z).",
    "t(x,y) :- a(x,y), b(y,z).",
    "t(x,x) :- a(x,y), b(y,x).",
    "q(x) :- t(x,y), s(y).",
    "w(x,y,z) :- a(x,y), b(y,z).",
    "t(x,y) :- t(x,z), t(z,y).",
    "q(x) :- a(x,3).",
    "p(x,y) :- w(x,y,z), q(z).",
    "t(x,z) :- q(x), a(x,y), b(y,z).",
];

fn program(domain: u32, rules: &[usize], facts: &[(u8, u32, u32)]) -> Program {
    let relation = |name: &str, arity: u8, input: bool| Relation {
        name: name.to_owned(),
        arity,
        input,
    };
    let mut text = String::new();
    for &rule in rules {
        text.push_str(RULES[rule]);
        text.push(' ');
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut tuples = Vec::new();
    for &(relation, x, y) in facts {
        let (name, tuple) = match relation % 3 {
            0 => ("a", vec![x, y]),
            1 => ("b", vec![x, y]),
            _ => ("s", vec![x]),
        };
        if seen.insert((name, tuple.clone())) {
            tuples.push(Fact {
                relation: name.to_owned(),
                tuple,
                cost: 1,
            });
        }
    }
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain,
        relations: vec![
            relation("a", 2, true),
            relation("b", 2, true),
            relation("s", 1, true),
            relation("p", 2, false),
            relation("q", 1, false),
            relation("t", 2, false),
            relation("w", 3, false),
        ],
        facts: tuples,
        rules: contract::parse_rules(&text).unwrap(),
        symmetries: Vec::new(),
    }
}

type Observed = Result<(Evaluation, Vec<Vec<u32>>, DerivationCertificate), Error>;

/// Evaluate `source` on `threads` threads, with slots of `words` words
/// and every step of at least one delta row in parallel when `threads` is
/// above one, twice into one workspace, and return what a caller sees.
fn observe(source: &Program, max_rows: u32, threads: usize, words: usize) -> Observed {
    let plan = Demand::builder(source.clone())
        .max_rows(max_rows)
        .threads(threads)
        .build()
        .unwrap();
    let mut workspace = plan.workspace().unwrap();
    if threads > 1 {
        workspace.exchange = Some(Box::new(
            Exchange::with_geometry(threads, plan.steps.len(), words, 1).unwrap(),
        ));
    }
    let mut last: Option<(Evaluation, Vec<Vec<u32>>, DerivationCertificate)> = None;
    for _ in 0..2 {
        let evaluation = plan.evaluate_into(&mut workspace)?;
        let rows = (0..plan.relations.len() as u32)
            .map(|relation| plan.rows(&workspace, relation).unwrap().to_vec())
            .collect();
        let certificate = plan.certificate(&workspace).unwrap();
        let observed = (evaluation, rows, certificate);
        if let Some(previous) = &last {
            assert_eq!(previous, &observed, "a second evaluation differs");
        }
        last = Some(observed);
    }
    Ok(last.unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Random programs over random facts give the one-thread rows,
    /// work counts, certificate and refusal on several threads, with
    /// slots small enough that units chain slots, stop for want of one,
    /// slice large buckets and fall back to the one-thread kernel.
    #[test]
    fn parallel_evaluation_is_the_one_thread_evaluation(
        rules in proptest::sample::subsequence((0..RULES.len()).collect::<Vec<_>>(), 1..6),
        nodes in 4u32..48,
        wide in any::<bool>(),
        raw in proptest::collection::vec((0u8..3, 0u32..48, 0u32..48), 1..240),
        hub in 0u32..48,
        skew in 0usize..4,
        bounded in any::<bool>(),
        words in 16usize..96,
    ) {
        // A wide domain gives a binary relation a hashed membership, and
        // a skew sends many edges into one hub, whose bucket is large.
        let (domain, offset) = if wide { (1 << 16, 40_000) } else { (64, 8) };
        let facts: Vec<(u8, u32, u32)> = raw
            .iter()
            .enumerate()
            .map(|(at, &(relation, x, y))| {
                let y = if skew > 0 && at % (skew + 1) != 0 { hub } else { y };
                (relation, offset + x % nodes, offset + y % nodes)
            })
            .collect();
        let source = program(domain, &rules, &facts);
        let max_rows = if bounded { 40 } else { MAX_ROWS };
        let one = observe(&source, max_rows, 1, words);
        for threads in [2, 3, 5] {
            prop_assert_eq!(&observe(&source, max_rows, threads, words), &one, "{} threads", threads);
        }
    }
}

/// A hub's bucket larger than four slots is cut into slices, and a row of
/// a three-atom body with more candidates than every slot holds runs on
/// the one-thread kernel; both give the one-thread result.
#[test]
fn large_buckets_and_rows_give_the_one_thread_result() {
    // Values sit in a wide domain, so that even the unary relation's
    // bitmap spans enough cache lines to be partitioned.
    let base = 40_000;
    let mut facts = Vec::new();
    for x in 1..400u32 {
        // Every node depends on the hub, node zero, and on its successor.
        facts.push((0, base + x, base));
        facts.push((0, base + x, base + (x + 1) % 400));
        facts.push((1, base + x % 40, base + x));
    }
    facts.push((2, base, base));
    // `q` grows from the hub through `a`'s large bucket on its second
    // column; `t` joins `q` with all of `a`'s and `b`'s rows out of it.
    let source = program(1 << 16, &[3, 5, 14], &facts);
    let one = observe(&source, MAX_ROWS, 1, 16);
    assert!(one.as_ref().unwrap().0.derived > 1_000);
    for threads in [2, 3, 4] {
        for words in [16, 48] {
            assert_eq!(
                observe(&source, MAX_ROWS, threads, words),
                one,
                "{threads} {words}"
            );
        }
    }
    // A delta whose first row has a bucket to slice and whose next rows
    // fill most slots: the units behind the first wait, and some are
    // released so the first has slots to be produced in.
    let mut facts = vec![(2, base, base)];
    for x in 1..300u32 {
        facts.push((0, base + 1_000 + x, base));
    }
    for m in 1..=20u32 {
        facts.push((2, base + m, base));
        for x in 0..15u32 {
            facts.push((0, base + 2_000 + 20 * m + x, base + m));
        }
    }
    let source = program(1 << 16, &[3, 5], &facts);
    let one = observe(&source, MAX_ROWS, 1, 16);
    for threads in [2, 3] {
        assert_eq!(observe(&source, MAX_ROWS, threads, 16), one, "{threads}");
    }
}

/// A refusal raised in a step that runs in parallel names the relation,
/// the round and the rows of the one-thread refusal.
#[test]
fn a_capacity_refusal_is_the_one_thread_refusal() {
    let facts: Vec<(u8, u32, u32)> = (0..60u32)
        .flat_map(|x| [(0, x, (x + 1) % 60), (1, x, (x * 7) % 60)])
        .collect();
    let source = program(64, &[0, 1, 4, 3, 5], &facts);
    for max_rows in [10, 100, 1000, 3000] {
        let one = observe(&source, max_rows, 1, 32);
        for threads in [2, 4] {
            assert_eq!(observe(&source, max_rows, threads, 32), one, "{max_rows}");
        }
        if max_rows <= 100 {
            assert!(
                matches!(
                    one,
                    Err(Error::DatalogBudget(BudgetRefusal {
                        bound: BudgetBound::MaxRows,
                        ..
                    }))
                ),
                "{max_rows}: {one:?}"
            );
        }
    }
}

/// After setup, a parallel evaluation allocates nothing and reserves no
/// page, on the calling thread or on a worker.
#[test]
fn a_parallel_evaluation_allocates_nothing() {
    // The reservation count is the process's, so the check runs alone in
    // a child process.
    if std::env::var_os("ERGODIS_RESERVATION_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "demand::rounds::tests::a_parallel_evaluation_allocates_nothing",
            ])
            .env("ERGODIS_RESERVATION_CHILD", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let facts: Vec<(u8, u32, u32)> = (0..2_000u32)
        .flat_map(|x| {
            [
                (0, x, (x * 31 + 7) % 2_000),
                (1, x, (x * 17 + 3) % 2_000),
                (2, x, 0),
            ]
        })
        .collect();
    for wide in [false, true] {
        let (domain, offset) = if wide { (1 << 16, 40_000) } else { (4_096, 0) };
        let facts: Vec<(u8, u32, u32)> = facts
            .iter()
            .map(|&(relation, x, y)| (relation, offset + x, offset + y))
            .collect();
        let source = program(domain, &[0, 1, 3, 4, 6, 7], &facts);
        let plan = Demand::builder(source).threads(4).build().unwrap();
        let mut workspace = plan.workspace().unwrap();
        let mut exchange = Exchange::with_geometry(4, plan.steps.len(), 256, 1).unwrap();
        workers::pool(4, |pool| {
            let first = plan
                .evaluate_in_pool(&mut workspace, &mut exchange, pool)
                .unwrap();
            assert!(first.derived > 10_000);
            let reservations = crate::pages::reservations();
            let (evaluations, allocations) = ergodis_test_alloc::counted(|| {
                (0..5)
                    .map(|_| {
                        plan.evaluate_in_pool(&mut workspace, &mut exchange, pool)
                            .unwrap()
                    })
                    .collect::<Vec<_>>()
            });
            // The vector of results is the one allocation, made by the
            // test itself.
            assert_eq!(allocations, 1);
            assert!(evaluations.iter().all(|evaluation| *evaluation == first));
            assert_eq!(pool.worker_allocations(), 0);
            assert_eq!(crate::pages::reservations(), reservations);
        });
    }
}
