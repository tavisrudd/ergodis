/// Greatest common divisor of two unsigned integers.
// Not `num_integer::Integer::gcd`: plan carries no numeric-crate dependency.
pub(crate) fn gcd_u64(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}
