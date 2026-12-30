use super::*;
use crate::contract::SplitKind;

#[test]
fn a_branch_whose_merged_coefficient_is_the_least_i64_is_refused() {
    let floor = BigInt::from(1i64 << 40);
    let units = Some(WideUnits { powers: &[1, 2] });
    let mut table = AtomTable::new();
    // floor 2^40 is 256 * 2^32: merging -256 into the power's coefficient
    // i64::MIN + 256 gives i64::MIN, which has no negation.
    let form = vec![(2, i64::MIN + 256), (3, 1)];
    assert!(branch(form, &floor, units, &mut table, 4).is_none());
    // One more is i64::MIN + 1, still past the 2^62 sum that atoms allow.
    let form = vec![(2, i64::MIN + 257), (3, 1)];
    assert!(branch(form, &floor, units, &mut table, 4).is_none());
    // A small form is written with the units: t - 256 * P <= 0 or >= 1.
    let split = branch(vec![(3, 1)], &floor, units, &mut table, 4);
    let Some(TheoryCheck::TautologyClause { split, .. }) = split else {
        panic!("a split")
    };
    assert_eq!(
        split,
        SplitKind::LinearBranch {
            terms: vec![(2, -256), (3, 1)],
            floor: 0,
        }
    );
}
