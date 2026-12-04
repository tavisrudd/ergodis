//! Exact quadratic-character sums over odd prime fields.
//!
//! The residue table uses one bit per field element. Polynomial coefficients
//! are reduced once; the census loop then allocates nothing.
//!
//! ```
//! use ergodis::PrimeQuadraticCharacter;
//!
//! let character = PrimeQuadraticCharacter::new(5)?;
//! let coefficients = character.reduce_coefficients(&[1, 0, 1]); // 1 + x^2
//! let census = character.polynomial_census_reduced(&coefficients)?;
//! assert_eq!((census.positive(), census.negative(), census.zero()), (1, 2, 2));
//! assert_eq!(census.sum(), -1);
//! # Ok::<(), ergodis::CharacterSumError>(())
//! ```

use std::ops::Range;

use thiserror::Error;

use crate::prime_polynomial::{PrimePolynomialError, PrimePolynomialRecurrence};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CharacterSumError {
    #[error("modulus is not an odd prime")]
    NotOddPrime,
    #[error("census range is outside the prime field")]
    InvalidRange,
    #[error("a reduced coefficient or linear factor is outside the prime field")]
    UnreducedInput,
    #[error("character-census counts overflow u32")]
    CountOverflow,
    #[error("the zero polynomial has no squarefree degree profile")]
    ZeroPolynomial,
    #[error("character order must divide the multiplicative-group order")]
    InvalidCharacterOrder,
    #[error("multiplicative-character class is outside the character order")]
    InvalidCharacterClass,
    #[error("polynomial recurrence belongs to another prime field")]
    RecurrenceModulusMismatch,
}

/// Exact coefficients in the basis `1, zeta, ..., zeta^(order-1)`.
///
/// The coefficients deliberately remain unreduced by a cyclotomic polynomial:
/// this makes the result a nonnegative, directly replayable census witness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootOfUnityCensus {
    coefficients: Box<[u32]>,
    zero: u32,
}

impl RootOfUnityCensus {
    #[must_use]
    pub fn coefficients(&self) -> &[u32] {
        &self.coefficients
    }

    #[must_use]
    pub fn zero(&self) -> u32 {
        self.zero
    }

    #[must_use]
    pub fn total(&self) -> u64 {
        self.coefficients
            .iter()
            .map(|&count| u64::from(count))
            .sum::<u64>()
            + u64::from(self.zero)
    }
}

/// Exact cyclotomic numbers for one character order, stored row-major.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CyclotomicCensus {
    counts: Box<[u32]>,
    order: u32,
}

impl CyclotomicCensus {
    #[must_use]
    pub fn order(&self) -> u32 {
        self.order
    }

    #[must_use]
    pub fn counts(&self) -> &[u32] {
        &self.counts
    }

    #[must_use]
    pub fn count(&self, left: u32, right: u32) -> Option<u32> {
        if left >= self.order || right >= self.order {
            return None;
        }
        Some(self.counts[(left * self.order + right) as usize])
    }
}

/// A reusable exact multiplicative character of prescribed order over `F_p`.
///
/// Nonzero values store their discrete-log class modulo `order`; zero uses the
/// storage width's maximum-value sentinel. The table is compiled once, so census loops need no
/// exponentiation or hashing. Small character orders use one byte per field
/// element; larger orders widen only as required.
#[derive(Clone, Debug)]
enum CharacterClassTable {
    U8(Box<[u8]>),
    U16(Box<[u16]>),
    U32(Box<[u32]>),
}

impl CharacterClassTable {
    #[inline]
    fn get(&self, value: u32) -> Option<u32> {
        match self {
            Self::U8(classes) => Self::get_typed(classes, value, u32::from(u8::MAX)),
            Self::U16(classes) => Self::get_typed(classes, value, u32::from(u16::MAX)),
            Self::U32(classes) => Self::get_typed(classes, value, u32::MAX),
        }
    }

    #[inline]
    fn get_typed<T: Copy + Into<u32>>(classes: &[T], value: u32, sentinel: u32) -> Option<u32> {
        let class = classes[value as usize].into();
        (class != sentinel).then_some(class)
    }

    fn bytes(&self) -> usize {
        match self {
            Self::U8(classes) => std::mem::size_of_val(classes.as_ref()),
            Self::U16(classes) => std::mem::size_of_val(classes.as_ref()),
            Self::U32(classes) => std::mem::size_of_val(classes.as_ref()),
        }
    }
}

#[repr(C)]
#[derive(Clone, Debug)]
pub struct PrimeMultiplicativeCharacter {
    class_by_value: CharacterClassTable,
    modulus: u32,
    order: u32,
    generator: u32,
    _reserved: u32,
}

impl PrimeMultiplicativeCharacter {
    pub fn new(modulus: u32, order: u32) -> Result<Self, CharacterSumError> {
        if !is_odd_prime(modulus) {
            return Err(CharacterSumError::NotOddPrime);
        }
        if order == 0 || !(modulus - 1).is_multiple_of(order) {
            return Err(CharacterSumError::InvalidCharacterOrder);
        }
        let generator = primitive_root(modulus);
        let width = usize::try_from(modulus).expect("u32 modulus does not fit usize");
        let class_by_value = if order <= u32::from(u8::MAX) {
            let mut classes = vec![u8::MAX; width].into_boxed_slice();
            fill_character_classes(&mut classes, modulus, order, generator, |value| value as u8);
            CharacterClassTable::U8(classes)
        } else if order <= u32::from(u16::MAX) {
            let mut classes = vec![u16::MAX; width].into_boxed_slice();
            fill_character_classes(&mut classes, modulus, order, generator, |value| {
                value as u16
            });
            CharacterClassTable::U16(classes)
        } else {
            let mut classes = vec![u32::MAX; width].into_boxed_slice();
            fill_character_classes(&mut classes, modulus, order, generator, |value| value);
            CharacterClassTable::U32(classes)
        };
        Ok(Self {
            class_by_value,
            modulus,
            order,
            generator,
            _reserved: 0,
        })
    }

    #[must_use]
    pub fn modulus(&self) -> u32 {
        self.modulus
    }

    #[must_use]
    pub fn order(&self) -> u32 {
        self.order
    }

    #[must_use]
    pub fn generator(&self) -> u32 {
        self.generator
    }

    /// Bytes occupied by the structurally compressed character-class table.
    #[must_use]
    pub fn class_table_bytes(&self) -> usize {
        self.class_by_value.bytes()
    }

    /// Return the root-of-unity exponent, or `None` for zero.
    #[must_use]
    pub fn class_i128(&self, value: i128) -> Option<u32> {
        let reduced = value.rem_euclid(i128::from(self.modulus)) as usize;
        self.class_by_value.get(reduced as u32)
    }

    #[must_use]
    pub fn reduce_coefficients(&self, coefficients: &[i128]) -> Box<[u32]> {
        coefficients
            .iter()
            .map(|&value| value.rem_euclid(i128::from(self.modulus)) as u32)
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }

    /// Census `chi(f(x))` as exact root-of-unity coefficient counts.
    pub fn polynomial_census_reduced(
        &self,
        coefficients: &[u32],
    ) -> Result<RootOfUnityCensus, CharacterSumError> {
        self.polynomial_census_kernel_reduced::<false>(coefficients, 0)
    }

    /// Compile finite differences, then census with modular additions only.
    pub fn polynomial_census_via_recurrence_reduced(
        &self,
        coefficients: &[u32],
    ) -> Result<RootOfUnityCensus, CharacterSumError> {
        let mut recurrence = compile_recurrence(self.modulus, coefficients)?;
        let mut census = RootOfUnityCensus {
            coefficients: vec![0; self.order as usize].into_boxed_slice(),
            zero: 0,
        };
        while let Some(value) = recurrence.next_value() {
            Self::tally_class(self.class_by_value.get(value), &mut census);
        }
        Ok(census)
    }

    /// Census `chi(f(x))` only on one multiplicative coset of the input.
    pub fn polynomial_census_on_class_reduced(
        &self,
        input_class: u32,
        coefficients: &[u32],
    ) -> Result<RootOfUnityCensus, CharacterSumError> {
        if input_class >= self.order {
            return Err(CharacterSumError::InvalidCharacterClass);
        }
        self.polynomial_census_kernel_reduced::<true>(coefficients, input_class)
    }

    fn polynomial_census_kernel_reduced<const RESTRICTED: bool>(
        &self,
        coefficients: &[u32],
        input_class: u32,
    ) -> Result<RootOfUnityCensus, CharacterSumError> {
        if coefficients.iter().any(|&value| value >= self.modulus) {
            return Err(CharacterSumError::UnreducedInput);
        }
        let mut census = RootOfUnityCensus {
            coefficients: vec![0; self.order as usize].into_boxed_slice(),
            zero: 0,
        };
        match &self.class_by_value {
            CharacterClassTable::U8(classes) => self.polynomial_census_typed::<_, RESTRICTED>(
                classes,
                u32::from(u8::MAX),
                coefficients,
                input_class,
                &mut census,
            ),
            CharacterClassTable::U16(classes) => self.polynomial_census_typed::<_, RESTRICTED>(
                classes,
                u32::from(u16::MAX),
                coefficients,
                input_class,
                &mut census,
            ),
            CharacterClassTable::U32(classes) => self.polynomial_census_typed::<_, RESTRICTED>(
                classes,
                u32::MAX,
                coefficients,
                input_class,
                &mut census,
            ),
        }
        Ok(census)
    }

    #[inline(always)]
    fn polynomial_census_typed<T: Copy + Into<u32>, const RESTRICTED: bool>(
        &self,
        classes: &[T],
        sentinel: u32,
        coefficients: &[u32],
        input_class: u32,
        census: &mut RootOfUnityCensus,
    ) {
        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let modulus = u64::from(self.modulus);
        for x in 0..self.modulus {
            if RESTRICTED
                && CharacterClassTable::get_typed(classes, x, sentinel) != Some(input_class)
            {
                continue;
            }
            let mut value = 0_u64;
            for &coefficient in coefficients.iter().rev() {
                value = (value * u64::from(x) + u64::from(coefficient)) % modulus;
            }
            Self::tally_class(
                CharacterClassTable::get_typed(classes, value as u32, sentinel),
                census,
            );
        }
    }

    /// Return all cyclotomic numbers `|(C_a + 1) intersect C_b|`.
    pub fn cyclotomic_census(&self) -> Result<CyclotomicCensus, CharacterSumError> {
        let cells = self
            .order
            .checked_mul(self.order)
            .ok_or(CharacterSumError::CountOverflow)? as usize;
        let mut counts = vec![0_u32; cells].into_boxed_slice();
        for value in 1..self.modulus {
            let shifted = if value + 1 == self.modulus {
                0
            } else {
                value + 1
            };
            if shifted == 0 {
                continue;
            }
            let left = self.class_by_value.get(value).unwrap();
            let right = self.class_by_value.get(shifted).unwrap();
            counts[(left * self.order + right) as usize] += 1;
        }
        Ok(CyclotomicCensus {
            counts,
            order: self.order,
        })
    }

    /// Exact Jacobi sum `sum_x chi(x)^a chi(1-x)^b`.
    ///
    /// Every multiplicative character, including power zero, is extended by
    /// zero at the field zero. Thus the two excluded terms are retained in the
    /// witness's `zero` count.
    pub fn jacobi_census(&self, left_power: u32, right_power: u32) -> RootOfUnityCensus {
        let mut census = RootOfUnityCensus {
            coefficients: vec![0; self.order as usize].into_boxed_slice(),
            zero: 2,
        };
        let left_power = left_power % self.order;
        let right_power = right_power % self.order;
        for value in 2..self.modulus {
            let left = self.class_by_value.get(value).unwrap();
            let right = self.class_by_value.get(self.modulus - (value - 1)).unwrap();
            let exponent = ((u64::from(left) * u64::from(left_power)
                + u64::from(right) * u64::from(right_power))
                % u64::from(self.order)) as usize;
            census.coefficients[exponent] += 1;
        }
        census
    }

    #[inline]
    fn tally_class(class: Option<u32>, census: &mut RootOfUnityCensus) {
        if let Some(class) = class {
            census.coefficients[class as usize] += 1;
        } else {
            census.zero += 1;
        }
    }
}

/// Degree metadata for a nonzero polynomial over the prime field.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PolynomialDegeneracy {
    degree: u32,
    repeated_factor_degree: u32,
}

impl PolynomialDegeneracy {
    #[must_use]
    pub fn degree(self) -> u32 {
        self.degree
    }

    #[must_use]
    pub fn repeated_factor_degree(self) -> u32 {
        self.repeated_factor_degree
    }

    #[must_use]
    pub fn is_squarefree(self) -> bool {
        self.repeated_factor_degree == 0
    }
}

const _: () = assert!(
    std::mem::size_of::<PolynomialDegeneracy>() == 8
        && std::mem::align_of::<PolynomialDegeneracy>() == 4
);

/// Counts witnessing an exact quadratic-character sum.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CharacterCensus {
    positive: u32,
    negative: u32,
    zero: u32,
    _reserved: u32,
}

impl CharacterCensus {
    #[must_use]
    pub fn positive(self) -> u32 {
        self.positive
    }

    #[must_use]
    pub fn negative(self) -> u32 {
        self.negative
    }

    #[must_use]
    pub fn zero(self) -> u32 {
        self.zero
    }

    #[must_use]
    pub fn total(self) -> u32 {
        self.positive + self.negative + self.zero
    }

    #[must_use]
    pub fn sum(self) -> i64 {
        i64::from(self.positive) - i64::from(self.negative)
    }

    /// Combine disjoint range censuses without losing their witnesses.
    pub fn checked_merge(self, other: Self) -> Result<Self, CharacterSumError> {
        let positive = self
            .positive
            .checked_add(other.positive)
            .ok_or(CharacterSumError::CountOverflow)?;
        let negative = self
            .negative
            .checked_add(other.negative)
            .ok_or(CharacterSumError::CountOverflow)?;
        let zero = self
            .zero
            .checked_add(other.zero)
            .ok_or(CharacterSumError::CountOverflow)?;
        positive
            .checked_add(negative)
            .and_then(|subtotal| subtotal.checked_add(zero))
            .ok_or(CharacterSumError::CountOverflow)?;
        Ok(Self {
            positive,
            negative,
            zero,
            _reserved: 0,
        })
    }
}

const _: () = assert!(
    std::mem::size_of::<CharacterCensus>() == 16 && std::mem::align_of::<CharacterCensus>() == 4
);

/// Reusable quadratic-character lookup for one odd prime field.
#[repr(C)]
#[derive(Clone, Debug)]
pub struct PrimeQuadraticCharacter {
    square_bits: Box<[u64]>,
    modulus: u32,
    _reserved32: u32,
    _reserved64: u64,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    std::mem::size_of::<PrimeQuadraticCharacter>() == 32
        && std::mem::align_of::<PrimeQuadraticCharacter>() == 8
);

impl PrimeQuadraticCharacter {
    pub fn new(modulus: u32) -> Result<Self, CharacterSumError> {
        if !is_odd_prime(modulus) {
            return Err(CharacterSumError::NotOddPrime);
        }
        let width = usize::try_from(modulus).expect("u32 modulus does not fit usize");
        let mut square_bits = vec![0_u64; width.div_ceil(64)].into_boxed_slice();
        let modulus64 = u64::from(modulus);
        for root in 1..=modulus / 2 {
            let root64 = u64::from(root);
            let square = usize::try_from((root64 * root64) % modulus64).unwrap();
            square_bits[square / 64] |= 1_u64 << (square % 64);
        }
        Ok(Self {
            square_bits,
            modulus,
            _reserved32: 0,
            _reserved64: 0,
        })
    }

    #[must_use]
    pub fn modulus(&self) -> u32 {
        self.modulus
    }

    /// Return the Legendre character in `{-1, 0, 1}` for any integer value.
    #[must_use]
    pub fn character_i128(&self, value: i128) -> i8 {
        let reduced = value.rem_euclid(i128::from(self.modulus)) as u32;
        self.character_reduced(reduced)
    }

    /// Reduce ascending integer polynomial coefficients once, outside a census.
    #[must_use]
    pub fn reduce_coefficients(&self, coefficients: &[i128]) -> Box<[u32]> {
        coefficients
            .iter()
            .map(|&value| value.rem_euclid(i128::from(self.modulus)) as u32)
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }

    /// Census `chi(f(x))` on the entire field for ascending reduced coefficients.
    pub fn polynomial_census_reduced(
        &self,
        coefficients: &[u32],
    ) -> Result<CharacterCensus, CharacterSumError> {
        self.polynomial_census_range_reduced(0..self.modulus, coefficients)
    }

    /// Compile finite differences, then census with modular additions only.
    pub fn polynomial_census_via_recurrence_reduced(
        &self,
        coefficients: &[u32],
    ) -> Result<CharacterCensus, CharacterSumError> {
        let mut recurrence = compile_recurrence(self.modulus, coefficients)?;
        self.polynomial_census_recurrence(&mut recurrence)
    }

    /// Census a presized recurrence; rewind and evaluation allocate nothing.
    pub fn polynomial_census_recurrence(
        &self,
        recurrence: &mut PrimePolynomialRecurrence,
    ) -> Result<CharacterCensus, CharacterSumError> {
        if recurrence.modulus() != self.modulus {
            return Err(CharacterSumError::RecurrenceModulusMismatch);
        }
        recurrence.rewind();
        let mut census = CharacterCensus::default();
        while let Some(value) = recurrence.next_value() {
            self.tally_reduced(value, &mut census);
        }
        Ok(census)
    }

    /// Census `chi(f(x))` on a field subrange, suitable for parallel splitting.
    pub fn polynomial_census_range_reduced(
        &self,
        range: Range<u32>,
        coefficients: &[u32],
    ) -> Result<CharacterCensus, CharacterSumError> {
        self.validate_reduced_inputs(&range, coefficients, &[])?;
        Ok(self.polynomial_census_kernel::<false>(range, coefficients, 0, 0))
    }

    /// Census `chi((intercept + slope*x) f(x))` without materializing a product.
    pub fn linear_twist_polynomial_census_reduced(
        &self,
        range: Range<u32>,
        coefficients: &[u32],
        intercept: u32,
        slope: u32,
    ) -> Result<CharacterCensus, CharacterSumError> {
        self.validate_reduced_inputs(&range, coefficients, &[intercept, slope])?;
        Ok(self.polynomial_census_kernel::<true>(range, coefficients, intercept, slope))
    }

    /// Census the character of a product of reduced polynomials.
    ///
    /// Factors are evaluated independently and multiplied modulo the field;
    /// the product polynomial is never materialized and the census allocates
    /// nothing. An empty factor list denotes the constant polynomial one.
    pub fn product_polynomial_census_range_reduced(
        &self,
        range: Range<u32>,
        factors: &[&[u32]],
    ) -> Result<CharacterCensus, CharacterSumError> {
        self.validate_reduced_inputs(&range, &[], &[])?;
        if factors
            .iter()
            .flat_map(|factor| factor.iter())
            .any(|&value| value >= self.modulus)
        {
            return Err(CharacterSumError::UnreducedInput);
        }
        let modulus = u64::from(self.modulus);
        let mut census = CharacterCensus::default();
        for x in range {
            let x64 = u64::from(x);
            let mut product = 1_u64;
            for factor in factors {
                let mut value = 0_u64;
                for &coefficient in factor.iter().rev() {
                    value = (value * x64 + u64::from(coefficient)) % modulus;
                }
                product = product * value % modulus;
            }
            self.tally_reduced(product as u32, &mut census);
        }
        Ok(census)
    }

    /// Compute exact repeated-factor metadata via `gcd(f, f')`.
    ///
    /// This is a cold algebraic preflight and may allocate. It lets callers
    /// detect bad primes before applying a squarefree character-sum bound.
    pub fn polynomial_degeneracy_reduced(
        &self,
        coefficients: &[u32],
    ) -> Result<PolynomialDegeneracy, CharacterSumError> {
        if coefficients.iter().any(|&value| value >= self.modulus) {
            return Err(CharacterSumError::UnreducedInput);
        }
        let polynomial = trimmed(coefficients.to_vec());
        if polynomial.is_empty() {
            return Err(CharacterSumError::ZeroPolynomial);
        }
        let degree = polynomial.len() - 1;
        if degree == 0 {
            return Ok(PolynomialDegeneracy {
                degree: 0,
                repeated_factor_degree: 0,
            });
        }
        let modulus64 = u64::from(self.modulus);
        let derivative = trimmed(
            polynomial
                .iter()
                .enumerate()
                .skip(1)
                .map(|(power, &coefficient)| {
                    (u64::from(coefficient) * (power as u64 % modulus64) % modulus64) as u32
                })
                .collect(),
        );
        let repeated_factor_degree = if derivative.is_empty() {
            degree
        } else {
            polynomial_gcd_degree(polynomial, derivative, self.modulus)
        };
        Ok(PolynomialDegeneracy {
            degree: u32::try_from(degree).map_err(|_| CharacterSumError::CountOverflow)?,
            repeated_factor_degree: u32::try_from(repeated_factor_degree)
                .map_err(|_| CharacterSumError::CountOverflow)?,
        })
    }

    fn validate_reduced_inputs(
        &self,
        range: &Range<u32>,
        coefficients: &[u32],
        extra: &[u32],
    ) -> Result<(), CharacterSumError> {
        if range.start > range.end || range.end > self.modulus {
            return Err(CharacterSumError::InvalidRange);
        }
        if coefficients
            .iter()
            .chain(extra)
            .any(|&value| value >= self.modulus)
        {
            return Err(CharacterSumError::UnreducedInput);
        }
        Ok(())
    }

    fn polynomial_census_kernel<const LINEAR_TWIST: bool>(
        &self,
        range: Range<u32>,
        coefficients: &[u32],
        intercept: u32,
        slope: u32,
    ) -> CharacterCensus {
        let modulus = u64::from(self.modulus);
        let mut census = CharacterCensus::default();
        for x in range {
            let x64 = u64::from(x);
            let mut value = 0_u64;
            for &coefficient in coefficients.iter().rev() {
                value = (value * x64 + u64::from(coefficient)) % modulus;
            }
            if LINEAR_TWIST {
                let factor = (u64::from(intercept) + u64::from(slope) * x64) % modulus;
                value = value * factor % modulus;
            }
            self.tally_reduced(value as u32, &mut census);
        }
        census
    }

    #[inline]
    fn character_reduced(&self, value: u32) -> i8 {
        if value == 0 {
            return 0;
        }
        let index = value as usize;
        if self.square_bits[index / 64] & (1_u64 << (index % 64)) != 0 {
            1
        } else {
            -1
        }
    }

    #[inline]
    fn tally_reduced(&self, value: u32, census: &mut CharacterCensus) {
        if value == 0 {
            census.zero += 1;
            return;
        }
        let index = value as usize;
        if self.square_bits[index / 64] & (1_u64 << (index % 64)) != 0 {
            census.positive += 1;
        } else {
            census.negative += 1;
        }
    }
}

fn compile_recurrence(
    modulus: u32,
    coefficients: &[u32],
) -> Result<PrimePolynomialRecurrence, CharacterSumError> {
    PrimePolynomialRecurrence::compile(modulus, coefficients).map_err(|error| match error {
        PrimePolynomialError::NotPrime => CharacterSumError::NotOddPrime,
        PrimePolynomialError::UnreducedCoefficient => CharacterSumError::UnreducedInput,
    })
}

fn trimmed(mut polynomial: Vec<u32>) -> Vec<u32> {
    while polynomial.last() == Some(&0) {
        polynomial.pop();
    }
    polynomial
}

fn polynomial_gcd_degree(mut left: Vec<u32>, mut right: Vec<u32>, modulus: u32) -> usize {
    let modulus64 = u64::from(modulus);
    while !right.is_empty() {
        let inverse = pow_mod(*right.last().unwrap(), modulus - 2, modulus);
        while left.len() >= right.len() {
            let shift = left.len() - right.len();
            let factor = u64::from(*left.last().unwrap()) * u64::from(inverse) % modulus64;
            for (index, &coefficient) in right.iter().enumerate() {
                let product = factor * u64::from(coefficient) % modulus64;
                let slot = &mut left[shift + index];
                *slot = ((u64::from(*slot) + modulus64 - product) % modulus64) as u32;
            }
            left = trimmed(left);
        }
        left = std::mem::replace(&mut right, left);
    }
    left.len().saturating_sub(1)
}

fn pow_mod(base: u32, mut exponent: u32, modulus: u32) -> u32 {
    let modulus64 = u64::from(modulus);
    let mut base = u64::from(base);
    let mut result = 1_u64;
    while exponent != 0 {
        if exponent & 1 != 0 {
            result = result * base % modulus64;
        }
        base = base * base % modulus64;
        exponent >>= 1;
    }
    result as u32
}

fn fill_character_classes<T: Copy>(
    classes: &mut [T],
    modulus: u32,
    order: u32,
    generator: u32,
    encode: impl Fn(u32) -> T,
) {
    let mut value = 1_u32;
    for exponent in 0..modulus - 1 {
        classes[value as usize] = encode(exponent % order);
        value = mul_mod(value, generator, modulus);
    }
    debug_assert_eq!(value, 1);
}

#[inline]
fn mul_mod(left: u32, right: u32, modulus: u32) -> u32 {
    (u64::from(left) * u64::from(right) % u64::from(modulus)) as u32
}

fn primitive_root(modulus: u32) -> u32 {
    let phi = modulus - 1;
    let mut quotient = phi;
    let mut factors = Vec::new();
    let mut divisor = 2_u32;
    while divisor <= quotient / divisor {
        if quotient.is_multiple_of(divisor) {
            factors.push(divisor);
            while quotient.is_multiple_of(divisor) {
                quotient /= divisor;
            }
        }
        divisor += 1;
    }
    if quotient != 1 {
        factors.push(quotient);
    }
    (2..modulus)
        .find(|&candidate| {
            factors
                .iter()
                .all(|&factor| pow_mod(candidate, phi / factor, modulus) != 1)
        })
        .expect("every finite prime field has a primitive root")
}

fn is_odd_prime(value: u32) -> bool {
    if value < 3 || value.is_multiple_of(2) {
        return false;
    }
    let mut divisor = 3;
    while divisor <= value / divisor {
        if value.is_multiple_of(divisor) {
            return false;
        }
        divisor += 2;
    }
    true
}

#[cfg(test)]
mod tests;
