//! Incremental SMT-LIB2 (`QF_UFLIA`) parser and session driver.
//!
//! Supports `set-logic`, `set-option`, `declare-const`, `declare-fun`, `assert`,
//! `push`, `pop`, `check-sat`, `get-model`, and `exit`.

use crate::cdcl::check_vc_cdcl;
use crate::contract::{
    Atom, CheckResult, Formula, ModelCertificate, RefinementVc, TermDef, UfidlError,
};
use crate::solver::SolveLimits;
use crate::verify::verify_result;
use std::collections::BTreeMap;

/// An incremental SMT-LIB2 session over `QF_UFLIA`.
pub struct SmtSession {
    terms: Vec<TermDef>,
    var_ids: BTreeMap<String, u32>,
    app_ids: BTreeMap<(String, Vec<u32>), u32>,
    func_arities: BTreeMap<String, usize>,
    assertions: Vec<Formula>,
    /// Stack of assertion counts saved by `(push)`.
    scopes: Vec<usize>,
    last_model: Option<ModelCertificate>,
    limits: SolveLimits,
}

impl Default for SmtSession {
    fn default() -> Self {
        Self::new(SolveLimits::default())
    }
}

impl SmtSession {
    pub fn new(limits: SolveLimits) -> Self {
        Self {
            terms: vec![TermDef::Zero],
            var_ids: BTreeMap::new(),
            app_ids: BTreeMap::new(),
            func_arities: BTreeMap::new(),
            assertions: Vec::new(),
            scopes: Vec::new(),
            last_model: None,
            limits,
        }
    }

    /// Execute an SMT-LIB2 script and return all output lines (`sat`, `unsat`, `unknown`, model).
    pub fn run_script(&mut self, script: &str) -> Result<Vec<String>, UfidlError> {
        let sexprs = parse_sexprs(script)?;
        let mut out = Vec::new();
        for expr in sexprs {
            let SExpr::List(items) = expr else {
                return Err(UfidlError(
                    "Top-level SMT-LIB2 command must be a list".into(),
                ));
            };
            if items.is_empty() {
                continue;
            }
            let cmd = items[0]
                .as_sym()
                .ok_or_else(|| UfidlError("Command name must be a symbol".into()))?;
            match cmd {
                "set-logic" | "set-option" | "set-info" => {}
                "exit" => break,
                "declare-const" => {
                    if items.len() != 3 {
                        return Err(UfidlError("declare-const expects 2 arguments".into()));
                    }
                    let name = items[1]
                        .as_sym()
                        .ok_or_else(|| UfidlError("declare-const name must be a symbol".into()))?;
                    self.intern_var(name);
                }
                "declare-fun" => {
                    if items.len() != 4 {
                        return Err(UfidlError("declare-fun expects 3 arguments".into()));
                    }
                    let name = items[1]
                        .as_sym()
                        .ok_or_else(|| UfidlError("declare-fun name must be a symbol".into()))?;
                    let SExpr::List(arg_sorts) = &items[2] else {
                        return Err(UfidlError("declare-fun arg sorts must be a list".into()));
                    };
                    if arg_sorts.is_empty() {
                        self.intern_var(name);
                    } else {
                        self.func_arities.insert(name.to_string(), arg_sorts.len());
                    }
                }
                "assert" => {
                    if items.len() != 2 {
                        return Err(UfidlError("assert expects 1 argument".into()));
                    }
                    let f = self.lower_formula(&items[1])?;
                    self.assertions.push(f);
                }
                "push" => {
                    let count = if items.len() == 2 {
                        items[1]
                            .as_i64()
                            .ok_or_else(|| UfidlError("push count must be an integer".into()))?
                            as usize
                    } else {
                        1
                    };
                    for _ in 0..count {
                        self.scopes.push(self.assertions.len());
                    }
                }
                "pop" => {
                    let count = if items.len() == 2 {
                        items[1]
                            .as_i64()
                            .ok_or_else(|| UfidlError("pop count must be an integer".into()))?
                            as usize
                    } else {
                        1
                    };
                    for _ in 0..count {
                        let len = self
                            .scopes
                            .pop()
                            .ok_or_else(|| UfidlError("pop on empty assertion stack".into()))?;
                        self.assertions.truncate(len);
                    }
                    self.last_model = None;
                }
                "check-sat" => {
                    let vc = RefinementVc {
                        terms: self.terms.clone(),
                        assumptions: self.assertions.clone(),
                        // Checking satisfiability of `assertions` is checking `assertions => False`.
                        goal: Formula::False,
                    };
                    let res = check_vc_cdcl(&vc, self.limits)?;
                    match &res {
                        CheckResult::Valid { .. } => {
                            // `assertions => False` is valid, so `assertions` is UNSAT.
                            self.last_model = None;
                            out.push("unsat".into());
                        }
                        CheckResult::Invalid { model, .. } => {
                            verify_result(&vc, &res)?;
                            self.last_model = Some(model.clone());
                            out.push("sat".into());
                        }
                        CheckResult::BudgetExceeded { .. } => {
                            self.last_model = None;
                            out.push("unknown".into());
                        }
                    }
                }
                "get-model" => {
                    let Some(ref model) = self.last_model else {
                        return Err(UfidlError(
                            "get-model called without a SAT check-sat".into(),
                        ));
                    };
                    let mut defs = Vec::new();
                    for (name, &id) in &self.var_ids {
                        let v = model.values[id as usize];
                        let val_str = if v < 0 {
                            format!("(- {})", v.unsigned_abs())
                        } else {
                            v.to_string()
                        };
                        defs.push(format!("  (define-fun {name} () Int {val_str})"));
                    }
                    out.push(format!("(model\n{}\n)", defs.join("\n")));
                }
                other => {
                    return Err(UfidlError(format!(
                        "Unsupported SMT-LIB2 command '{other}'"
                    )));
                }
            }
        }
        Ok(out)
    }

    fn intern_var(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.var_ids.get(name) {
            return id;
        }
        let id = self.terms.len() as u32;
        self.terms.push(TermDef::Var {
            name: name.to_string(),
        });
        self.var_ids.insert(name.to_string(), id);
        id
    }

    fn intern_app(&mut self, func: &str, args: Vec<u32>) -> u32 {
        let key = (func.to_string(), args.clone());
        if let Some(&id) = self.app_ids.get(&key) {
            return id;
        }
        let arg_names: Vec<String> = args
            .iter()
            .map(|&a| match &self.terms[a as usize] {
                TermDef::Zero => "0".into(),
                TermDef::Var { name } | TermDef::App { name, .. } => name.clone(),
            })
            .collect();
        let display = format!("{func}({})", arg_names.join(", "));
        let id = self.terms.len() as u32;
        self.terms.push(TermDef::App {
            name: display,
            func: func.to_string(),
            args,
        });
        self.app_ids.insert(key, id);
        id
    }

    fn lower_formula(&mut self, expr: &SExpr) -> Result<Formula, UfidlError> {
        match expr {
            SExpr::Sym(s) if s == "true" => Ok(Formula::True),
            SExpr::Sym(s) if s == "false" => Ok(Formula::False),
            SExpr::List(items) if !items.is_empty() => {
                let head = items[0]
                    .as_sym()
                    .ok_or_else(|| UfidlError("Formula head must be a symbol".into()))?;
                match head {
                    "not" => {
                        if items.len() != 2 {
                            return Err(UfidlError("not expects 1 argument".into()));
                        }
                        Ok(Formula::Not {
                            inner: Box::new(self.lower_formula(&items[1])?),
                        })
                    }
                    "and" => {
                        let mut out = Vec::with_capacity(items.len() - 1);
                        for it in &items[1..] {
                            out.push(self.lower_formula(it)?);
                        }
                        Ok(Formula::And { items: out })
                    }
                    "or" => {
                        let mut out = Vec::with_capacity(items.len() - 1);
                        for it in &items[1..] {
                            out.push(self.lower_formula(it)?);
                        }
                        Ok(Formula::Or { items: out })
                    }
                    "=>" => {
                        if items.len() != 3 {
                            return Err(UfidlError("=> expects 2 arguments".into()));
                        }
                        Ok(Formula::Implies {
                            lhs: Box::new(self.lower_formula(&items[1])?),
                            rhs: Box::new(self.lower_formula(&items[2])?),
                        })
                    }
                    "ite" => {
                        if items.len() != 4 {
                            return Err(UfidlError("ite expects 3 arguments".into()));
                        }
                        let c = self.lower_formula(&items[1])?;
                        let t = self.lower_formula(&items[2])?;
                        let e = self.lower_formula(&items[3])?;
                        Ok(Formula::And {
                            items: vec![
                                Formula::Implies {
                                    lhs: Box::new(c.clone()),
                                    rhs: Box::new(t),
                                },
                                Formula::Implies {
                                    lhs: Box::new(Formula::Not { inner: Box::new(c) }),
                                    rhs: Box::new(e),
                                },
                            ],
                        })
                    }
                    "<=" | "<" | ">=" | ">" | "=" | "distinct" => {
                        if items.len() != 3 {
                            return Err(UfidlError(format!("{head} expects 2 arguments")));
                        }
                        let lhs = self.lower_linear(&items[1])?;
                        let rhs = self.lower_linear(&items[2])?;
                        Ok(build_comparison(head, lhs, rhs))
                    }
                    other => Err(UfidlError(format!(
                        "Unsupported formula operator '{other}'"
                    ))),
                }
            }
            _ => Err(UfidlError("Expected Boolean formula".into())),
        }
    }

    fn lower_bare_term(&mut self, expr: &SExpr) -> Result<u32, UfidlError> {
        match expr {
            SExpr::Sym(name) => Ok(self.intern_var(name)),
            SExpr::Int(0) => Ok(0),
            SExpr::List(items) if items.len() >= 2 => {
                let func = items[0].as_sym().ok_or_else(|| {
                    UfidlError("Function application head must be a symbol".into())
                })?;
                let mut args = Vec::with_capacity(items.len() - 1);
                for it in &items[1..] {
                    args.push(self.lower_bare_term(it)?);
                }
                Ok(self.intern_app(func, args))
            }
            _ => Err(UfidlError(
                "Function arguments must be variables, 0, or nested applications".into(),
            )),
        }
    }

    fn lower_linear(&mut self, expr: &SExpr) -> Result<LinearExpr, UfidlError> {
        match expr {
            SExpr::Int(n) => Ok(LinearExpr::constant(*n)),
            SExpr::Sym(name) => {
                let id = self.intern_var(name);
                Ok(LinearExpr::term(id, 1))
            }
            SExpr::List(items) if !items.is_empty() => {
                let head = items[0]
                    .as_sym()
                    .ok_or_else(|| UfidlError("Term head must be a symbol".into()))?;
                match head {
                    "+" => {
                        let mut acc = LinearExpr::default();
                        for it in &items[1..] {
                            acc.add_assign(&self.lower_linear(it)?);
                        }
                        Ok(acc)
                    }
                    "-" => {
                        if items.len() == 2 {
                            let mut e = self.lower_linear(&items[1])?;
                            e.negate();
                            Ok(e)
                        } else if items.len() >= 3 {
                            let mut acc = self.lower_linear(&items[1])?;
                            for it in &items[2..] {
                                let mut sub = self.lower_linear(it)?;
                                sub.negate();
                                acc.add_assign(&sub);
                            }
                            Ok(acc)
                        } else {
                            Err(UfidlError("- expects at least 1 argument".into()))
                        }
                    }
                    "*" => {
                        if items.len() != 3 {
                            return Err(UfidlError("* expects 2 arguments".into()));
                        }
                        let a = self.lower_linear(&items[1])?;
                        let b = self.lower_linear(&items[2])?;
                        if a.coeffs.is_empty() {
                            let mut out = b;
                            out.scale(a.constant);
                            Ok(out)
                        } else if b.coeffs.is_empty() {
                            let mut out = a;
                            out.scale(b.constant);
                            Ok(out)
                        } else {
                            Err(UfidlError(
                                "Nonlinear multiplication is outside QF_UFLIA".into(),
                            ))
                        }
                    }
                    _ => {
                        let id = self.lower_bare_term(expr)?;
                        Ok(LinearExpr::term(id, 1))
                    }
                }
            }
            _ => Err(UfidlError("Expected integer linear expression".into())),
        }
    }
}

#[derive(Default)]
struct LinearExpr {
    coeffs: BTreeMap<u32, i64>,
    constant: i64,
}

impl LinearExpr {
    fn constant(c: i64) -> Self {
        Self {
            coeffs: BTreeMap::new(),
            constant: c,
        }
    }
    fn term(id: u32, coeff: i64) -> Self {
        let mut coeffs = BTreeMap::new();
        if id != 0 && coeff != 0 {
            coeffs.insert(id, coeff);
        }
        Self {
            coeffs,
            constant: 0,
        }
    }
    fn add_assign(&mut self, other: &Self) {
        self.constant += other.constant;
        for (&t, &c) in &other.coeffs {
            *self.coeffs.entry(t).or_insert(0) += c;
        }
        self.coeffs.retain(|_, &mut c| c != 0);
    }
    fn negate(&mut self) {
        self.constant = -self.constant;
        for c in self.coeffs.values_mut() {
            *c = -*c;
        }
    }
    fn scale(&mut self, k: i64) {
        self.constant *= k;
        for c in self.coeffs.values_mut() {
            *c *= k;
        }
        self.coeffs.retain(|_, &mut c| c != 0);
    }
}

fn make_le(coeffs: &BTreeMap<u32, i64>, bound: i64) -> Formula {
    let pairs: Vec<(u32, i64)> = coeffs
        .iter()
        .filter(|&(_, &c)| c != 0)
        .map(|(&t, &c)| (t, c))
        .collect();
    match pairs.as_slice() {
        [(u, 1)] => Formula::Atom {
            atom: Atom::DiffLe {
                lhs: *u,
                rhs: 0,
                bound,
            },
        },
        [(u, -1)] => Formula::Atom {
            atom: Atom::DiffLe {
                lhs: 0,
                rhs: *u,
                bound,
            },
        },
        [(u, 1), (v, -1)] => Formula::Atom {
            atom: Atom::DiffLe {
                lhs: *u,
                rhs: *v,
                bound,
            },
        },
        [(u, -1), (v, 1)] => Formula::Atom {
            atom: Atom::DiffLe {
                lhs: *v,
                rhs: *u,
                bound,
            },
        },
        _ => Formula::Atom {
            atom: Atom::LinearLe {
                terms: pairs,
                bound,
            },
        },
    }
}

fn build_comparison(op: &str, mut lhs: LinearExpr, rhs: LinearExpr) -> Formula {
    let mut neg_rhs = rhs;
    neg_rhs.negate();
    lhs.add_assign(&neg_rhs);
    // Now `lhs.coeffs <= -lhs.constant` corresponds to original `lhs <= rhs`.
    let bound = -lhs.constant;
    let mut neg_coeffs = lhs.coeffs.clone();
    for c in neg_coeffs.values_mut() {
        *c = -*c;
    }

    match op {
        "<=" => make_le(&lhs.coeffs, bound),
        "<" => make_le(&lhs.coeffs, bound - 1),
        ">=" => make_le(&neg_coeffs, -bound),
        ">" => make_le(&neg_coeffs, -bound - 1),
        "=" | "distinct" => {
            let pairs: Vec<(u32, i64)> = lhs
                .coeffs
                .iter()
                .filter(|&(_, &c)| c != 0)
                .map(|(&t, &c)| (t, c))
                .collect();
            if bound == 0 {
                match pairs.as_slice() {
                    [(u, 1), (v, -1)] | [(v, -1), (u, 1)] => {
                        return Formula::Atom {
                            atom: if op == "=" {
                                Atom::Eq { lhs: *u, rhs: *v }
                            } else {
                                Atom::Neq { lhs: *u, rhs: *v }
                            },
                        };
                    }
                    [(u, 1)] | [(u, -1)] => {
                        return Formula::Atom {
                            atom: if op == "=" {
                                Atom::Eq { lhs: *u, rhs: 0 }
                            } else {
                                Atom::Neq { lhs: *u, rhs: 0 }
                            },
                        };
                    }
                    _ => {}
                }
            }
            if op == "=" {
                Formula::And {
                    items: vec![make_le(&lhs.coeffs, bound), make_le(&neg_coeffs, -bound)],
                }
            } else {
                Formula::Or {
                    items: vec![
                        make_le(&lhs.coeffs, bound - 1),
                        make_le(&neg_coeffs, -bound - 1),
                    ],
                }
            }
        }
        _ => unreachable!(),
    }
}

#[derive(Debug)]
enum SExpr {
    Sym(String),
    Int(i64),
    List(Vec<SExpr>),
}

impl SExpr {
    fn as_sym(&self) -> Option<&str> {
        match self {
            Self::Sym(s) => Some(s.as_str()),
            _ => None,
        }
    }
    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }
}

fn parse_sexprs(input: &str) -> Result<Vec<SExpr>, UfidlError> {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b';' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'(' {
            tokens.push("(".to_string());
            i += 1;
        } else if b == b')' {
            tokens.push(")".to_string());
            i += 1;
        } else if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            if i >= bytes.len() {
                return Err(UfidlError("Unterminated string literal".into()));
            }
            i += 1;
            tokens.push(input[start..i].to_string());
        } else {
            let start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && bytes[i] != b'('
                && bytes[i] != b')'
                && bytes[i] != b';'
            {
                i += 1;
            }
            tokens.push(input[start..i].to_string());
        }
    }

    let mut pos = 0;
    let mut out = Vec::new();
    while pos < tokens.len() {
        out.push(parse_one(&tokens, &mut pos)?);
    }
    Ok(out)
}

fn parse_one(tokens: &[String], pos: &mut usize) -> Result<SExpr, UfidlError> {
    let tok = tokens
        .get(*pos)
        .ok_or_else(|| UfidlError("Unexpected end of SMT-LIB2 input".into()))?;
    if tok == "(" {
        *pos += 1;
        let mut items = Vec::new();
        while *pos < tokens.len() && tokens[*pos] != ")" {
            items.push(parse_one(tokens, pos)?);
        }
        if *pos >= tokens.len() {
            return Err(UfidlError("Unclosed '(' in SMT-LIB2 input".into()));
        }
        *pos += 1;
        Ok(SExpr::List(items))
    } else if tok == ")" {
        Err(UfidlError("Unexpected ')' in SMT-LIB2 input".into()))
    } else {
        *pos += 1;
        if let Ok(n) = tok.parse::<i64>() {
            Ok(SExpr::Int(n))
        } else {
            Ok(SExpr::Sym(tok.clone()))
        }
    }
}

#[cfg(test)]
mod tests;
