#[path = "support/scheduler_cardinality.rs"]
mod support;

#[test]
fn oversized_capacity_cardinalities_do_not_overflow() {
    assert_eq!(support::run(), 1);
}
