use super::*;

#[test]
fn refused_charges_preserve_usage() {
    let mut budget = Budget::new(u64::MAX);
    budget.charge(u64::MAX - 1).unwrap();
    let refusal = budget.charge(2).unwrap_err();
    assert_eq!(refusal, Refusal::capacity(Resource::Work, u64::MAX));
    assert_eq!(refusal.to_string(), format!("Work capacity {}", u64::MAX));
    assert_eq!(budget.used(), u64::MAX - 1);
    budget.charge(1).unwrap();
    assert_eq!(budget.remaining(), 0);
    assert!(budget.charge(1).is_err());
    assert_eq!(budget.used(), u64::MAX);
}

#[test]
fn scoped_limits_restore_on_refusal_and_unwind() {
    let mut budget = Budget::new(100);
    budget.charge(10).unwrap();
    let result = budget.with_limit(12, |budget| {
        budget.charge(2)?;
        budget.charge(1)
    });
    assert!(result.is_err());
    assert_eq!((budget.limit(), budget.used()), (100, 12));
    budget.with_limit(0, |budget| {
        budget.charge(0).unwrap();
        assert_eq!(budget.used(), 12);
        assert_eq!(budget.charge(1), Err(Refusal::capacity(Resource::Work, 0)));
        assert_eq!(budget.used(), 12);
    });
    assert_eq!((budget.limit(), budget.used()), (100, 12));
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        budget.with_limit(20, |budget| {
            budget.charge(1).unwrap();
            panic!("scope unwind");
        });
    }));
    assert!(panic.is_err());
    assert_eq!((budget.limit(), budget.used()), (100, 13));
}
