//! Two-tier exact rational arithmetic (`Small(i64, u64)` fast path with
//! automatic promotion to `Big(BigInt, BigInt)` on overflow).

use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Exact rational number `num / den` kept in lowest terms with `den > 0`.
#[derive(Clone, Debug)]
pub enum ExactRat {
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

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

impl ExactRat {
    pub const ZERO: Self = Self::Small { num: 0, den: 1 };
    pub const ONE: Self = Self::Small { num: 1, den: 1 };

    pub fn from_i64(n: i64) -> Self {
        Self::Small { num: n, den: 1 }
    }

    pub fn from_i128(n: i128) -> Self {
        if let Ok(v) = i64::try_from(n) {
            Self::Small { num: v, den: 1 }
        } else {
            Self::Big {
                num: BigInt::from(n),
                den: BigInt::one(),
            }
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
                return Self::Small {
                    num: rn,
                    den: d64 / g,
                };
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
        let g = num.gcd(&den);
        if !g.is_one() {
            num /= &g;
            den /= &g;
        }
        if let (Some(n64), Some(d64)) = (num.to_i64(), den.to_u64()) {
            Self::Small { num: n64, den: d64 }
        } else {
            Self::Big { num, den }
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

    pub fn to_string_pair(&self) -> (String, String) {
        match self {
            Self::Small { num, den } => (num.to_string(), den.to_string()),
            Self::Big { num, den } => (num.to_string(), den.to_string()),
        }
    }

    pub fn is_zero(&self) -> bool {
        match self {
            Self::Small { num, .. } => *num == 0,
            Self::Big { num, .. } => num.is_zero(),
        }
    }

    pub fn is_positive(&self) -> bool {
        match self {
            Self::Small { num, .. } => *num > 0,
            Self::Big { num, .. } => num.is_positive(),
        }
    }

    pub fn is_negative(&self) -> bool {
        match self {
            Self::Small { num, .. } => *num < 0,
            Self::Big { num, .. } => num.is_negative(),
        }
    }

    pub fn is_integer(&self) -> bool {
        match self {
            Self::Small { den, .. } => *den == 1,
            Self::Big { den, .. } => den.is_one(),
        }
    }

    pub fn to_i64_exact(&self) -> Option<i64> {
        if !self.is_integer() {
            return None;
        }
        match self {
            Self::Small { num, .. } => Some(*num),
            Self::Big { num, .. } => num.to_i64(),
        }
    }

    pub fn floor_i64(&self) -> Option<i64> {
        match self {
            Self::Small { num, den } => {
                let n = i128::from(*num);
                let d = i128::from(*den);
                i64::try_from(n.div_euclid(d)).ok()
            }
            Self::Big { num, den } => num.div_floor(den).to_i64(),
        }
    }

    pub fn max_bits(&self) -> u64 {
        match self {
            Self::Small { .. } => 64,
            Self::Big { num, den } => num.bits().max(den.bits()),
        }
    }

    /// Compare with the integer `b` without building a rational or
    /// allocating.
    pub fn cmp_int(&self, b: i64) -> Ordering {
        match self {
            Self::Small { num, den: 1 } => num.cmp(&b),
            Self::Small { num, den } => i128::from(*num).cmp(&(i128::from(b) * i128::from(*den))),
            Self::Big { num, den } => match (num.sign(), b.cmp(&0)) {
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
        match self {
            Self::Small { num, den } => *num as f64 / *den as f64,
            Self::Big { num, den } => {
                num.to_f64().unwrap_or(f64::NAN) / den.to_f64().unwrap_or(f64::NAN)
            }
        }
    }

    fn as_big_pair(&self) -> (BigInt, BigInt) {
        match self {
            Self::Small { num, den } => (BigInt::from(*num), BigInt::from(*den)),
            Self::Big { num, den } => (num.clone(), den.clone()),
        }
    }
}

impl PartialEq for ExactRat {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Small { num: n1, den: d1 }, Self::Small { num: n2, den: d2 }) => {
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

impl PartialOrd for ExactRat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ExactRat {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Small { num: n1, den: d1 }, Self::Small { num: n2, den: d2 }) if d1 == d2 => {
                n1.cmp(n2)
            }
            (Self::Small { num: n1, den: d1 }, Self::Small { num: n2, den: d2 }) => {
                let lhs = i128::from(*n1) * i128::from(*d2);
                let rhs = i128::from(*n2) * i128::from(*d1);
                lhs.cmp(&rhs)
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
        match self {
            Self::Small { num, den } => {
                if let Some(neg) = num.checked_neg() {
                    Self::Small { num: neg, den }
                } else {
                    Self::Big {
                        num: -BigInt::from(num),
                        den: BigInt::from(den),
                    }
                }
            }
            Self::Big { num, den } => Self::from_big(-num, den),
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
        if let (ExactRat::Small { num: n1, den: 1 }, ExactRat::Small { num: n2, den: 1 }) =
            (self, rhs)
        {
            if let Some(num) = n1.checked_add(*n2) {
                return ExactRat::Small { num, den: 1 };
            }
        }
        if let (ExactRat::Small { num: n1, den: d1 }, ExactRat::Small { num: n2, den: d2 }) =
            (self, rhs)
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
        if let (ExactRat::Small { num: n1, den: 1 }, ExactRat::Small { num: n2, den: 1 }) =
            (self, rhs)
        {
            if let Some(num) = n1.checked_mul(*n2) {
                return ExactRat::Small { num, den: 1 };
            }
        }
        if let (ExactRat::Small { num: n1, den: d1 }, ExactRat::Small { num: n2, den: d2 }) =
            (self, rhs)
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
        if let (ExactRat::Small { num: n1, den: d1 }, ExactRat::Small { num: n2, den: d2 }) =
            (self, rhs)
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
        match self {
            Self::Small { num, den } if *den == 1 => write!(f, "{num}"),
            Self::Small { num, den } => write!(f, "{num}/{den}"),
            Self::Big { num, den } if den.is_one() => write!(f, "{num}"),
            Self::Big { num, den } => write!(f, "{num}/{den}"),
        }
    }
}

#[cfg(test)]
mod tests;
