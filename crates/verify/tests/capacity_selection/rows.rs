//! Layers given one at a time, against the same layers in one certificate.
use super::*;
use ergodis_test_alloc::stop_after;
use ergodis_verify::capacity_selection::{comparisons, Claim, RowCheck};
use std::panic::{catch_unwind, AssertUnwindSafe};

type Row<'a> = (&'a [u32], &'a [i64]);

fn claim(certificate: &Certificate) -> Claim<'_> {
    Claim {
        budget: certificate.budget,
        score: &certificate.score,
        load: certificate.load,
        witness: &certificate.witness,
    }
}

/// The layers of `certificate`, last to first, when its counts divide it.
fn rows(certificate: &Certificate) -> Option<Vec<Row<'_>>> {
    let width = certificate.values.len() / certificate.times.len().max(1);
    let (mut times, mut values) = (&certificate.times[..], &certificate.values[..]);
    let mut rows = vec![];
    for &count in &certificate.layers {
        let row = (
            times.split_off(..count as usize)?,
            values.split_off(..count as usize * width)?,
        );
        rows.push(row);
    }
    rows.reverse();
    (times.is_empty() && values.is_empty()).then_some(rows)
}

/// The verdict on `claims` after `rows`, with the certificate's scale.
fn by_rows<'a>(
    instance: &'a Instance<'a>,
    certificate: &Certificate,
    claims: &[Claim<'a>],
    rows: &[Row],
) -> Result<Vec<Checked<'a>>, Error> {
    let c = certificate;
    let mut check = RowCheck::new(instance, c.budget, c.divisor, c.top, claims)?;
    rows.iter()
        .try_for_each(|(times, values)| check.layer(times, values, |_| true))?;
    check.finish()
}

fn fields<'a>(checked: &Checked<'a>) -> (u32, &'a [i64], u64, &'a [u32]) {
    let (score, witness) = (checked.score(), checked.witness());
    (checked.budget(), score, checked.load(), witness)
}

/// Assert that `certificate`'s layers and answer, given to a `RowCheck`, get
/// the verdict `found` of the whole certificate. Fields that only a certificate
/// has, such as its identity, are left to the certificate's own test.
pub fn assert_same_verdict(
    instance: &Instance,
    certificate: &Certificate,
    found: &Result<Checked, Error>,
) {
    let c = certificate;
    if c.version != VERSION
        || c.reserved != 0
        || c.priority != instance.priority()
        || c.families as usize != instance.families()
        || c.breakpoints as usize != c.times.len()
        || c.source_id != instance.source_identity(c.budget)
    {
        return;
    }
    let verdict = match rows(c) {
        Some(rows) => by_rows(instance, c, &[claim(c)], &rows),
        None => Err(Error::Structure),
    };
    match (&verdict, found) {
        (Ok(rows), Ok(found)) => {
            assert_eq!(rows.iter().map(fields).collect::<Vec<_>>(), [fields(found)]);
        }
        (rows, found) => assert_eq!(rows.as_ref().err(), found.as_ref().err(), "{c:?}"),
    }
}

#[test]
fn missing_extra_and_misplaced_layers_are_refused() {
    let one = example_one();
    let (instance, certificate) = (one.instance(), exact(&one, 7, Top::Full));
    let rows = rows(&certificate).unwrap();
    let verdict = |rows: &[Row]| {
        let found = by_rows(&instance, &certificate, &[claim(&certificate)], rows);
        found.err()
    };
    assert_eq!(verdict(&rows), None);
    // Without the last calls, the count is short.
    for given in 0..rows.len() {
        assert_eq!(verdict(&rows[..given]), Some(Error::Structure));
    }
    for at in 0..rows.len() {
        // Every family has an option, so no layer covers itself, and none
        // covers the one two after it.
        let mut repeated = rows.clone();
        repeated.insert(at, rows[at]);
        let mut missing = rows.clone();
        missing.remove(at);
        let mut swapped = rows.clone();
        swapped.swap(at, (at + 1) % rows.len());
        for changed in [repeated, missing, swapped] {
            let found = verdict(&changed);
            assert!(
                matches!(found, Some(Error::Bound | Error::Structure)),
                "{at}: {found:?}"
            );
        }
    }
    let mut extra = rows.clone();
    extra.push(rows[3]);
    assert_eq!(verdict(&extra), Some(Error::Structure));
}

#[test]
fn a_layer_may_stand_for_an_empty_family_but_counts_for_one() {
    // The empty family's layer equals the one after it. Given twice the layer
    // proves both; a third time is one layer too many.
    let case = Case::new(1, &[&[], &[(1, &[4])]]);
    let (instance, certificate) = (case.instance(), exact(&case, 1, Top::Full));
    let rows = rows(&certificate).unwrap();
    assert_eq!(rows[1], rows[2]);
    let claims = [claim(&certificate)];
    let verdict = |rows: &[Row]| by_rows(&instance, &certificate, &claims, rows).err();
    assert_eq!(verdict(&[rows[0], rows[1], rows[1]]), None);
    let found = verdict(&[rows[0], rows[1], rows[1], rows[1]]);
    assert_eq!(found, Some(Error::Structure));
    assert_eq!(verdict(&[rows[0], rows[1]]), Some(Error::Structure));
}

#[test]
fn a_layer_changed_after_delivery_has_no_effect() {
    // One option of load 1 and score 4 in each of two families. The maker
    // gives the true layer 1, lowers its own copy, and goes on from there: its
    // layer 0 misses the second option, and the claim without that option is
    // refused, because the check compares with what was given.
    let case = Case::singles(1, &[(1, &[4]), (1, &[4])]);
    let instance = case.instance();
    let claim = Claim {
        budget: 2,
        score: &[4],
        load: 1,
        witness: &[0, NONE],
    };
    let mut check = RowCheck::new(&instance, 2, 1, 2, &[claim]).unwrap();
    check.layer(&[0], &[0, 0], |_| true).unwrap();
    let (mut times, mut values) = (vec![0, 1], vec![0, 0, 4, -1]);
    check.layer(&times, &values, |_| true).unwrap();
    times.truncate(1);
    values.truncate(2);
    let lowered = check.layer(&[0, 1], &[0, 0, 4, -1], |_| true);
    assert_eq!(lowered, Err(Error::Bound));
    // The lowered layer first would itself have been refused.
    let mut check = RowCheck::new(&instance, 2, 1, 2, &[claim]).unwrap();
    check.layer(&[0], &[0, 0], |_| true).unwrap();
    assert_eq!(check.layer(&times, &values, |_| true), Err(Error::Bound));
}

#[test]
fn a_refused_layer_leaves_the_check_as_it_was() {
    let one = example_one();
    let (instance, certificate) = (one.instance(), exact(&one, 7, Top::Full));
    let c = &certificate;
    let mut check = RowCheck::new(&instance, 7, c.divisor, c.top, &[claim(c)]).unwrap();
    for (times, values) in rows(c).unwrap() {
        let mut lowered = values.to_vec();
        lowered[0] -= 1;
        assert_eq!(check.layer(times, &lowered, |_| true), Err(Error::Bound));
        for (times, values) in [
            (&[][..], &[][..]),
            (times, &values[1..]),
            (&[8], &[0, 0]),
            (&[0, 8], &[0, 0, 99, 0]),
        ] {
            assert_eq!(check.layer(times, values, |_| true), Err(Error::Structure));
        }
        check.layer(times, values, |_| true).unwrap();
    }
    assert_eq!(check.layer(&[0], &[99, 0], |_| true), Err(Error::Structure));
    let checked = check.finish().unwrap();
    assert_eq!(fields(&checked[0]), (7, &[12][..], 7, &[0, 0, NONE][..]));
}

#[test]
fn a_wrong_scale_or_claim_is_refused_before_any_layer() {
    let four = Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]);
    let instance = four.instance();
    let claim = |budget, load| Claim {
        budget,
        score: &[13],
        load,
        witness: &[NONE, NONE, 0],
    };
    let start = |budget, divisor, top, claims: &[Claim<'static>]| {
        RowCheck::new(&instance, budget, divisor, top, claims).err()
    };
    assert_eq!(start(20, 3, 6, &[claim(20, 15), claim(15, 15)]), None);
    assert_eq!(start(20, 0, 0, &[]), Some(Error::Structure));
    assert_eq!(start(20, 3, 7, &[]), Some(Error::Structure));
    assert_eq!(start(20, 2, 6, &[]), Some(Error::Divisor));
    let above = [claim(20, 15), claim(21, 15)];
    assert_eq!(start(20, 3, 6, &above), Some(Error::Binding));
    // The second claim's load is wrong, or passes its own budget.
    for wrong in [claim(20, 14), claim(14, 15)] {
        let claims = [claim(20, 15), wrong];
        assert_eq!(start(20, 3, 6, &claims), Some(Error::Witness));
    }
}

#[test]
fn a_top_below_the_claims_load_and_capacity_is_accepted() {
    // One option of load 2 and score 5 at budget 4, in units of 1. Layer 0
    // claims the option's value from capacity 0, so the top is 0, although the
    // claim's load is 2 and 2 units are left after it. No claim passes that
    // leaves the option out.
    let case = Case::singles(1, &[(2, &[5])]);
    let instance = case.instance();
    let certificate = Certificate {
        top: 0,
        layers: vec![1, 1],
        times: vec![0, 0],
        values: vec![5, -2, 0, 0],
        breakpoints: 2,
        ..exact(&case, 4, Top::UnitDivisor)
    };
    let checked = check(&instance, &certificate).unwrap();
    assert_eq!(fields(&checked), (4, &[5][..], 2, &[0][..]));
    let without = Certificate {
        score: vec![0],
        load: 0,
        witness: vec![NONE],
        ..certificate
    };
    assert_eq!(check(&instance, &without).err(), Some(Error::Witness));
}

#[test]
fn accepting_layers_allocates_nothing() {
    let one = example_one();
    let (instance, certificate) = (one.instance(), exact(&one, 7, Top::Full));
    let c = &certificate;
    let rows = rows(c).unwrap();
    let mut check = RowCheck::new(&instance, 7, c.divisor, c.top, &[claim(c); 3]).unwrap();
    let (_, events) = test_alloc::measure_current_thread_allocations(|| {
        for &(times, values) in &rows {
            check.layer(times, values, |_| true).unwrap();
        }
    });
    assert_eq!(events, test_alloc::AllocationEvents::default());
    assert_eq!(check.finish().unwrap().len(), 3);
}

#[test]
fn comparisons_count_the_choices_that_fit() {
    // Example 1 has three families and options of loads 3, 4, 4 and 2: at
    // budget 3 two options fit, at budget 7 all four.
    let one = example_one();
    let instance = one.instance();
    assert_eq!(comparisons(&instance, 3, 10, 2), (3 + 2) * 12);
    assert_eq!(
        comparisons(&instance, 7, 1 << 32, 1),
        (3 + 4) * ((1 << 32) + 1)
    );
}

#[test]
fn a_check_stopped_at_any_question_accepts_nothing_more_even_by_a_panic() {
    // Claims at three budgets, so that a stop can fall between two of them.
    let one = example_one();
    let (instance, certificate) = (one.instance(), exact(&one, 7, Top::Full));
    let c = &certificate;
    let claim = |budget, score: &'static [i64], load, witness: &'static [u32]| Claim {
        budget,
        score,
        load,
        witness,
    };
    let claims = [
        claim(7, &[12], 7, &[0, 0, NONE]),
        claim(5, &[8], 5, &[0, NONE, 0]),
        claim(3, &[5], 3, &[0, NONE, NONE]),
    ];
    let rows = rows(c).unwrap();
    // Each question is answered with a no, and with a panic that is caught.
    let mut stops = 0;
    for panics in [false, true].into_iter().cycle() {
        let mut check = RowCheck::new(&instance, 7, c.divisor, c.top, &claims).unwrap();
        let mut proceed = stop_after(stops);
        let mut proceed = |work| {
            let go_on = proceed(work);
            assert!(go_on || !panics, "a panic for the test");
            go_on
        };
        let stopped = rows.iter().position(|(times, values)| {
            let mut layer = || check.layer(times, values, &mut proceed);
            // Without `panics`, a panic is a question after a no, and fails.
            let found = match panics {
                true => catch_unwind(AssertUnwindSafe(layer)).unwrap_or(Err(Error::Stopped)),
                false => layer(),
            };
            assert!(matches!(found, Ok(()) | Err(Error::Stopped)), "{found:?}");
            found.is_err()
        });
        let Some(at) = stopped else {
            assert_eq!(check.finish().unwrap().len(), 3);
            break;
        };
        // Neither the stopped layer nor the next one is taken, and the claims
        // are not proved.
        for (times, values) in &rows[at..] {
            let found = check.layer(times, values, |_| true);
            assert_eq!(found, Err(Error::Structure));
        }
        assert_eq!(check.finish().err(), Some(Error::Structure));
        stops += usize::from(panics);
    }
    // One for each choice, no option included, and one for each option that a
    // claim chose.
    assert_eq!(stops, (3 + 4) + (2 + 2 + 1));
}

#[test]
fn a_long_layer_is_compared_in_slices() {
    // Both layers rise by 10 at each of 150000 capacities. The option costs 1
    // and is worth nothing, so it fits from capacity 1 and never helps.
    const POINTS: u32 = 150_000;
    let case = Case::singles(1, &[(1, &[0])]);
    let instance = case.instance();
    let times: Vec<_> = (0..POINTS).collect();
    let row: Vec<_> = (0..POINTS).flat_map(|t| [10 * i64::from(t), 0]).collect();
    let verdict = |here: &[i64], asked: &mut Vec<u64>| {
        let mut check = RowCheck::new(&instance, POINTS - 1, 1, POINTS - 1, &[]).unwrap();
        check.layer(&times, &row, |_| true).unwrap();
        check.layer(&times, here, |work| {
            asked.push(work);
            true
        })
    };
    let mut asked = vec![];
    assert_eq!(verdict(&row, &mut asked), Ok(()));
    // The last breakpoint does not fit with the option, but its slice counts it.
    assert_eq!(asked, [65_536, 65_536, 18_928].repeat(2));
    // One bound too low, in each slice and on both sides of the first cut.
    for at in [1, 65_535, 65_536, 100_000, 149_999] {
        let mut lowered = row.clone();
        lowered[2 * at] -= 1;
        assert_eq!(verdict(&lowered, &mut vec![]), Err(Error::Bound), "{at}");
    }
}
