use ergodis::{with_prime_field, FiniteField};

#[test]
fn prime_dispatch_covers_exactly_the_byte_sized_primes() {
    let mut count = 0;
    for order in 0u8..=255 {
        let actual = with_prime_field!(order, |F| Some(<F as FiniteField>::ORDER), else None);
        let prime = order >= 2 && (2..order).all(|divisor| order % divisor != 0);
        assert_eq!(actual, prime.then_some(order));
        count += usize::from(actual.is_some());
    }
    assert_eq!(count, 54);
}

#[test]
fn prime_dispatch_evaluates_the_selector_once_and_preserves_ownership() {
    let mut calls = 0;
    let owned = String::from("owned");
    let actual = with_prime_field!({ calls += 1; 17u8 }, |F| (owned, <F as FiniteField>::ORDER), else panic!("prime rejected"));
    assert_eq!(actual, (String::from("owned"), 17));
    assert_eq!(calls, 1);
}
