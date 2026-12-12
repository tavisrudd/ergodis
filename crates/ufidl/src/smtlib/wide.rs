//! Exact radix chains, owned by the session with their persistent definitions.

use super::lower::{make_le, LinearExpr};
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

impl Wide {
    fn value(&self, term: u32) -> Option<&BigInt> {
        self.values.get(term as usize)?.as_deref()
    }
}

impl SmtSession {
    pub(super) fn is_wide(&self) -> bool {
        self.wide.unit.is_some()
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
            return Err(Refusal::NodeCapacity("wide terms"));
        }
        let t = self.fresh_term(format!("@w{}", self.terms.len()));
        value.coeffs.insert(t, -1);
        let a = make_le(&value.coeffs, -value.constant);
        for c in value.coeffs.values_mut() {
            *c = -*c;
        }
        self.definitions.push(Formula::And {
            items: vec![a, make_le(&value.coeffs, value.constant)],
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
        self.wide_digits(unit, &n, &mut value)?;
        let t = self.wide_definition(value)?;
        let n = Arc::new(n);
        self.wide.constants.insert(n.clone(), t);
        self.wide.values.resize(self.terms.len(), None);
        self.wide.values[t as usize] = Some(n);
        Ok(LinearExpr::term(t, 1))
    }

    fn wide_digits(
        &mut self,
        base: u32,
        n: &BigInt,
        result: &mut LinearExpr,
    ) -> Result<(), Refusal> {
        let sign = if n.sign() == Sign::Minus { -1 } else { 1 };
        for (i, d) in n.iter_u32_digits().enumerate().filter(|&(_, d)| d != 0) {
            let t = self.wide_power(base, i)?;
            let entry = result.coeffs.entry(t).or_default();
            *entry = entry
                .checked_add(sign * i64::from(d))
                .ok_or(Refusal::Overflow)?;
        }
        Ok(())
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
        if coefficients_fit && (!self.wide.possible || bound.unsigned_abs() <= MAX_BOUND_ABS as u64)
        {
            return Ok(form);
        }
        let value = self.wide_scale(coeffs, -BigInt::from(bound), BigInt::from(1))?;
        Ok(make_le(&value.coeffs, -value.constant))
    }

    pub(super) fn wide_scale(
        &mut self,
        coeffs: &BTreeMap<u32, i64>,
        mut constant: BigInt,
        factor: BigInt,
    ) -> Result<LinearExpr, Refusal> {
        self.wide_unit()?;
        let mut result = LinearExpr::default();
        for (&base, &c) in coeffs {
            if let Some(n) = self.wide.value(base) {
                constant += n * c;
            } else {
                self.wide_digits(base, &(&factor * c), &mut result)?;
            }
        }
        result.add_assign(&self.wide_constant(constant * factor)?)?;
        Ok(result)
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
