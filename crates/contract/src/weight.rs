//! Scalar algebras admitted by the independent summary checker.
//!
//! Stability concerns scalars, not matrices over them. Properties describe the
//! implemented carrier; they do not certify a source interpretation or imply
//! that saturated costs distinguish expensive paths from absent paths.

mod sealed {
    pub trait Sealed {}
}

/// Uniform stability is `1 + u + ... + u^p = 1 + u + ... + u^(p+1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stability {
    Unknown,
    /// Every element stabilizes, with no declared uniform bound.
    Stable,
    Uniform(u32),
}

/// Algebraic capabilities; these are implementation declarations, not wire input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightProperties {
    pub stability: Stability,
    pub has_minus: bool,
    pub idempotent: bool,
    pub commutative_product: bool,
    /// False when finite mathematical costs can collapse into the absent value.
    pub exact_carrier: bool,
}

/// An admitted idempotent semiring with canonical encoding and comparison minus.
///
/// Implementations are sealed: a certificate cannot supply its own unchecked
/// algebra laws. New algebras require an implementation and law tests in this
/// crate. Every implementation must satisfy all of the following, and the
/// checkers are only correct because it does:
///
/// - `plus` is associative, commutative and idempotent, with `zero` its unit.
///   Idempotence is the information order `a <= v` iff `a + v = v`, which is
///   what local fixedness and the support check compare against.
/// - `times` is associative, distributes over `plus` on both sides, and has
///   `one` as its unit.
/// - Annihilation: `zero * x = x * zero = zero`. This is the law behind the
///   rule skip in `composition_graph::propagate`. When both factors of a rule
///   have zero delta, the semi-naive contribution
///   `dl * r + (l + dl) * dr` is `zero * r + (l + zero) * zero = zero`, and
///   `zero` is absorbed by the running alternative, so skipping the rule
///   computes the same round. Without annihilation the skip would drop a
///   contribution and the replay could accept a valuation below the least
///   solution.
/// - `minus(v, u)` satisfies `u + (v minus u) = u + v` and returns `zero`
///   exactly when `u + v = u`. The delta loop uses it to turn a new candidate
///   into the improvement it adds, so these two laws are what make a round of
///   semi-naive replay equal to a round of naive Kleene iteration.
/// - `decode(encode(x)) == Some(x)`, and `decode` returns `None` for every
///   wrong length and every noncanonical byte pattern.
/// - `PROPERTIES.stability` is `Stability::Uniform(0)` and
///   `PROPERTIES.idempotent` is true. Both replay loops implement the plain
///   Kleene step and cap rounds at the scalar count, which is the uniformly
///   0-stable bound specifically: `1 + u = 1` there, so a fixed point is
///   reached within one round per coordinate. A `Uniform(p)` carrier with
///   `p > 0`, or an `Unknown` one, would need a different bound and a
///   different step. `composition_graph::verify`, `support::check` and the
///   rules-crate entry points carry `const` assertions to that effect, so
///   adding such a carrier fails to compile rather than silently replaying
///   under the wrong bound.
pub trait TransitionWeight: sealed::Sealed + Copy + Eq {
    const ENCODED_BYTES: usize;
    const PROPERTIES: WeightProperties;
    fn zero() -> Self;
    fn one() -> Self;
    fn plus(self, other: Self) -> Self;
    fn times(self, other: Self) -> Self;
    fn minus(self, previous: Self) -> Self;
    /// Reject noncanonical encodings and incorrect lengths.
    fn decode(bytes: &[u8]) -> Option<Self>;
    /// Return false without writing if the output length is wrong.
    fn encode(self, out: &mut [u8]) -> bool;
}

/// Bounded nonnegative tropical weight. `u32::MAX` is infinity; multiplication
/// saturates there. Exact unbounded path meaning requires total cost < u32::MAX.
/// Since min(0, u) = 0, this scalar carrier is uniformly 0-stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct BoundedMinPlus(pub u32);

const _: () = assert!(
    std::mem::size_of::<BoundedMinPlus>() == 4 && std::mem::align_of::<BoundedMinPlus>() == 4
);

impl sealed::Sealed for BoundedMinPlus {}
impl TransitionWeight for BoundedMinPlus {
    const ENCODED_BYTES: usize = 4;
    const PROPERTIES: WeightProperties = WeightProperties {
        stability: Stability::Uniform(0),
        has_minus: true,
        idempotent: true,
        commutative_product: true,
        exact_carrier: false,
    };
    fn zero() -> Self {
        Self(u32::MAX)
    }
    fn one() -> Self {
        Self(0)
    }
    fn plus(self, other: Self) -> Self {
        Self(self.0.min(other.0))
    }
    fn times(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
    fn minus(self, previous: Self) -> Self {
        if self.0 < previous.0 {
            self
        } else {
            Self::zero()
        }
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        Some(Self(u32::from_le_bytes(bytes.try_into().ok()?)))
    }
    fn encode(self, out: &mut [u8]) -> bool {
        if out.len() != Self::ENCODED_BYTES {
            return false;
        }
        out.copy_from_slice(&self.0.to_le_bytes());
        true
    }
}

/// Boolean reachability: alternative is OR, composition is AND.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Boolean(pub bool);

const _: () = assert!(std::mem::size_of::<Boolean>() == 1 && std::mem::align_of::<Boolean>() == 1);

impl sealed::Sealed for Boolean {}
impl TransitionWeight for Boolean {
    const ENCODED_BYTES: usize = 1;
    const PROPERTIES: WeightProperties = WeightProperties {
        stability: Stability::Uniform(0),
        has_minus: true,
        idempotent: true,
        commutative_product: true,
        exact_carrier: true,
    };
    fn zero() -> Self {
        Self(false)
    }
    fn one() -> Self {
        Self(true)
    }
    fn plus(self, other: Self) -> Self {
        Self(self.0 || other.0)
    }
    fn times(self, other: Self) -> Self {
        Self(self.0 && other.0)
    }
    fn minus(self, previous: Self) -> Self {
        Self(self.0 && !previous.0)
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0] => Some(Self(false)),
            [1] => Some(Self(true)),
            _ => None,
        }
    }
    fn encode(self, out: &mut [u8]) -> bool {
        if out.len() != Self::ENCODED_BYTES {
            return false;
        }
        out[0] = u8::from(self.0);
        true
    }
}

/// Contributions with at least one new factor. The cross term occurs once,
/// in `(left + delta_left) * delta_right`; order is preserved even for a
/// noncommutative product. Inputs are old values plus their improvement deltas.
pub fn semi_naive_product<W: TransitionWeight>(
    left: W,
    right: W,
    delta_left: W,
    delta_right: W,
) -> W {
    delta_left
        .times(right)
        .plus(left.plus(delta_left).times(delta_right))
}
