//! Integer splits beyond [`MAX_BOUND_ABS`] on the wide route.

use super::tableau::{Split, Tableau};
use super::{linear_branch, TheoryCheck, PLAIN_SPLITS};
use crate::cnf::AtomTable;
use crate::contract::{
    canonicalize_linear, negate_atom, validate_atom, Atom, UnknownReason, MAX_BOUND_ABS,
};
use num_bigint::BigInt;
use num_traits::ToPrimitive;

/// The terms a wide check fixes to 1, 2^32, 2^64 and so on, two or more,
/// with which a bound beyond [`MAX_BOUND_ABS`] is written as a linear form
/// whose bound is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WideUnits<'a> {
    pub(crate) powers: &'a [u32],
}

/// Splits on one term with a value of parts beyond 64 bits, after which its
/// check stops unless the term's row gives a split.
const BIG_SPLITS: u32 = 16;

/// Why a check stops at [`BIG_SPLITS`]: a fixed capacity of the search.
pub(super) const SPLIT_CAP_REASON: UnknownReason = UnknownReason::Capacity;

/// Splits on one term, of any size, after which one beyond 64 bits ends its
/// check. Splits on terms that move each other can go on without end, further
/// out each time; a check that ends needs a few.
const FAR_SPLITS: u32 = 4;

/// The split `t <= floor` or `t >= floor + 1` for the floor of the value of
/// term `t`, at or beyond [`MAX_BOUND_ABS`], written as [`branch`] writes it.
/// `splits` counts the splits of the term, this one too. The search stops with
/// [`UnknownReason::IntegerRange`] when the units do not reach the floor, and
/// past [`FAR_SPLITS`] when the floor does not fit `i64`.
#[cold]
pub(super) fn split(
    t: u32,
    splits: u32,
    theory: &Tableau,
    units: Option<WideUnits<'_>>,
    table: &mut AtomTable,
    n_terms: usize,
) -> TheoryCheck {
    let floor = theory.value(t).floor();
    let often = splits > FAR_SPLITS && floor.to_i64().is_none();
    let split = match often {
        true => None,
        false => branch(vec![(t, 1)], &floor, units, table, n_terms),
    };
    split.unwrap_or(TheoryCheck::Stopped(UnknownReason::IntegerRange))
}

/// The split of a fractional value of term `t` whose parts do not fit
/// `i64` and whose `floor` is within [`MAX_BOUND_ABS`], after `splits`
/// earlier splits of the term; `None` leaves it to the plain split, which
/// such a value needs no wide arithmetic for. Past [`PLAIN_SPLITS`] it
/// branches on the term's row, written with the units when the row's floor
/// is beyond the bound; past [`BIG_SPLITS`] without a row split the search
/// stops with [`SPLIT_CAP_REASON`]. A split counts in `splits`.
#[cold]
pub(super) fn big_fraction(
    t: u32,
    splits: &mut u32,
    theory: &Tableau,
    units: Option<WideUnits<'_>>,
    table: &mut AtomTable,
    n_terms: usize,
) -> Option<TheoryCheck> {
    let count = *splits + 1;
    let row = (count > PLAIN_SPLITS)
        .then(|| theory.row_direction(t))
        .flatten()
        .and_then(|(terms, floor)| branch(terms, &floor.into(), units, table, n_terms));
    let check = match row {
        Some(split) => split,
        None if count > BIG_SPLITS => return Some(TheoryCheck::Stopped(SPLIT_CAP_REASON)),
        None => return None,
    };
    *splits = count;
    Some(check)
}

/// [`bounded_split`] as a clause of `table`.
fn branch(
    form: Vec<(u32, i64)>,
    floor: &BigInt,
    units: Option<WideUnits<'_>>,
    table: &mut AtomTable,
    n_terms: usize,
) -> Option<TheoryCheck> {
    let (terms, floor) = bounded_split(form, floor, units, n_terms as u32)?;
    linear_branch(table, n_terms as u32, terms, floor)
}

/// The split `form <= floor` or `form >= floor + 1`. A `floor` whose
/// split leaves [`MAX_BOUND_ABS`] is written as `form - sum d_i * powers[i] <= 0`
/// or `>= 1`, with `floor = sum d_i * 2^(32 i)` and every `d_i` but the last
/// in `0..2^32`. Either disjunction holds for any integers, so the
/// certificate needs no value of the powers; their definitions make it the
/// split on `form`. `None` when the atoms are not valid over `n_terms` terms,
/// a wide `floor` has no units, or its last digit does not fit.
pub(super) fn bounded_split(
    mut form: Vec<(u32, i64)>,
    floor: &BigInt,
    units: Option<WideUnits<'_>>,
    n_terms: u32,
) -> Option<Split> {
    // Both `floor` and `-(floor + 1)` must be within the bound.
    let narrow = floor
        .to_i64()
        .filter(|f| (-MAX_BOUND_ABS..MAX_BOUND_ABS).contains(f));
    let floor = match narrow {
        Some(floor) => floor,
        None => {
            let (&last, lower) = units?.powers.split_last()?;
            let mut rest = floor.clone();
            for &power in lower {
                let digit = &rest & BigInt::from(u32::MAX);
                form.push((power, -digit.to_i64()?));
                rest >>= 32;
            }
            form.push((last, rest.to_i64()?.checked_neg()?));
            0
        }
    };
    let le = Atom::LinearLe {
        terms: canonicalize_linear(&form)?,
        bound: floor,
    };
    // A valid atom's coefficients sum to at most 2^62, so none is
    // `i64::MIN` and its negation is exact.
    validate_atom(&le, n_terms).ok()?;
    validate_atom(&negate_atom(&le), n_terms).ok()?;
    match le {
        Atom::LinearLe { terms, bound } => Some((terms, bound)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
