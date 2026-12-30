//! Two-tier exact rational arithmetic (`Small(i64, u64)` fast path with
//! automatic promotion to `Big(BigInt, BigInt)` on overflow).

use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Exact rational number `num / den`. Its representation is private and
/// every constructor keeps it canonical: lowest terms, `den > 0`, and
/// `Small` whenever the value fits, so each value has one form and `Eq` and
/// `Hash` may compare forms.
#[derive(Clone, Debug)]
pub struct ExactRat(Repr);

/// The parts of an [`ExactRat`] from [`ExactRat::parts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatParts<'a> {
    Small(i64, u64),
    Big(&'a BigInt, &'a BigInt),
}

#[derive(Clone, Debug)]
enum Repr {
    Small { num: i64, den: u64 },
    Big { num: BigInt, den: BigInt },
}

/// Compare `|num|` with `m * |den|`, multiplying digit by digit from the
/// least significant end; the most significant differing digit decides.
fn cmp_magnitude_with_product(num: &BigInt, m: u64, den: &BigInt) -> Ordering {
    let (mut n, mut d) = (num.iter_u64_digits(), den.iter_u64_digits());
    let mut carry = 0u64;
    let mut ord = Ordering::Equal;
    loop {
        let (nd, dd) = (n.next(), d.next());
        if nd.is_none() && dd.is_none() {
            if carry != 0 {
                ord = Ordering::Less;
            }
            return ord;
        }
        let p = u128::from(dd.unwrap_or(0)) * u128::from(m) + u128::from(carry);
        carry = (p >> 64) as u64;
        let (nv, pv) = (nd.unwrap_or(0), p as u64);
        if nv != pv {
            ord = nv.cmp(&pv);
        }
    }
}

/// Euclid's algorithm rather than `num_integer`'s binary one: the pairs reduced
/// here typically need two or three divisions, which cost less than the binary
/// algorithm's shift-and-subtract steps.
fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// Divide `num` and `den`, neither zero and `den` positive, by their greatest
/// common divisor. A power of two in `den` needs only shifts; the integers and
/// the radix digits of long numbers have no other denominator.
fn reduce(num: &mut BigInt, den: &mut BigInt) {
    let twos = den.trailing_zeros().unwrap_or(0);
    if twos + 1 == den.bits() {
        let shared = num.trailing_zeros().unwrap_or(0).min(twos);
        if shared > 0 {
            *num >>= shared;
            *den >>= shared;
        }
        return;
    }
    let g = num.gcd(den);
    if !g.is_one() {
        *num /= &g;
        *den /= &g;
    }
}

impl ExactRat {
    pub const ZERO: Self = Self(Repr::Small { num: 0, den: 1 });
    pub const ONE: Self = Self(Repr::Small { num: 1, den: 1 });

    pub fn from_i64(n: i64) -> Self {
        Self(Repr::Small { num: n, den: 1 })
    }

    pub fn from_i128(n: i128) -> Self {
        if let Ok(v) = i64::try_from(n) {
            Self(Repr::Small { num: v, den: 1 })
        } else {
            Self(Repr::Big {
                num: BigInt::from(n),
                den: BigInt::one(),
            })
        }
    }

    pub fn from_ratio_i128(num: i128, den: i128) -> Self {
        assert!(den != 0, "ExactRat division by zero");
        let (n, d) = if den < 0 { (-num, -den) } else { (num, den) };
        if n == 0 {
            return Self::ZERO;
        }
        if let (Ok(n64), Ok(d64)) = (i64::try_from(n), u64::try_from(d)) {
            // `g` reaches 2^63 for `i64::MIN / 2^63`, which has no `i64` form,
            // so the division is done in `i128`; its quotient fits in `i64`.
            let g = gcd_u64(n64.unsigned_abs(), d64);
            if let Ok(rn) = i64::try_from(i128::from(n64) / i128::from(g)) {
                return Self(Repr::Small {
                    num: rn,
                    den: d64 / g,
                });
            }
        }
        Self::from_big(BigInt::from(n), BigInt::from(d))
    }

    pub fn from_big(mut num: BigInt, mut den: BigInt) -> Self {
        assert!(!den.is_zero(), "ExactRat division by zero");
        if num.is_zero() {
            return Self::ZERO;
        }
        if den.is_negative() {
            num = -num;
            den = -den;
        }
        reduce(&mut num, &mut den);
        if let (Some(n64), Some(d64)) = (num.to_i64(), den.to_u64()) {
            Self(Repr::Small { num: n64, den: d64 })
        } else {
            Self(Repr::Big { num, den })
        }
    }

    pub fn parse_pair(num_str: &str, den_str: &str) -> Result<Self, String> {
        let num: BigInt = num_str
            .parse()
            .map_err(|_| format!("Invalid rational numerator '{num_str}'"))?;
        let den: BigInt = den_str
            .parse()
            .map_err(|_| format!("Invalid rational denominator '{den_str}'"))?;
        if den.is_zero() || den.is_negative() {
            return Err(format!(
                "Rational denominator must be positive, got '{den_str}'"
            ));
        }
        Ok(Self::from_big(num, den))
    }

    /// The canonical numerator and denominator, borrowed without allocating:
    /// 64-bit parts whenever both fit, otherwise the big integers.
    pub fn parts(&self) -> RatParts<'_> {
        match &self.0 {
            Repr::Small { num, den } => RatParts::Small(*num, *den),
            Repr::Big { num, den } => RatParts::Big(num, den),
        }
    }

    pub fn to_string_pair(&self) -> (String, String) {
        match &self.0 {
            Repr::Small { num, den } => (num.to_string(), den.to_string()),
            Repr::Big { num, den } => (num.to_string(), den.to_string()),
        }
    }

    pub fn is_zero(&self) -> bool {
        match &self.0 {
            Repr::Small { num, .. } => *num == 0,
            Repr::Big { num, .. } => num.is_zero(),
        }
    }

    pub fn is_positive(&self) -> bool {
        match &self.0 {
            Repr::Small { num, .. } => *num > 0,
            Repr::Big { num, .. } => num.is_positive(),
        }
    }

    pub fn is_negative(&self) -> bool {
        match &self.0 {
            Repr::Small { num, .. } => *num < 0,
            Repr::Big { num, .. } => num.is_negative(),
        }
    }

    pub fn is_integer(&self) -> bool {
        match &self.0 {
            Repr::Small { den, .. } => *den == 1,
            Repr::Big { den, .. } => den.is_one(),
        }
    }

    /// The value when it is an integer that fits `i64`. Every constructor
    /// leaves values canonical, with the wide form only for values that do
    /// not fit the `i64` form, so only an `i64`-form integer can answer.
    #[inline]
    pub fn to_i64_exact(&self) -> Option<i64> {
        match self.0 {
            Repr::Small { num, den: 1 } => Some(num),
            _ => None,
        }
    }

    pub fn floor_i64(&self) -> Option<i64> {
        match &self.0 {
            Repr::Small { num, den } => {
                let n = i128::from(*num);
                let d = i128::from(*den);
                i64::try_from(n.div_euclid(d)).ok()
            }
            Repr::Big { num, den } => num.div_floor(den).to_i64(),
        }
    }

    /// The greatest integer at most the value.
    pub fn floor(&self) -> BigInt {
        match &self.0 {
            Repr::Small { num, den } => BigInt::from(i128::from(*num).div_euclid((*den).into())),
            Repr::Big { num, den } => num.div_floor(den),
        }
    }

    pub fn max_bits(&self) -> u64 {
        match &self.0 {
            Repr::Small { .. } => 64,
            Repr::Big { num, den } => num.bits().max(den.bits()),
        }
    }

    /// The bits of the wider part of a value that does not fit 64 bits.
    #[inline]
    pub(crate) fn big_bits(&self) -> Option<u64> {
        match &self.0 {
            Repr::Small { .. } => None,
            Repr::Big { .. } => Some(self.max_bits()),
        }
    }

    /// Whether the representation is canonical, as every constructor leaves
    /// it: `den > 0`, lowest terms, and `Big` only for a value that does not
    /// fit `Small`. A cold check for the verifier, which must not trust its
    /// input's invariants.
    pub fn is_canonical(&self) -> bool {
        match &self.0 {
            Repr::Small { num, den } => *den != 0 && gcd_u64(num.unsigned_abs(), *den) == 1,
            Repr::Big { num, den } => {
                den.is_positive()
                    && num.gcd(den).is_one()
                    && (num.to_i64().is_none() || den.to_u64().is_none())
            }
        }
    }

    /// Bytes of a `Big` value's digits at their length, which is their
    /// allocation for a freshly built or cloned value; zero for `Small`,
    /// which owns no heap.
    pub fn heap_bytes(&self) -> usize {
        match &self.0 {
            Repr::Small { .. } => 0,
            Repr::Big { num, den } => {
                8 * (num.bits().div_ceil(64) + den.bits().div_ceil(64)) as usize
            }
        }
    }

    /// Compare with the integer `b` without building a rational or
    /// allocating.
    pub fn cmp_int(&self, b: i64) -> Ordering {
        match &self.0 {
            Repr::Small { num, den: 1 } => num.cmp(&b),
            Repr::Small { num, den } => i128::from(*num).cmp(&(i128::from(b) * i128::from(*den))),
            Repr::Big { num, den } => match (num.sign(), b.cmp(&0)) {
                (Sign::NoSign, _) => 0.cmp(&b),
                (Sign::Minus, Ordering::Less) => {
                    cmp_magnitude_with_product(num, b.unsigned_abs(), den).reverse()
                }
                (Sign::Minus, _) => Ordering::Less,
                (Sign::Plus, Ordering::Greater) => {
                    cmp_magnitude_with_product(num, b.unsigned_abs(), den)
                }
                (Sign::Plus, _) => Ordering::Greater,
            },
        }
    }

    /// Nearest `f64`, for heuristic choices only.
    pub fn to_f64(&self) -> f64 {
        match &self.0 {
            Repr::Small { num, den } => *num as f64 / *den as f64,
            Repr::Big { num, den } => {
                num.to_f64().unwrap_or(f64::NAN) / den.to_f64().unwrap_or(f64::NAN)
            }
        }
    }

    fn as_big_pair(&self) -> (BigInt, BigInt) {
        match &self.0 {
            Repr::Small { num, den } => (BigInt::from(*num), BigInt::from(*den)),
            Repr::Big { num, den } => (num.clone(), den.clone()),
        }
    }
}

impl PartialEq for ExactRat {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Small { num: n1, den: d1 }, Repr::Small { num: n2, den: d2 }) => {
                n1 == n2 && d1 == d2
            }
            _ => {
                let (n1, d1) = self.as_big_pair();
                let (n2, d2) = other.as_big_pair();
                n1 == n2 && d1 == d2
            }
        }
    }
}

impl Eq for ExactRat {}

/// Consistent with `Eq` because the private representation is canonical:
/// each value has one form.
impl Hash for ExactRat {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match &self.0 {
            Repr::Small { num, den } => (num, den).hash(state),
            Repr::Big { num, den } => (num, den).hash(state),
        }
    }
}

impl PartialOrd for ExactRat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ExactRat {
    fn cmp(&self, other: &Self) -> Ordering {
        match (&self.0, &other.0) {
            (Repr::Small { num: n1, den: d1 }, Repr::Small { num: n2, den: d2 }) if d1 == d2 => {
                n1.cmp(n2)
            }
            (Repr::Small { num: n1, den: d1 }, Repr::Small { num: n2, den: d2 }) => {
                let lhs = i128::from(*n1) * i128::from(*d2);
                let rhs = i128::from(*n2) * i128::from(*d1);
                lhs.cmp(&rhs)
            }
            (Repr::Big { num: n1, den: d1 }, Repr::Big { num: n2, den: d2 })
                if d1.cmp(d2).is_eq() =>
            {
                n1.cmp(n2)
            }
            (Repr::Big { num, den }, Repr::Small { den: small, .. })
            | (Repr::Small { den: small, .. }, Repr::Big { num, den })
                if den.to_u64() == Some(*small) =>
            {
                // Equal denominators fit Small, so only a numerator outside
                // i64 can make the canonical representation Big.
                let order = num.sign().cmp(&num_bigint::Sign::NoSign);
                if matches!(&self.0, Repr::Small { .. }) {
                    order.reverse()
                } else {
                    order
                }
            }
            _ => {
                let (n1, d1) = self.as_big_pair();
                let (n2, d2) = other.as_big_pair();
                (n1 * d2).cmp(&(n2 * d1))
            }
        }
    }
}

impl Neg for ExactRat {
    type Output = Self;
    fn neg(self) -> Self {
        match self.0 {
            Repr::Small { num, den } => {
                if let Some(neg) = num.checked_neg() {
                    Self(Repr::Small { num: neg, den })
                } else {
                    Self(Repr::Big {
                        num: -BigInt::from(num),
                        den: BigInt::from(den),
                    })
                }
            }
            Repr::Big { num, den } => Self::from_big(-num, den),
        }
    }
}

impl Neg for &ExactRat {
    type Output = ExactRat;
    fn neg(self) -> ExactRat {
        self.clone().neg()
    }
}

impl Add for &ExactRat {
    type Output = ExactRat;
    fn add(self, rhs: &ExactRat) -> ExactRat {
        if self.is_zero() {
            return rhs.clone();
        }
        if rhs.is_zero() {
            return self.clone();
        }
        if let (Repr::Small { num: n1, den: 1 }, Repr::Small { num: n2, den: 1 }) =
            (&self.0, &rhs.0)
        {
            if let Some(num) = n1.checked_add(*n2) {
                return ExactRat(Repr::Small { num, den: 1 });
            }
        }
        if let (Repr::Small { num: n1, den: d1 }, Repr::Small { num: n2, den: d2 }) =
            (&self.0, &rhs.0)
        {
            if let (Some(a), Some(b), Some(d)) = (
                i128::from(*n1).checked_mul(i128::from(*d2)),
                i128::from(*n2).checked_mul(i128::from(*d1)),
                i128::from(*d1).checked_mul(i128::from(*d2)),
            ) {
                if let Some(num) = a.checked_add(b) {
                    return ExactRat::from_ratio_i128(num, d);
                }
            }
        }
        let (n1, d1) = self.as_big_pair();
        let (n2, d2) = rhs.as_big_pair();
        ExactRat::from_big(n1 * &d2 + n2 * &d1, d1 * d2)
    }
}

impl Sub for &ExactRat {
    type Output = ExactRat;
    fn sub(self, rhs: &ExactRat) -> ExactRat {
        if rhs.is_zero() {
            return self.clone();
        }
        self + &(-rhs)
    }
}

impl Mul for &ExactRat {
    type Output = ExactRat;
    fn mul(self, rhs: &ExactRat) -> ExactRat {
        if self.is_zero() || rhs.is_zero() {
            return ExactRat::ZERO;
        }
        if let (Repr::Small { num: n1, den: 1 }, Repr::Small { num: n2, den: 1 }) =
            (&self.0, &rhs.0)
        {
            if let Some(num) = n1.checked_mul(*n2) {
                return ExactRat(Repr::Small { num, den: 1 });
            }
        }
        if let (Repr::Small { num: n1, den: d1 }, Repr::Small { num: n2, den: d2 }) =
            (&self.0, &rhs.0)
        {
            if let (Some(num), Some(den)) = (
                i128::from(*n1).checked_mul(i128::from(*n2)),
                i128::from(*d1).checked_mul(i128::from(*d2)),
            ) {
                return ExactRat::from_ratio_i128(num, den);
            }
        }
        let (n1, d1) = self.as_big_pair();
        let (n2, d2) = rhs.as_big_pair();
        ExactRat::from_big(n1 * n2, d1 * d2)
    }
}

impl Div for &ExactRat {
    type Output = ExactRat;
    fn div(self, rhs: &ExactRat) -> ExactRat {
        assert!(!rhs.is_zero(), "ExactRat division by zero");
        if self.is_zero() {
            return ExactRat::ZERO;
        }
        if let (Repr::Small { num: n1, den: d1 }, Repr::Small { num: n2, den: d2 }) =
            (&self.0, &rhs.0)
        {
            if let (Some(num), Some(den)) = (
                i128::from(*n1).checked_mul(i128::from(*d2)),
                i128::from(*d1).checked_mul(i128::from(*n2)),
            ) {
                return ExactRat::from_ratio_i128(num, den);
            }
        }
        let (n1, d1) = self.as_big_pair();
        let (n2, d2) = rhs.as_big_pair();
        ExactRat::from_big(n1 * d2, d1 * n2)
    }
}

impl fmt::Display for ExactRat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Small { num, den } if *den == 1 => write!(f, "{num}"),
            Repr::Small { num, den } => write!(f, "{num}/{den}"),
            Repr::Big { num, den } if den.is_one() => write!(f, "{num}"),
            Repr::Big { num, den } => write!(f, "{num}/{den}"),
        }
    }
}

#[cfg(test)]
mod tests;
