use super::*;
use proptest::prelude::*;

#[test]
fn packed_addition_crosses_block_boundary() {
    let left: Vec<_> = (0..50).map(|index| (index % 3) as u8).collect();
    let right: Vec<_> = (0..50).map(|index| ((2 * index + 1) % 3) as u8).collect();
    let expected: Vec<_> = left.iter().zip(&right).map(|(x, y)| (x + y) % 3).collect();
    let mut packed = TritVec::from_digits(&left).unwrap();
    packed
        .add_assign(&TritVec::from_digits(&right).unwrap())
        .unwrap();
    assert!(packed.validate());
    assert_eq!(&*packed.digits(), &expected);
}

proptest! {
    #[test]
    fn packed_addition_matches_scalar(
        pairs in proptest::collection::vec((0u8..3, 0u8..3), 0..160)
    ) {
        let left: Vec<_> = pairs.iter().map(|pair| pair.0).collect();
        let right: Vec<_> = pairs.iter().map(|pair| pair.1).collect();
        let expected: Vec<_> = pairs.iter().map(|pair| (pair.0 + pair.1) % 3).collect();
        let mut packed = TritVec::from_digits(&left).unwrap();
        packed.add_assign(&TritVec::from_digits(&right).unwrap()).unwrap();
        prop_assert!(packed.validate());
        prop_assert_eq!(&*packed.digits(), &expected);
    }
}
