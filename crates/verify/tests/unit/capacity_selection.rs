//! The comparison of two layers, with sums in 64 and in 128 bits.
use super::*;

const HALF: i64 = 1 << 62;
/// The words on both sides of each end of the range that is added in 64 bits.
const EDGES: [i64; 4] = [HALF - 1, HALF, -HALF, -HALF - 1];

/// Whether `here` is at least the choice `value` of cost `load` on top of
/// `next`, at every whole capacity from `load` to `full`.
fn covered(
    (load, value): (u64, Words),
    full: u64,
    here: &Layer,
    next: &Layer,
) -> Result<(), Error> {
    let covered = (load..=full).all(|t| here.at(t) >= plus(next.at(t - load), value));
    covered.then_some(()).ok_or(Error::Bound)
}

#[test]
fn words_that_may_overflow_are_told_apart() {
    for (word, inside) in EDGES.into_iter().zip([true, false, true, false]) {
        for at in 0..5 {
            let mut words = [0, 1, -1, HALF - 1, -HALF];
            words[at] = word;
            assert_eq!(add_in_64_bits(&words), inside, "{word} at {at}");
        }
    }
    assert!(add_in_64_bits(&[]));
    assert!(!add_in_64_bits(&[i64::MAX]) && !add_in_64_bits(&[i64::MIN]));
}

#[test]
fn sums_at_the_edge_of_64_bits_are_compared_exactly() {
    // One option of cost 1 at budget 1, on top of a layer with one breakpoint.
    // One score of each is at an edge, and all other scores are 0, so the bound
    // at capacity 1 must be at least the sum of the two.
    let mut verdicts = [0, 0];
    for priority in 1..=4 {
        let width = priority + 1;
        for (at, option, bound) in (0..priority)
            .flat_map(|at| EDGES.map(|option| (at, option)))
            .flat_map(|(at, option)| EDGES.map(|bound| (at, option, bound)))
        {
            let mut score = vec![0; priority];
            score[at] = option;
            let instance = Instance::new(priority as u32, &[0, 1], &[1], &score).unwrap();
            let mut rest = vec![0; width];
            rest[at] = bound;
            let sum = i128::from(option) + i128::from(bound);
            let near = [sum - 1, sum, sum + 1].map(|word| i64::try_from(word).ok());
            let words = near.into_iter().flatten().chain([i64::MIN, i64::MAX]);
            for word in words {
                // Capacity 0 has the bound of the next layer itself.
                let mut values = [&rest[..], &vec![0; width]].concat();
                values[width + at] = word;
                values[2 * width - 1] = -1;
                let here = Layer {
                    times: &[0, 1],
                    values: &values,
                    width,
                };
                let next = Layer {
                    times: &[0],
                    values: &rest,
                    width,
                };
                let found = covers(&instance, 0, 1, 1, &here, &next, &mut |_| true);
                let enough = i128::from(word) >= sum;
                let expected = enough.then_some(()).ok_or(Error::Bound);
                assert_eq!(
                    found, expected,
                    "{option} + {bound} against {word} at {at} of {priority}"
                );
                verdicts[usize::from(enough)] += 1;
            }
        }
    }
    assert!(verdicts.iter().all(|&count| count > 100), "{verdicts:?}");
}

/// Both word sizes on one choice, which must agree with `covered`.
fn both<const W: usize>(
    choice: (u64, Words),
    full: u64,
    here: &Layer,
    next: &Layer,
) -> Result<(), Error> {
    let expected = covered(choice, full, here, next);
    let narrow = covers_choice::<i64, W>(choice, full, here, next, &mut |_| true);
    let wide = covers_choice::<i128, W>(choice, full, here, next, &mut |_| true);
    assert_eq!((narrow, wide), (expected, expected), "{choice:?} {full}");
    expected
}

#[test]
fn both_word_sizes_agree_on_random_and_changed_layers() {
    let mut state = 0x3c6e_f372_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    let mut verdicts = [0, 0];
    for trial in 0..3000 {
        let width = 2 + trial % 4;
        let full = random(12);
        let mut value = Words::default();
        // Words near the ends of the range in one of three trials.
        let far = if trial % 3 == 0 { HALF - 10 } else { 0 };
        for word in &mut value[..width] {
            let small = i64::from(random(7)) - 3;
            *word = if random(2) == 0 { far } else { -far } + small;
        }
        let load = random(full + 1);
        // A layer with breakpoints from 0 on, whose first words rise or stay.
        let mut next = (vec![0], vec![0; width]);
        for t in 1..=full {
            if random(3) > 0 {
                next.0.push(t);
                let last = next.1[next.1.len() - width];
                next.1.push(last + 1 + i64::from(random(3)));
                next.1.extend((1..width).map(|_| i64::from(random(7)) - 3));
            }
        }
        // The lowest layer that covers the choice, as the sums themselves, and
        // then the same with one word changed by one.
        let mut here = (vec![0], vec![i64::MIN; width]);
        for (i, &t) in next.0.iter().enumerate() {
            if t + load <= full {
                if t + load > 0 {
                    here.0.push(t + load);
                } else {
                    here.1.clear();
                }
                here.1
                    .extend((0..width).map(|r| next.1[i * width + r] + value[r]));
            }
        }
        let next = Layer {
            times: &next.0,
            values: &next.1,
            width,
        };
        for change in [0, 1, -1] {
            let mut values = here.1.clone();
            let at = random(values.len() as u32) as usize;
            values[at] = values[at].saturating_add(change);
            let here = Layer {
                times: &here.0,
                values: &values,
                width,
            };
            let (choice, full) = ((load.into(), value), full.into());
            let found = match width {
                2 => both::<2>(choice, full, &here, &next),
                3 => both::<3>(choice, full, &here, &next),
                4 => both::<4>(choice, full, &here, &next),
                _ => both::<5>(choice, full, &here, &next),
            };
            assert!(change < 0 || found.is_ok());
            verdicts[usize::from(found.is_ok())] += 1;
        }
    }
    assert!(verdicts.iter().all(|&count| count > 1000), "{verdicts:?}");
}
