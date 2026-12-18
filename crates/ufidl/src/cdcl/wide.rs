//! Integer splits beyond [`MAX_BOUND_ABS`] on the wide route.

use super::tableau::Tableau;
use super::{TheoryCheck, PLAIN_SPLITS};
use crate::cnf::AtomTable;
use crate::contract::{
    canonicalize_linear, negate_atom, validate_atom, Atom, SplitKind, UnknownReason, MAX_BOUND_ABS,
};

/// The terms a wide check fixes to 1 and to 2^32, with which a bound beyond
/// [`MAX_BOUND_ABS`] is written as a linear form whose bound is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WideUnits {
    pub(crate) unit: u32,
    pub(crate) power: u32,
}

/// Splits on one term with a value of parts beyond 64 bits, after which its
/// check stops unless the term's row gives a split.
const BIG_SPLITS: u32 = 16;

/// Why a check stops at [`BIG_SPLITS`]: a fixed capacity of the search.
pub(super) const SPLIT_CAP_REASON: UnknownReason = UnknownReason::Capacity;

/// The split `t <= floor` or `t >= floor + 1` for a `floor` at or beyond
/// [`MAX_BOUND_ABS`], written as [`branch`] writes it. Without a floor that
/// fits `i64`, or without units, the search stops with
/// [`UnknownReason::IntegerRange`].
#[cold]
pub(super) fn split(
    t: u32,
    floor: Option<i64>,
    units: Option<WideUnits>,
    table: &mut AtomTable,
    n_terms: usize,
) -> TheoryCheck {
    floor
        .and_then(|floor| branch(vec![(t, 1)], floor, units, table, n_terms))
        .unwrap_or(TheoryCheck::Stopped(UnknownReason::IntegerRange))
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
    units: Option<WideUnits>,
    table: &mut AtomTable,
    n_terms: usize,
) -> Option<TheoryCheck> {
    let count = *splits + 1;
    let row = (count > PLAIN_SPLITS)
        .then(|| theory.row_direction(t))
        .flatten()
        .and_then(|(terms, floor)| branch(terms, floor, units, table, n_terms));
    let check = match row {
        Some(split) => split,
        None if count > BIG_SPLITS => return Some(TheoryCheck::Stopped(SPLIT_CAP_REASON)),
        None => return None,
    };
    *splits = count;
    Some(check)
}

/// The split `form <= floor` or `form >= floor + 1`. A `floor` whose
/// split leaves [`MAX_BOUND_ABS`] is written as `form - d1 * power - d0 * unit <= 0` or
/// `>= 1`, with `floor = d1 * 2^32 + d0` and `0 <= d0 < 2^32`. Either
/// disjunction holds for any integers, so the certificate needs no value of
/// the units; their definitions make it the split on `form`. `None` when
/// the atoms are not valid over `n_terms` terms, or a wide `floor` has no
/// units.
fn branch(
    mut form: Vec<(u32, i64)>,
    mut floor: i64,
    units: Option<WideUnits>,
    table: &mut AtomTable,
    n_terms: usize,
) -> Option<TheoryCheck> {
    // Both `floor` and `-(floor + 1)` must be within the bound.
    if !(-MAX_BOUND_ABS..MAX_BOUND_ABS).contains(&floor) {
        let units = units?;
        let (d1, d0) = (floor.div_euclid(1 << 32), floor.rem_euclid(1 << 32));
        form.extend([(units.power, -d1), (units.unit, -d0)]);
        floor = 0;
    }
    let terms = canonicalize_linear(&form)?;
    let le = Atom::LinearLe {
        terms: terms.clone(),
        bound: floor,
    };
    // A valid atom's coefficients sum to at most 2^62, so none is
    // `i64::MIN` and its negation is exact.
    let n = n_terms as u32;
    validate_atom(&le, n).ok()?;
    let ge = negate_atom(&le);
    validate_atom(&ge, n).ok()?;
    Some(TheoryCheck::TautologyClause {
        clause: vec![table.intern(le), table.intern(ge)],
        split: SplitKind::LinearBranch { terms, floor },
    })
}

#[cfg(test)]
mod tests;
