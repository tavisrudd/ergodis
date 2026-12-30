use ergodis_contract::capacity_selection::{Certificate, Error, Instance, NO_OPTION, VERSION};
use ergodis_test_alloc as test_alloc;
use ergodis_verify::capacity_selection::{self as verifier, Checked};

#[path = "capacity_selection/budgets.rs"]
mod budgets;
#[path = "capacity_selection/rows.rs"]
mod rows;

/// The verifier's `check`, once the same layers given one at a time have got
/// the same verdict.
fn check<'a>(instance: &Instance, certificate: &'a Certificate) -> Result<Checked<'a>, Error> {
    let found = verifier::check(instance, certificate);
    rows::assert_same_verdict(instance, certificate, &found);
    found
}

const NONE: u32 = NO_OPTION;

/// Owned flat arrays of one instance.
#[derive(Clone)]
struct Case {
    priority: u32,
    offsets: Vec<u32>,
    loads: Vec<u32>,
    scores: Vec<i64>,
}

impl Case {
    /// Families of `(load, scores)` options.
    fn new(priority: u32, families: &[&[(u32, &[i64])]]) -> Self {
        let mut case = Case {
            priority,
            offsets: vec![0],
            loads: vec![],
            scores: vec![],
        };
        for family in families {
            for &(load, score) in *family {
                case.loads.push(load);
                case.scores.extend_from_slice(score);
            }
            case.offsets.push(case.loads.len() as u32);
        }
        case
    }
    fn singles(priority: u32, options: &[(u32, &[i64])]) -> Self {
        let families: Vec<[(u32, &[i64]); 1]> = options.iter().map(|&o| [o]).collect();
        let families: Vec<&[(u32, &[i64])]> = families.iter().map(|f| &f[..]).collect();
        Self::new(priority, &families)
    }
    fn instance(&self) -> Instance<'_> {
        Instance::new(self.priority, &self.offsets, &self.loads, &self.scores).unwrap()
    }
}

fn example_one() -> Case {
    Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[3])]])
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// How the test producer chooses the divisor and the top capacity.
#[derive(Clone, Copy)]
enum Top {
    /// The greatest common divisor and the full capacity `budget / divisor`.
    Full,
    /// The greatest common divisor, capped at the sum of the largest loads.
    Saturated,
    /// Divisor 1 and the full capacity.
    UnitDivisor,
}

/// The exact suffix-bound certificate of `budget` by a plain dynamic program
/// over every option that fits the budget, with the canonical witness.
fn exact(case: &Case, budget: u32, top: Top) -> Certificate {
    let instance = case.instance();
    let (k, n) = (case.priority as usize, instance.families());
    let fits = |o: usize| case.loads[o] <= budget;
    let divisor = match top {
        Top::UnitDivisor => 1,
        _ => (0..case.loads.len())
            .filter(|&o| fits(o))
            .fold(0, |g, o| gcd(g, case.loads[o]))
            .max(1),
    };
    let full = (budget / divisor) as usize;
    let span: usize = (0..n)
        .map(|j| {
            let widest = instance
                .options(j)
                .filter(|&o| fits(o))
                .map(|o| case.loads[o]);
            (widest.max().unwrap_or(0) / divisor) as usize
        })
        .sum();
    let tau = match top {
        Top::Saturated => full.min(span),
        _ => full,
    };
    let extended = |o: usize| -> Vec<i64> {
        let mut value = instance.score(o).to_vec();
        value.push(-i64::from(case.loads[o]));
        value
    };
    let plus = |a: &[i64], b: &[i64]| -> Vec<i64> { a.iter().zip(b).map(|(x, y)| x + y).collect() };
    let mut table = vec![vec![vec![0i64; k + 1]; tau + 1]; n + 1];
    for j in (0..n).rev() {
        for t in 0..=tau {
            let mut best = table[j + 1][t].clone();
            for o in instance.options(j).filter(|&o| fits(o)) {
                let u = (case.loads[o] / divisor) as usize;
                if u <= t {
                    best = best.max(plus(&extended(o), &table[j + 1][t - u]));
                }
            }
            table[j][t] = best;
        }
    }
    let (mut t, mut rest) = (full, table[0][tau].clone());
    let mut witness = vec![NONE; n];
    for j in 0..n {
        if table[j + 1][t.min(tau)] == rest {
            continue;
        }
        let o = instance
            .options(j)
            .find(|&o| {
                let u = (case.loads[o] / divisor) as usize;
                fits(o) && u <= t && plus(&extended(o), &table[j + 1][(t - u).min(tau)]) == rest
            })
            .unwrap();
        witness[j] = (o - instance.options(j).start) as u32;
        rest = rest.iter().zip(extended(o)).map(|(r, e)| r - e).collect();
        t -= (case.loads[o] / divisor) as usize;
    }
    let value = &table[0][tau];
    let mut certificate = Certificate {
        source_id: instance.source_identity(budget),
        version: VERSION,
        priority: k as u32,
        families: n as u32,
        budget,
        divisor,
        top: tau as u32,
        load: value[k].unsigned_abs(),
        breakpoints: 0,
        reserved: 0,
        score: value[..k].to_vec(),
        witness,
        layers: vec![],
        times: vec![],
        values: vec![],
    };
    for layer in &table {
        let before = certificate.times.len();
        for (t, value) in layer.iter().enumerate() {
            if t == 0 || *value != layer[t - 1] {
                certificate.times.push(t as u32);
                certificate.values.extend_from_slice(value);
            }
        }
        certificate
            .layers
            .push((certificate.times.len() - before) as u32);
    }
    certificate.breakpoints = certificate.times.len() as u32;
    certificate
}

const TOPS: [Top; 3] = [Top::Full, Top::Saturated, Top::UnitDivisor];

fn assert_answer(case: &Case, budget: u32, score: &[i64], load: u64, witness: &[u32]) {
    for top in TOPS {
        let certificate = exact(case, budget, top);
        let checked = check(&case.instance(), &certificate).unwrap();
        assert_eq!(
            (
                checked.budget(),
                checked.score(),
                checked.load(),
                checked.witness()
            ),
            (budget, score, load, witness)
        );
    }
}

#[test]
fn hand_examples_are_accepted_with_their_answers() {
    let one: [(i64, u64, [u32; 3]); 8] = [
        (0, 0, [NONE, NONE, NONE]),
        (0, 0, [NONE, NONE, NONE]),
        (3, 2, [NONE, NONE, 0]),
        (5, 3, [0, NONE, NONE]),
        (7, 4, [NONE, 0, NONE]),
        (8, 5, [0, NONE, 0]),
        (10, 6, [NONE, 0, 0]),
        (12, 7, [0, 0, NONE]),
    ];
    for (budget, (score, load, witness)) in one.into_iter().enumerate() {
        assert_answer(&example_one(), budget as u32, &[score], load, &witness);
    }
    let two = Case::singles(2, &[(4, &[1, 4]), (4, &[1, 4]), (6, &[1, 6]), (7, &[1, 7])]);
    assert_answer(&two, 10, &[2, 10], 10, &[NONE, 0, 0, NONE]);
    let three = Case::singles(2, &[(9, &[1, 9]), (3, &[1, 3]), (3, &[1, 3])]);
    assert_answer(&three, 10, &[2, 6], 6, &[NONE, 0, 0]);
    let four = Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]);
    assert_answer(&four, 20, &[13], 15, &[NONE, NONE, 0]);
    assert_eq!(exact(&four, 20, Top::Full).divisor, 3);
    let five = Case::new(1, &[&[(0, &[-1]), (0, &[0])], &[], &[(5, &[2])]]);
    assert_answer(&five, 4, &[0], 0, &[NONE, NONE, NONE]);
    let six = Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]]);
    assert_answer(&six, 2, &[3, 3], 2, &[1, 0]);
}

#[test]
fn random_exact_certificates_are_accepted() {
    let mut state = 0x2545_f491_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    let mut saturated = 0;
    for trial in 0..120 {
        let k = 1 + trial % 3;
        let mut case = Case::new(k, &[]);
        for _ in 0..random(7) {
            for _ in 0..random(4) {
                case.loads.push(random(5) * (1 + trial % 3));
                case.scores.extend((0..k).map(|_| i64::from(random(9)) - 3));
            }
            case.offsets.push(case.loads.len() as u32);
        }
        for budget in 0..random(16) {
            for top in TOPS {
                let certificate = exact(&case, budget, top);
                saturated += usize::from(certificate.top < budget / certificate.divisor);
                let checked = check(&case.instance(), &certificate);
                assert_eq!(
                    checked.map(|c| c.budget()).ok(),
                    Some(budget),
                    "trial {trial}"
                );
            }
        }
    }
    assert!(saturated > 0);
}

/// The refusal of `certificate` with its witness replaced: `Canonical` when
/// the new witness is feasible and attains the claimed score and load,
/// otherwise `Witness`.
fn witness_reason(case: &Case, certificate: &Certificate) -> Error {
    let instance = case.instance();
    let (mut score, mut load) = (vec![0i64; case.priority as usize], 0u64);
    for (j, &choice) in certificate.witness.iter().enumerate() {
        let options = instance.options(j);
        if choice == NONE {
            continue;
        }
        if choice as usize >= options.len() {
            return Error::Witness;
        }
        let o = options.start + choice as usize;
        score
            .iter_mut()
            .zip(instance.score(o))
            .for_each(|(s, add)| *s += add);
        load += u64::from(case.loads[o]);
    }
    if score == certificate.score && load == certificate.load && load <= certificate.budget.into() {
        Error::Canonical
    } else {
        Error::Witness
    }
}

/// Copies of `certificate` with one header field, claim field, layer count,
/// identity byte or witness entry changed, each with its refusal. Divisor 1
/// with the full top capacity is assumed, so any other divisor or a larger
/// top exceeds the budget's capacity, and a smaller top falls below layer 0's
/// last breakpoint.
fn changed_fields(case: &Case, certificate: &Certificate) -> Vec<(Certificate, Error)> {
    assert_eq!(certificate.divisor, 1);
    assert_eq!(certificate.top, certificate.budget);
    let mut changed = vec![];
    let mut push = |edit: &dyn Fn(&mut Certificate), reason: Error| {
        let mut copy = certificate.clone();
        edit(&mut copy);
        assert_ne!(&copy, certificate);
        changed.push((copy, reason));
    };
    for delta in [1u32, 2, u32::MAX] {
        push(
            &|c| c.version = c.version.wrapping_add(delta),
            Error::Structure,
        );
        push(
            &|c| c.reserved = c.reserved.wrapping_add(delta),
            Error::Structure,
        );
        push(
            &|c| c.priority = c.priority.wrapping_add(delta),
            Error::Structure,
        );
        push(
            &|c| c.families = c.families.wrapping_add(delta),
            Error::Structure,
        );
        // A lower budget leaves the top above its capacity.
        let budget = if delta == u32::MAX {
            Error::Structure
        } else {
            Error::Binding
        };
        push(&|c| c.budget = c.budget.wrapping_add(delta), budget);
        push(
            &|c| c.divisor = c.divisor.wrapping_add(delta),
            Error::Structure,
        );
        push(&|c| c.top = c.top.wrapping_add(delta), Error::Structure);
        push(
            &|c| c.breakpoints = c.breakpoints.wrapping_add(delta),
            Error::Structure,
        );
        push(
            &|c| c.load = c.load.wrapping_add(u64::from(delta)),
            Error::Witness,
        );
        for i in 0..certificate.score.len() {
            let edit =
                |c: &mut Certificate| c.score[i] = c.score[i].wrapping_add(i64::from(delta as i32));
            push(&edit, Error::Witness);
        }
        for i in 0..certificate.layers.len() {
            push(
                &|c| c.layers[i] = c.layers[i].wrapping_add(delta),
                Error::Structure,
            );
        }
    }
    for byte in 0..32 {
        push(&|c| c.source_id[byte] ^= 1, Error::Binding);
    }
    for (j, &entry) in certificate.witness.iter().enumerate() {
        for other in [0, 1, 2, 3, NONE] {
            if other != entry {
                let mut copy = certificate.clone();
                copy.witness[j] = other;
                push(&|c| c.witness[j] = other, witness_reason(case, &copy));
            }
        }
    }
    changed
}

/// The refusal of `certificate` with value word `word` lowered by one, for an
/// exact certificate: `Structure` when the breakpoint no longer exceeds its
/// predecessor in the same layer, otherwise `Bound`.
fn lowered_reason(certificate: &Certificate, word: usize) -> Error {
    let width = certificate.priority as usize + 1;
    let point = word / width;
    let first = certificate
        .layers
        .iter()
        .scan(0, |start, &count| {
            *start += count as usize;
            Some(*start - count as usize)
        })
        .any(|start| start == point);
    let mut row = certificate.values[point * width..(point + 1) * width].to_vec();
    row[word % width] -= 1;
    if !first && row[..] <= certificate.values[(point - 1) * width..point * width] {
        Error::Structure
    } else {
        Error::Bound
    }
}

#[test]
fn a_certificate_with_any_changed_field_is_refused() {
    let six = Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]]);
    // Divisor 1 with the full top capacity leaves no other valid divisor or
    // top for these certificates, so every changed field breaks the proof.
    for (case, budget) in [(example_one(), 7), (example_one(), 5), (six, 2)] {
        let certificate = exact(&case, budget, Top::UnitDivisor);
        check(&case.instance(), &certificate).unwrap();
        for (changed, reason) in changed_fields(&case, &certificate) {
            assert_eq!(
                check(&case.instance(), &changed).err(),
                Some(reason),
                "{changed:?}"
            );
        }
        // Every bound word lowered by one breaks an inequality or the
        // breakpoint structure, because every emitted bound is exact.
        for word in 0..certificate.values.len() {
            let mut lowered = certificate.clone();
            lowered.values[word] -= 1;
            let reason = lowered_reason(&certificate, word);
            assert_eq!(
                check(&case.instance(), &lowered).err(),
                Some(reason),
                "word {word}"
            );
        }
    }
}

#[test]
fn refuses_the_spec_mutations_with_their_reasons() {
    let one = example_one();
    let certificate = exact(&one, 7, Top::Full);
    let refused = |edit: &dyn Fn(&mut Certificate), case: &Case, reason: Error| {
        let mut copy = certificate.clone();
        edit(&mut copy);
        assert_eq!(check(&case.instance(), &copy).err(), Some(reason));
    };
    // Layer 0 has seven breakpoints; layer 1's third is capacity 4 with score
    // 7, family 1's option alone. Lowering it breaks that option's inequality.
    assert_eq!((certificate.times[9], certificate.values[18]), (4, 7));
    refused(&|c| c.values[18] -= 1, &one, Error::Bound);
    refused(&|c| c.score[0] += 1, &one, Error::Witness);
    refused(&|c| c.load += 1, &one, Error::Witness);
    refused(&|c| c.witness[0] = 1, &one, Error::Witness);
    refused(&|c| c.witness[1] = 4, &one, Error::Witness);
    refused(&|c| c.budget += 1, &one, Error::Binding);
    let other = Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[4])]]);
    refused(&|_| {}, &other, Error::Binding);
    refused(&|c| c.version = 2, &one, Error::Structure);
    refused(&|c| c.reserved = 1, &one, Error::Structure);
    // A divisor that does not divide the feasible load 9.
    let four = Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]);
    let mut wrong = exact(&four, 20, Top::Full);
    wrong.divisor = 2;
    assert_eq!(check(&four.instance(), &wrong).err(), Some(Error::Divisor));
    // Two selections of example 4 reach score 13 at load 15; the later one is
    // not canonical.
    let mut later = exact(&four, 20, Top::Full);
    later.witness = vec![0, 0, NONE];
    assert_eq!(
        check(&four.instance(), &later).err(),
        Some(Error::Canonical)
    );
    // Truncated or extended arrays.
    for edit in [
        |c: &mut Certificate| {
            c.values.pop();
        },
        |c: &mut Certificate| c.values.push(0),
        |c: &mut Certificate| {
            c.times.pop();
        },
        |c: &mut Certificate| c.times.push(8),
        |c: &mut Certificate| {
            c.witness.pop();
        },
        |c: &mut Certificate| c.witness.push(NONE),
        |c: &mut Certificate| {
            c.score.pop();
        },
        |c: &mut Certificate| c.score.push(0),
        |c: &mut Certificate| {
            c.layers.pop();
        },
        |c: &mut Certificate| c.layers.push(1),
    ] {
        refused(&edit, &one, Error::Structure);
    }
}

#[test]
fn check_itself_refuses_malformed_breakpoints() {
    let one = example_one();
    let certificate = exact(&one, 7, Top::Full);
    // Layer 3 is the single breakpoint (0, [0, 0]); layer 2 is (0, 0) then
    // (2, 3) with value words [3, -2].
    let last = certificate.breakpoints as usize - 1;
    let layer_two = last - 2;
    let malformed: [&dyn Fn(&mut Certificate); 7] = [
        // First capacity not zero.
        &|c| c.times[last] = 1,
        // Capacities not strictly increasing.
        &|c| c.times[layer_two + 1] = 0,
        // A capacity above the top.
        &|c| {
            c.times[layer_two + 1] = 8;
        },
        // Equal consecutive values.
        &|c| {
            c.values[(layer_two + 1) * 2] = 0;
            c.values[(layer_two + 1) * 2 + 1] = 0;
        },
        // A layer with no breakpoint, the counts still summing.
        &|c| {
            c.layers[3] = 0;
            c.layers[2] += 1;
        },
        // A divisor of zero.
        &|c| c.divisor = 0,
        // A top above the budget's capacity.
        &|c| c.top = 8,
    ];
    for edit in malformed {
        let mut copy = certificate.clone();
        edit(&mut copy);
        assert_eq!(check(&one.instance(), &copy).err(), Some(Error::Structure));
    }
}

#[test]
fn looser_valid_bounds_are_accepted() {
    let one = example_one();
    let mut certificate = exact(&one, 7, Top::Full);
    // Layer 0's value at capacity 5 is 8; 9 is still below 10 at capacity 6
    // and no inequality bounds layer 0 from above.
    let at = certificate.times[..certificate.layers[0] as usize]
        .iter()
        .position(|&t| t == 5)
        .unwrap();
    assert_eq!(certificate.values[at * 2], 8);
    certificate.values[at * 2] = 9;
    let checked = check(&one.instance(), &certificate).unwrap();
    assert_eq!((checked.score(), checked.load()), (&[12][..], 7));
    // Any common divisor is valid, as is a top capacity below the full one
    // once the table is saturated.
    let four = Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]);
    let unit = exact(&four, 20, Top::UnitDivisor);
    assert_eq!((unit.divisor, unit.top), (1, 20));
    check(&four.instance(), &unit).unwrap();
    // Example 6's loads are 2, 2 and 0. Its certificate with divisor 2 and
    // top capacity 1 stays a valid proof when the divisor becomes 1: capacity
    // 2 is then past the top, where every layer keeps its value at the top.
    let six = Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]]);
    let mut changed = exact(&six, 2, Top::Full);
    assert_eq!((changed.divisor, changed.top), (2, 1));
    changed.divisor = 1;
    let checked = check(&six.instance(), &changed).unwrap();
    assert_eq!(
        (checked.score(), checked.witness()),
        (&[3, 3][..], &[1, 0][..])
    );
}

#[test]
fn a_huge_top_capacity_is_checked_on_breakpoints_without_allocating() {
    let one = example_one();
    let budget = u32::MAX;
    let mut certificate = exact(&one, budget, Top::Saturated);
    assert_eq!(certificate.top, 10);
    // The exact table is constant past capacity 10, so the same breakpoints
    // prove the claim at the full capacity of four billion.
    certificate.top = budget;
    let mut lowered = certificate.clone();
    lowered.values[0] -= 1;
    let mut overcounted = certificate.clone();
    overcounted.layers[0] = u32::MAX;
    let instance = one.instance();
    let (_, events) = test_alloc::measure_current_thread_allocations(|| {
        let guard = test_alloc::HotLoopAllocationGuard::enter();
        let checked = verifier::check(&instance, &certificate).unwrap();
        assert_eq!(
            (checked.score(), checked.load(), checked.witness()),
            (&[16][..], 10, &[1, 0, 0][..])
        );
        assert_eq!(
            verifier::check(&instance, &lowered).err(),
            Some(Error::Bound)
        );
        assert_eq!(
            verifier::check(&instance, &overcounted).err(),
            Some(Error::Structure)
        );
        drop(guard);
    });
    assert_eq!(events, test_alloc::AllocationEvents::default());
}

#[test]
fn checking_allocates_nothing() {
    let one = example_one();
    let six = Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]]);
    let accepted = [
        (one.instance(), exact(&one, 7, Top::Full)),
        (one.instance(), exact(&one, 30, Top::Saturated)),
        (six.instance(), exact(&six, 2, Top::Full)),
    ];
    let mut refused = exact(&one, 7, Top::Full);
    refused.witness = vec![NONE, 0, 0];
    let (_, events) = test_alloc::measure_current_thread_allocations(|| {
        let guard = test_alloc::HotLoopAllocationGuard::enter();
        for _ in 0..100 {
            for (instance, certificate) in &accepted {
                assert!(verifier::check(instance, certificate).is_ok());
            }
            assert_eq!(
                verifier::check(&accepted[0].0, &refused).err(),
                Some(Error::Witness)
            );
        }
        drop(guard);
    });
    assert_eq!(events, test_alloc::AllocationEvents::default());
}

#[test]
fn bounds_past_a_small_top_capacity_are_tested() {
    // One option of load 2 and score 5 fits budget 4. A certificate that stops
    // at capacity 0 claims score 0; its layers, extended past the top, cannot
    // cover the option.
    let case = Case::singles(1, &[(2, &[5])]);
    let certificate = Certificate {
        source_id: case.instance().source_identity(4),
        version: VERSION,
        priority: 1,
        families: 1,
        budget: 4,
        divisor: 2,
        top: 0,
        load: 0,
        breakpoints: 2,
        reserved: 0,
        score: vec![0],
        witness: vec![NONE],
        layers: vec![1, 1],
        times: vec![0, 0],
        values: vec![0, 0, 0, 0],
    };
    assert_eq!(
        check(&case.instance(), &certificate).err(),
        Some(Error::Bound)
    );
    let exact = exact(&case, 4, Top::Saturated);
    assert_eq!((exact.top, exact.score.as_slice()), (1, &[5][..]));
    check(&case.instance(), &exact).unwrap();
}

/// A certificate for the two families (load 2, score 10) and (load 1, score
/// 1) at budget 3 whose bounds stop at top capacity 2 and claim score 10.
fn short_top() -> (Case, Certificate) {
    let case = Case::singles(1, &[(2, &[10]), (1, &[1])]);
    let certificate = Certificate {
        source_id: case.instance().source_identity(3),
        version: VERSION,
        priority: 1,
        families: 2,
        budget: 3,
        divisor: 1,
        top: 2,
        load: 2,
        breakpoints: 6,
        reserved: 0,
        score: vec![10],
        witness: vec![0, NONE],
        layers: vec![3, 2, 1],
        times: vec![0, 1, 2, 0, 1, 0],
        values: vec![0, 0, 1, -1, 10, -2, 0, 0, 1, -1, 0, 0],
    };
    (case, certificate)
}

#[test]
fn a_later_breakpoint_past_the_top_capacity_is_tested() {
    // Capacity 3 is past the top: layer 0 keeps its value at capacity 2,
    // (10, -2), which must cover family 0's option plus layer 1 at capacity 1,
    // (11, -3). That test sits at layer 1's second breakpoint.
    let (case, certificate) = short_top();
    assert_eq!(
        check(&case.instance(), &certificate).err(),
        Some(Error::Bound)
    );
    let exact = exact(&case, 3, Top::Full);
    let checked = check(&case.instance(), &exact).unwrap();
    assert_eq!(
        (checked.score(), checked.witness()),
        (&[11][..], &[0, 0][..])
    );
}

#[test]
fn a_consistent_suboptimal_claim_is_refused_by_its_bounds() {
    // Example 1 at budget 7 claims score 10 with witness none, 0, 0 and its
    // layer 0 stops at capacity 6, so the witness, the claim and the bound at
    // the query capacity agree; the bound misses family 0's first option.
    let one = example_one();
    let mut certificate = exact(&one, 7, Top::Full);
    assert_eq!((certificate.layers[0], certificate.times[6]), (7, 7));
    certificate.times.remove(6);
    certificate.values.drain(12..14);
    certificate.layers[0] = 6;
    certificate.breakpoints -= 1;
    (certificate.score, certificate.load, certificate.witness) = (vec![10], 6, vec![NONE, 0, 0]);
    assert_eq!(
        check(&one.instance(), &certificate).err(),
        Some(Error::Bound)
    );
}

#[test]
fn checked_names_the_budget_it_answers() {
    // The same instance at two budgets: each certificate proves its own
    // budget's answer, and a caller asking about another budget can tell.
    let one = example_one();
    for budget in [4, 7] {
        let certificate = exact(&one, budget, Top::Full);
        assert_eq!(
            check(&one.instance(), &certificate).unwrap().budget(),
            budget
        );
    }
    let certificate = exact(&one, 4, Top::Full);
    let checked = check(&one.instance(), &certificate).unwrap();
    assert_ne!(checked.budget(), 7);
    assert!(format!("{checked:?}").contains("budget: 4"));
}
