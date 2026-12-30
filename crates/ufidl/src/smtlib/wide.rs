//! Exact radix chains, owned by the session with their persistent definitions.

use super::lower::{make_le, LinearExpr};
use super::needed::Definition;
use super::{Atom, Formula, Refusal, SmtSession, Value};
use crate::contract::{MAX_BOUND_ABS, MAX_COEFF_SUM, MAX_TERMS};
use num_bigint::{BigInt, Sign};
use num_traits::{Signed, ToPrimitive};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Wide {
    unit: Option<u32>,
    possible: bool,
    constants: BTreeMap<Arc<BigInt>, u32>,
    values: Vec<Option<Arc<BigInt>>>,
    powers: BTreeMap<u32, Vec<u32>>,
}

/// A linear expression with exact coefficients and constant.
#[derive(Default)]
struct WideForm {
    coeffs: BTreeMap<u32, BigInt>,
    constant: BigInt,
}

impl WideForm {
    /// Add `sign` times `other`.
    fn add(&mut self, other: &WideForm, sign: i64) {
        self.constant += &other.constant * sign;
        for (&t, c) in &other.coeffs {
            *self.coeffs.entry(t).or_default() += c * sign;
        }
    }

    fn scale(&mut self, k: &BigInt) {
        self.constant *= k;
        for c in self.coeffs.values_mut() {
            *c *= k;
        }
    }
}

/// An arithmetic operator that [`SmtSession::wide_arithmetic`] computes.
#[derive(Clone, Copy)]
pub(super) enum Arith {
    Add,
    Sub,
    Mul,
}

impl Wide {
    fn value(&self, term: u32) -> Option<&BigInt> {
        self.values.get(term as usize)?.as_deref()
    }
}

impl SmtSession {
    /// Whether some assertion or definition, in scope or not, has made wide
    /// terms.
    pub(super) fn is_wide(&self) -> bool {
        self.wide.unit.is_some()
    }

    /// Make the unit term and its first radix power if they are missing. A
    /// wide search writes its splits beyond the bound with them.
    pub(super) fn make_wide_units(&mut self) -> Result<(), Refusal> {
        let unit = self.wide_unit()?;
        self.wide_power(unit, 1)?;
        Ok(())
    }

    /// The unit term and its radix powers in order, once there are two.
    pub(super) fn unit_powers(&self) -> Option<&[u32]> {
        let powers = self.wide.powers.get(&self.wide.unit?)?;
        (powers.len() > 1).then_some(powers)
    }

    pub(super) fn needs_wide_operands(&self) -> bool {
        self.wide.possible
    }

    pub(super) fn wide_integer(&mut self, value: LinearExpr) -> Value {
        // Two smaller constant parts and a strict adjustment stay within the bound.
        let constant = value.constant_part();
        if constant != 0 && constant.unsigned_abs() >= MAX_BOUND_ABS as u64 / 2 {
            self.wide.possible = true;
        }
        Value::I(value)
    }

    fn wide_definition(&mut self, mut value: LinearExpr) -> Result<u32, Refusal> {
        if self.terms.len() >= MAX_TERMS {
            return Err(Refusal::TermCapacity);
        }
        let t = self.fresh_term(format!("@w{}", self.terms.len()));
        value.coeffs.insert(t, -1);
        let a = make_le(&value.coeffs, -value.constant);
        for c in value.coeffs.values_mut() {
            *c = -*c;
        }
        let formula = Formula::And {
            items: vec![a, make_le(&value.coeffs, value.constant)],
        };
        self.definitions.push(Definition {
            wide: true,
            ..Definition::new(t, formula)
        });
        Ok(t)
    }

    fn wide_unit(&mut self) -> Result<u32, Refusal> {
        if let Some(t) = self.wide.unit {
            return Ok(t);
        }
        let t = self.wide_definition(LinearExpr::constant(1))?;
        self.wide.unit = Some(t);
        self.wide.possible = true;
        Ok(t)
    }

    fn wide_power(&mut self, base: u32, level: usize) -> Result<u32, Refusal> {
        let powers = self.wide.powers.entry(base).or_insert_with(|| vec![base]);
        let old = powers.len();
        let mut prev = powers[old - 1];
        for _ in old..=level {
            let t = self.wide_definition(LinearExpr::term(prev, 1 << 32))?;
            self.wide.powers.entry(base).or_default().push(t);
            prev = t;
        }
        Ok(self.wide.powers[&base][level])
    }

    pub(super) fn wide_value(&self, value: &LinearExpr) -> Option<BigInt> {
        let mut n = BigInt::from(value.constant);
        for (&t, &c) in &value.coeffs {
            n += self.wide.value(t)? * c;
        }
        Some(n)
    }

    pub(super) fn wide_constant(&mut self, n: BigInt) -> Result<LinearExpr, Refusal> {
        if n.abs() <= BigInt::from(MAX_BOUND_ABS) {
            return Ok(LinearExpr::constant(n.to_i64().expect("bounded constant")));
        }
        if let Some(&t) = self.wide.constants.get(&n) {
            return Ok(LinearExpr::term(t, 1));
        }
        let unit = self.wide_unit()?;
        let mut value = LinearExpr::default();
        // Each radix term of one chain takes one digit.
        self.wide_digits(unit, &n, |t, d| {
            value.coeffs.insert(t, d);
        })?;
        let t = self.wide_definition(value)?;
        let n = Arc::new(n);
        self.wide.constants.insert(n.clone(), t);
        self.wide.values.resize(self.terms.len(), None);
        self.wide.values[t as usize] = Some(n);
        Ok(LinearExpr::term(t, 1))
    }

    /// Call `add` with each radix term of `base` and its signed base-2^32
    /// digit of `n`, making the terms that are missing.
    fn wide_digits(
        &mut self,
        base: u32,
        n: &BigInt,
        mut add: impl FnMut(u32, i64),
    ) -> Result<(), Refusal> {
        let sign = if n.sign() == Sign::Minus { -1 } else { 1 };
        for (i, d) in n.iter_u32_digits().enumerate().filter(|&(_, d)| d != 0) {
            add(self.wide_power(base, i)?, sign * i64::from(d));
        }
        Ok(())
    }

    /// Add `shift` to `diff`, exactly, and leave it a constant that atoms can
    /// hold. Both inequalities of an equation must be made from one such
    /// form: widened apart, they would name different terms for the constant
    /// and its negation, and the search would not see that they are an
    /// equation. Where [`SmtSession::wide_le`] still widens the halves apart,
    /// for a large coefficient or the step of a disequality, the sign that
    /// [`SmtSession::wide_linear`] gives the constant's term makes them share it.
    #[inline(always)]
    pub(super) fn wide_shift(&mut self, diff: &mut LinearExpr, shift: i64) -> Result<(), Refusal> {
        match diff.constant.checked_add(shift) {
            Some(constant) if self.bound_fits(constant) => diff.constant = constant,
            _ => {
                let constant = BigInt::from(diff.constant) + shift;
                *diff = self.wide_scale(&diff.coeffs, constant, BigInt::from(1))?;
            }
        }
        Ok(())
    }

    /// Whether `bound` can be the bound of an atom as it is.
    #[inline(always)]
    fn bound_fits(&self, bound: i64) -> bool {
        !self.wide.possible || bound.unsigned_abs() <= MAX_BOUND_ABS as u64
    }

    #[inline(always)]
    pub(super) fn wide_le(
        &mut self,
        coeffs: &BTreeMap<u32, i64>,
        bound: i64,
    ) -> Result<Formula, Refusal> {
        let form = make_le(coeffs, bound);
        let coefficients_fit = match &form {
            Formula::Atom {
                atom: Atom::LinearLe { terms, .. },
            } => {
                terms
                    .iter()
                    .map(|(_, c)| u128::from(c.unsigned_abs()))
                    .sum::<u128>()
                    <= u128::from(MAX_COEFF_SUM)
            }
            _ => true,
        };
        if coefficients_fit && self.bound_fits(bound) {
            return Ok(form);
        }
        let value = self.wide_scale(coeffs, -BigInt::from(bound), BigInt::from(1))?;
        Ok(make_le(&value.coeffs, -value.constant))
    }

    /// `factor * (coeffs + constant)` with every coefficient below 2^32 in
    /// magnitude, so that the coefficients of an atom sum within
    /// [`MAX_COEFF_SUM`], and a constant within [`MAX_BOUND_ABS`].
    pub(super) fn wide_scale(
        &mut self,
        coeffs: &BTreeMap<u32, i64>,
        constant: BigInt,
        factor: BigInt,
    ) -> Result<LinearExpr, Refusal> {
        let mut form = self.wide_form(&LinearExpr {
            coeffs: coeffs.clone(),
            constant: 0,
        });
        form.constant += constant;
        form.scale(&factor);
        self.wide_linear(form, u64::from(u32::MAX))
    }

    /// `l` exactly, with the known values of wide constants in its constant.
    fn wide_form(&self, l: &LinearExpr) -> WideForm {
        let mut exact = WideForm {
            coeffs: BTreeMap::new(),
            constant: BigInt::from(l.constant),
        };
        for (&t, &c) in &l.coeffs {
            match self.wide.value(t) {
                Some(n) => exact.constant += n * c,
                None => {
                    exact.coeffs.insert(t, BigInt::from(c));
                }
            }
        }
        exact
    }

    /// `form` written with coefficients of magnitude at most `most`, which
    /// is below 2^63, so each can be negated, and a constant within
    /// [`MAX_BOUND_ABS`]: a coefficient beyond `most` moves to the radix
    /// terms of its term, and a constant beyond the bound becomes a wide
    /// constant.
    fn wide_linear(&mut self, mut form: WideForm, most: u64) -> Result<LinearExpr, Refusal> {
        self.wide_unit()?;
        let small = |c: &BigInt| c.magnitude() <= &most.into();
        // A digit can land on a radix term that has a coefficient already,
        // so the sums stay exact until every coefficient is small.
        while let Some(t) = form
            .coeffs
            .iter()
            .find_map(|(&t, c)| (!small(c)).then_some(t))
        {
            let c = form.coeffs.remove(&t).unwrap_or_default();
            let coeffs = &mut form.coeffs;
            self.wide_digits(t, &c, |p, d| *coeffs.entry(p).or_default() += d)?;
        }
        let mut result = LinearExpr::default();
        for (t, c) in form.coeffs {
            let c = i64::try_from(c).expect("a small coefficient");
            if c != 0 {
                result.coeffs.insert(t, c);
            }
        }
        // A wide constant is a new term, or one with a value, which
        // `wide_form` has folded away; it shares no term with the
        // coefficients. Its coefficient has the sign opposite to the first
        // one, so that a form and its negation name the same constant.
        if result.coeffs.values().next().is_some_and(|&c| c > 0) {
            result.sub_assign(&self.wide_constant(-form.constant)?)?;
        } else {
            result.add_assign(&self.wide_constant(form.constant)?)?;
        }
        Ok(result)
    }

    /// The sum (`Arith::Add`), difference (`Arith::Sub`, the negation of a
    /// single operand) or product (`Arith::Mul`) of `ls`, computed exactly.
    /// The reader calls it only where 64-bit arithmetic overflowed, since
    /// its big-integer forms cost far more than the 64-bit path.
    #[cold]
    pub(super) fn wide_arithmetic(
        &mut self,
        op: Arith,
        ls: &[LinearExpr],
    ) -> Result<LinearExpr, Refusal> {
        let mut operands = ls.iter().map(|l| self.wide_form(l));
        let mut acc = operands.next().unwrap_or_default();
        match op {
            Arith::Add => operands.for_each(|l| acc.add(&l, 1)),
            Arith::Sub if ls.len() == 1 => acc.scale(&BigInt::from(-1)),
            Arith::Sub => operands.for_each(|l| acc.add(&l, -1)),
            Arith::Mul => {
                for mut l in operands {
                    if acc.coeffs.is_empty() {
                        l.scale(&acc.constant);
                        acc = l;
                    } else if l.coeffs.is_empty() {
                        acc.scale(&l.constant);
                    } else {
                        return Err(Refusal::Nonlinear);
                    }
                }
            }
        }
        self.wide_linear(acc, i64::MAX.unsigned_abs())
    }

    /// `lhs - rhs` with `i64` coefficients, none `i64::MIN`, and a constant
    /// within [`MAX_BOUND_ABS`].
    #[cold]
    pub(super) fn wide_difference(
        &mut self,
        lhs: &LinearExpr,
        rhs: &LinearExpr,
    ) -> Result<LinearExpr, Refusal> {
        let mut diff = self.wide_form(lhs);
        diff.add(&self.wide_form(rhs), -1);
        self.wide_linear(diff, i64::MAX.unsigned_abs())
    }

    #[cold]
    pub(super) fn wide_operands(
        &mut self,
        lhs: &mut LinearExpr,
        rhs: &mut LinearExpr,
        fold: bool,
    ) -> Result<(), Refusal> {
        match (self.wide_value(lhs), self.wide_value(rhs)) {
            (Some(a), Some(b)) if fold => {
                *lhs = LinearExpr::constant(a.cmp(&b) as i64);
                *rhs = LinearExpr::default();
            }
            (a, b) => {
                if let Some(a) = a {
                    *lhs = self.wide_constant(a)?;
                }
                if let Some(b) = b {
                    *rhs = self.wide_constant(b)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
