//! Iterative lowering of SMT-LIB2 terms into `QF_UFLIA` formulas.
//!
//! [`Lowering::lower`] walks the reader's node pool, or a `define-fun`
//! template's copy of it, with an explicit frame stack and a value stack; it
//! never recurses over the input. `let` bindings live in a table indexed by
//! session symbol ids with a shadow stack for scopes. A binding to a
//! compound formula is shared through a fresh proxy atom and its definition,
//! so formulas that reuse bindings stay linear in the input. Lowering still builds the boxed [`Formula`] tree and allocates.
//!
//! Encodings, each equisatisfiable with its source:
//! - a Boolean constant or Boolean-valued application `b` is the atom
//!   `v >= 1` over an integer term `v`;
//! - a Boolean passed to a function is first replaced by a fresh term `k` with
//!   `b => k = 1` and `!b => k = 0`, so congruence sees only 0 and 1;
//! - an integer `ite` is a fresh term `k` with `c => k = t` and `!c => k = e`;
//! - a function argument that is not a plain term is a fresh term equal to it;
//! - an uninterpreted sort is represented by the integers, which is exact for
//!   quantifier-free input using only equality and functions on that sort.

use super::reader::{Node, NodeKind, Reader, NONE};
use super::refusal::{Refusal, SmtError};
use super::symbols::{Meaning, Symbols, Template, Templates, POOL};
use super::SmtSession;
use crate::contract::{Atom, Formula, MAX_FORMULA_NODES};
use num_bigint::BigInt;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sort {
    Int,
    Bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Value {
    B(Formula),
    I(LinearExpr),
}

pub(super) type TemplateKey = (u32, Vec<Value>);

impl Value {
    pub(super) fn sort(&self) -> Sort {
        match self {
            Value::B(_) => Sort::Bool,
            Value::I(_) => Sort::Int,
        }
    }
}

// Operator tags share the frame stack's eight-byte alignment.
#[derive(Clone, Copy)]
#[repr(C, align(8))]
enum Op {
    Not,
    And,
    Or,
    Implies,
    Ite,
    Eq,
    Distinct,
    Le,
    Lt,
    Ge,
    Gt,
    Add,
    Sub,
    Mul,
    /// A declared function: session symbol, arity, result sort and census
    /// slot.
    Func(u32, u32, Sort, u32),
    /// A `define-fun` template index.
    Macro(u32),
}

const _: () = assert!(std::mem::size_of::<Op>() == 24 && std::mem::align_of::<Op>() == 8);

#[derive(Clone, Copy)]
enum Frame {
    Eval(u32),
    /// Apply `op` to the top `argc` values; `node` is the application.
    Apply {
        op: Op,
        argc: u32,
        node: u32,
    },
    /// Bind the evaluated values of a `let` binding list, then lower `body`.
    Bind {
        bindings: u32,
        count: u32,
        body: u32,
    },
    /// Close `count` bindings. After a macro body, `body_sort` is its
    /// declared sort, checked against the value, and closes the macro barrier.
    End {
        count: u32,
        body_sort: Option<Sort>,
    },
}

/// Lowering state for one script. Node ids index the script's reader, or the
/// session's template pool when tagged with [`POOL`]; symbols resolve to
/// session ids, so `let` scopes and templates work across scripts.
pub(super) struct Lowering<'a> {
    rd: &'a Reader,
    src: &'a [u8],
    /// The session's templates, lent for the script and returned by
    /// [`Lowering::finish`].
    templates: Templates,
    /// Session id of each reader symbol id, or [`NONE`] until first used.
    sym_map: Vec<u32>,
    /// Innermost visible binding of each session symbol id, or [`NONE`].
    env: Vec<u32>,
    bound: Vec<Value>,
    /// `(symbol, previous env entry)` per open binding, parallel to `bound`.
    shadow: Vec<(u32, u32)>,
    /// Per open template application: the binding depth below which its
    /// body cannot see `let` names, its template index, and an optional
    /// application key to insert when its body finishes.
    barriers: Vec<(usize, u32, Option<TemplateKey>)>,
    frames: Vec<Frame>,
    values: Vec<Value>,
    /// Formula nesting depth of each entry of `values`; integers are 0.
    depths: Vec<u32>,
    /// Frames the script may still run, across all its [`Lowering::lower`]
    /// calls, so template expansion is bounded per script.
    budget: u64,
    /// Time after which lowering stops with [`Refusal::Deadline`].
    deadline: Option<std::time::Instant>,
    /// Share template applications and integer `ite` terms, and fold
    /// constant comparisons ([`super::SmtOptions::simplify`]).
    simplify: bool,
    scratch: Vec<u32>,
    pending: Vec<Formula>,
}

impl<'a> Lowering<'a> {
    pub(super) fn new(
        rd: &'a Reader,
        src: &'a [u8],
        templates: Templates,
        deadline: Option<std::time::Instant>,
        simplify: bool,
    ) -> Self {
        let budget =
            EXPANSION_BASE + EXPANSION_FACTOR * (rd.node_count() + templates.nodes.len()) as u64;
        Self {
            rd,
            src,
            templates,
            sym_map: vec![NONE; rd.symbol_count()],
            env: Vec::new(),
            bound: Vec::new(),
            shadow: Vec::new(),
            barriers: Vec::new(),
            frames: Vec::new(),
            values: Vec::new(),
            depths: Vec::new(),
            budget,
            deadline,
            simplify,
            scratch: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// Return the session's templates.
    pub(super) fn finish(self) -> Templates {
        self.templates
    }

    /// Definitions of fresh terms introduced since the last call.
    pub(super) fn take_pending(&mut self) -> Vec<Formula> {
        std::mem::take(&mut self.pending)
    }

    /// Keep the body at reader node `body` as a template and return its index.
    /// Keep the body at reader node `body` as a template and return its
    /// index. Every name the body uses must be a parameter, a name its own
    /// `let`s bind, a reserved name, or declared already, as SMT-LIB requires;
    /// the body may not name the template itself.
    pub(super) fn define_macro(
        &mut self,
        syms: &mut Symbols,
        name: u32,
        params: Vec<(u32, Sort)>,
        sort: Sort,
        body: u32,
    ) -> Result<u32, SmtError> {
        let (rd, src, map) = (self.rd, self.src, &mut self.sym_map);
        let first = self.templates.nodes.len();
        let body = self
            .templates
            .copy(rd, src, body, |r| session_sym(map, rd, src, syms, r));
        let t = &self.templates;
        let ids = (first..t.nodes.len()).map(|k| k as u32 | POOL);
        // Names bound by the body's `let`s: the first symbol of each pair.
        let mut bound: Vec<u32> = Vec::new();
        for id in ids.clone() {
            let head = t.node(id).data;
            if t.kind(id) == NodeKind::List
                && head != NONE
                && t.kind(head) == NodeKind::Symbol
                && syms.name(t.node(head).data) == "let"
            {
                let bindings = t.node(head).next;
                if bindings != NONE && t.kind(bindings) == NodeKind::List {
                    let mut pair = t.node(bindings).data;
                    while pair != NONE {
                        let first = t.node(pair).data;
                        if t.kind(pair) == NodeKind::List && first != NONE {
                            bound.push(t.node(first).data);
                        }
                        pair = t.node(pair).next;
                    }
                }
            }
        }
        let mut after_keyword = false;
        for id in ids {
            let kind = t.kind(id);
            // A symbol after a keyword is an attribute value, such as a name.
            let attribute = std::mem::replace(&mut after_keyword, kind == NodeKind::Keyword);
            if kind != NodeKind::Symbol || attribute {
                continue;
            }
            let sym = t.node(id).data;
            let text = syms.name(sym);
            if sym == name {
                return Err(Refusal::RecursiveDefinition(text.into()).into());
            }
            let known = params.iter().any(|p| p.0 == sym)
                || bound.contains(&sym)
                || is_reserved(text)
                || !matches!(syms.meaning(sym), Meaning::Free);
            if !known {
                return Err(Refusal::Undeclared(text.into()).into());
            }
        }
        self.templates.macros.push(Template {
            name,
            params,
            sort,
            body,
        });
        Ok(self.templates.macros.len() as u32 - 1)
    }

    fn node(&self, id: u32) -> Node {
        if id & POOL != 0 {
            self.templates.node(id)
        } else {
            self.rd.node(id)
        }
    }

    fn kind(&self, id: u32) -> NodeKind {
        if id & POOL != 0 {
            self.templates.kind(id)
        } else {
            self.rd.kind(id)
        }
    }

    /// A refusal located at node `id`; template nodes have no script offset.
    pub(super) fn at(&self, reason: Refusal, id: u32) -> SmtError {
        if id & POOL != 0 {
            reason.into()
        } else {
            SmtError::at(reason, self.rd.node(id).start)
        }
    }

    /// Children of a list given its first child id.
    pub(super) fn children(&self, mut id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        while id != NONE {
            out.push(id);
            id = self.node(id).next;
        }
        out
    }

    pub(super) fn list_children(&self, id: u32) -> Result<Vec<u32>, SmtError> {
        if self.kind(id) != NodeKind::List {
            return Err(self.at(Refusal::Malformed("list"), id));
        }
        Ok(self.children(self.node(id).data))
    }

    /// Session id of the symbol at node `id`.
    pub(super) fn symbol(&mut self, syms: &mut Symbols, id: u32) -> Result<u32, SmtError> {
        if self.kind(id) != NodeKind::Symbol {
            return Err(self.at(Refusal::Malformed("symbol"), id));
        }
        let data = self.node(id).data;
        if id & POOL != 0 {
            return Ok(data);
        }
        Ok(session_sym(
            &mut self.sym_map,
            self.rd,
            self.src,
            syms,
            data,
        ))
    }

    /// Spelling of the symbol at reader node `id`.
    pub(super) fn symbol_text(&self, id: u32) -> Result<&'a str, SmtError> {
        if id & POOL != 0 || self.rd.kind(id) != NodeKind::Symbol {
            return Err(self.at(Refusal::Malformed("symbol"), id));
        }
        std::str::from_utf8(self.rd.symbol(self.src, self.rd.node(id).data))
            .map_err(|_| self.at(Refusal::NotUtf8, id))
    }

    /// Spelling of the keyword at reader node `id`, or empty for any other node.
    pub(super) fn keyword_text(&self, id: u32) -> &'a [u8] {
        if id & POOL != 0 || self.rd.kind(id) != NodeKind::Keyword {
            return &[];
        }
        self.rd.symbol(self.src, self.rd.node(id).data)
    }

    fn numeral_bytes(&self, id: u32) -> &[u8] {
        let node = self.node(id);
        let src = if id & POOL != 0 {
            &self.templates.src
        } else {
            self.src
        };
        &src[node.start as usize..node.end as usize]
    }

    pub(super) fn numeral(&self, id: u32) -> Result<i64, SmtError> {
        if self.kind(id) != NodeKind::Numeral {
            return Err(self.at(Refusal::Malformed("numeral"), id));
        }
        let text = self.numeral_bytes(id);
        let mut v: i64 = 0;
        for &b in text {
            v = v
                .checked_mul(10)
                .and_then(|v| v.checked_add((b - b'0') as i64))
                .ok_or_else(|| self.at(Refusal::LiteralRange, id))?;
        }
        Ok(v)
    }

    /// Lower the term at `root` without recursion.
    pub(super) fn lower(&mut self, sess: &mut SmtSession, root: u32) -> Result<Value, SmtError> {
        self.unwind(0);
        self.barriers.clear();
        self.frames.clear();
        self.values.clear();
        self.depths.clear();
        self.frames.push(Frame::Eval(root));
        while let Some(frame) = self.frames.pop() {
            if self.budget == 0 {
                return Err(self.at(Refusal::ExpansionCapacity, root));
            }
            self.budget -= 1;
            if self.budget.is_multiple_of(DEADLINE_FRAMES)
                && self
                    .deadline
                    .is_some_and(|d| std::time::Instant::now() >= d)
            {
                return Err(self.at(Refusal::Deadline, root));
            }
            match frame {
                Frame::Eval(id) => self.eval(sess, id)?,
                Frame::Apply { op, argc, node } => {
                    let args = self.values.split_off(self.values.len() - argc as usize);
                    // The arguments' depths stay on the stack while `apply`
                    // reads them, so no vector is split off for them.
                    let base = self.depths.len() - argc as usize;
                    let applied = self.apply(sess, op, args, base, node)?;
                    self.depths.truncate(base);
                    if let Some((v, d)) = applied {
                        self.values.push(v);
                        self.depths.push(d);
                    }
                }
                Frame::Bind {
                    bindings,
                    count,
                    body,
                } => {
                    let vals = self.values.split_off(self.values.len() - count as usize);
                    self.depths.truncate(self.depths.len() - count as usize);
                    let mut b = self.node(bindings).data;
                    for v in vals {
                        let sym = self.symbol(&mut sess.syms, self.node(b).data)?;
                        let v = self.share(sess, v);
                        self.bind(sym, v);
                        b = self.node(b).next;
                    }
                    self.frames.push(Frame::End {
                        count,
                        body_sort: None,
                    });
                    self.frames.push(Frame::Eval(body));
                }
                Frame::End { count, body_sort } => {
                    self.unwind(self.bound.len() - count as usize);
                    if let Some(sort) = body_sort {
                        if !self.end_template(sess, sort) {
                            return Err(self.at(Refusal::SortMismatch("define-fun body"), root));
                        }
                    }
                }
            }
        }
        self.depths.clear();
        match (self.values.pop(), self.values.is_empty()) {
            (Some(v), true) => Ok(v),
            _ => Err(self.at(Refusal::Malformed("term"), root)),
        }
    }

    /// Close the template barrier and keep a body of its declared sort.
    #[cold]
    #[inline(never)]
    fn end_template(&mut self, sess: &mut SmtSession, sort: Sort) -> bool {
        let key = self.barriers.pop().and_then(|b| b.2);
        if self.values.last().map(Value::sort) != Some(sort) {
            return false;
        }
        if let Some(key) = key {
            let mut value = self.values.pop().expect("checked body value");
            let depth = if matches!(&value, Value::B(f) if !is_literal(f)) {
                1
            } else {
                *self.depths.last().expect("body depth")
            };
            if matches!(&value, Value::B(Formula::And { items }) if items.contains(&Formula::False))
            {
                value = Value::B(Formula::False);
            }
            let value = self.share(sess, value);
            *self.depths.last_mut().expect("body depth") = depth;
            sess.template_values.insert(key, (value.clone(), depth));
            self.values.push(value);
        }
        true
    }

    fn eval(&mut self, sess: &mut SmtSession, id: u32) -> Result<(), SmtError> {
        let node = self.node(id);
        match self.kind(id) {
            NodeKind::Numeral => {
                let value = match self.numeral(id) {
                    Ok(n) => LinearExpr::constant(n),
                    Err(e) if matches!(e.reason, Refusal::LiteralRange) => {
                        let n = BigInt::parse_bytes(self.numeral_bytes(id), 10).ok_or(e)?;
                        sess.wide_constant(n).map_err(|r| self.at(r, id))?
                    }
                    Err(e) => return Err(e),
                };
                self.values.push(sess.wide_integer(value));
                self.depths.push(0);
            }
            NodeKind::Symbol => {
                let v = self.resolve(sess, id)?;
                // Bound and defined Booleans are literals, never compound.
                self.depths.push(u32::from(v.sort() == Sort::Bool));
                self.values.push(v);
            }
            NodeKind::List => {
                let head = node.data;
                if head == NONE {
                    return Err(self.at(Refusal::Malformed("term"), id));
                }
                let sym = self.symbol(&mut sess.syms, head)?;
                let first_arg = self.node(head).next;
                match sess.syms.name(sym) {
                    "let" => {
                        let bindings = first_arg;
                        let body = if bindings == NONE {
                            NONE
                        } else {
                            self.node(bindings).next
                        };
                        if body == NONE || self.node(body).next != NONE {
                            return Err(self.at(Refusal::Malformed("let"), id));
                        }
                        let pairs = self.list_children(bindings)?;
                        self.scratch.clear();
                        for p in pairs {
                            let pair = self.list_children(p)?;
                            let [_, expr] = pair[..] else {
                                return Err(self.at(Refusal::Malformed("let binding"), p));
                            };
                            self.scratch.push(expr);
                        }
                        self.frames.push(Frame::Bind {
                            bindings,
                            count: self.scratch.len() as u32,
                            body,
                        });
                        for &e in self.scratch.iter().rev() {
                            self.frames.push(Frame::Eval(e));
                        }
                    }
                    "!" => {
                        if first_arg == NONE {
                            return Err(self.at(Refusal::Malformed("annotation"), id));
                        }
                        self.frames.push(Frame::Eval(first_arg));
                    }
                    _ => {
                        let op = op(&sess.syms, sym).map_err(|r| self.at(r, head))?;
                        self.scratch.clear();
                        let mut a = first_arg;
                        while a != NONE {
                            self.scratch.push(a);
                            a = self.node(a).next;
                        }
                        self.frames.push(Frame::Apply {
                            op,
                            argc: self.scratch.len() as u32,
                            node: id,
                        });
                        for &a in self.scratch.iter().rev() {
                            self.frames.push(Frame::Eval(a));
                        }
                    }
                }
            }
            _ => return Err(self.at(Refusal::UnsupportedLiteral, id)),
        }
        Ok(())
    }

    fn resolve(&mut self, sess: &mut SmtSession, id: u32) -> Result<Value, SmtError> {
        let sym = self.symbol(&mut sess.syms, id)?;
        if let Some(&slot) = self.env.get(sym as usize) {
            if slot != NONE && slot as usize >= self.barriers.last().map_or(0, |b| b.0) {
                return Ok(self.bound[slot as usize].clone());
            }
        }
        Ok(match sess.syms.meaning(sym) {
            Meaning::Const {
                term,
                sort: Sort::Int,
            } => Value::I(LinearExpr::term(*term, 1)),
            Meaning::Const {
                term,
                sort: Sort::Bool,
            } => Value::B(bool_atom(*term)),
            Meaning::Def(v) => v.clone(),
            _ => match sess.syms.name(sym) {
                "true" => Value::B(Formula::True),
                "false" => Value::B(Formula::False),
                name => return Err(self.at(Refusal::Undeclared(name.into()), id)),
            },
        })
    }

    fn bind(&mut self, sym: u32, v: Value) {
        if self.env.len() <= sym as usize {
            self.env.resize(sym as usize + 1, NONE);
        }
        let slot = self.bound.len() as u32;
        self.bound.push(v);
        self.shadow.push((sym, self.env[sym as usize]));
        self.env[sym as usize] = slot;
    }

    /// Close bindings until `depth` remain.
    fn unwind(&mut self, depth: usize) {
        while self.bound.len() > depth {
            self.bound.pop();
            if let Some((sym, prev)) = self.shadow.pop() {
                self.env[sym as usize] = prev;
            }
        }
    }

    /// Replace a compound formula by a proxy atom whose definition is pending.
    pub(super) fn share(&mut self, sess: &mut SmtSession, v: Value) -> Value {
        match v {
            Value::B(f) if !is_literal(&f) => {
                let p = sess.fresh_term(format!("@b{}", sess.terms.len()));
                let atom = bool_atom(p);
                self.pending.push(iff(atom.clone(), f));
                Value::B(atom)
            }
            v => v,
        }
    }

    fn shared_formula(&mut self, sess: &mut SmtSession, f: Formula) -> Formula {
        match self.share(sess, Value::B(f)) {
            Value::B(f) => f,
            Value::I(_) => unreachable!("share keeps the sort"),
        }
    }

    /// A plain term id for a function argument.
    fn term(&mut self, sess: &mut SmtSession, v: Value) -> Result<u32, Refusal> {
        Ok(match v {
            Value::I(mut lin) => {
                if sess.needs_wide_operands() {
                    if let Some(n) = sess.wide_value(&lin) {
                        lin = sess.wide_constant(n)?;
                    }
                }
                if lin.is_constant() && lin.constant == 0 {
                    return Ok(0);
                }
                if let Some(t) = lin.single_term() {
                    return Ok(t);
                }
                let k = sess.fresh_term(format!("@k{}", sess.terms.len()));
                self.pending.push(equal(sess, k, lin)?);
                k
            }
            Value::B(f) => {
                let f = self.shared_formula(sess, f);
                let k = sess.fresh_term(format!("@k{}", sess.terms.len()));
                self.pending
                    .push(implies(f.clone(), equal(sess, k, LinearExpr::constant(1))?));
                self.pending
                    .push(implies(not(f), equal(sess, k, LinearExpr::constant(0))?));
                k
            }
        })
    }

    /// A fresh term `k` for `ite(c, t, e)`, with `c => k = t` and
    /// `!c => k = e` pending; `equalities(k)` gives `k = t` and `k = e`.
    fn ite_term(
        &mut self,
        sess: &mut SmtSession,
        c: &Formula,
        equalities: impl FnOnce(u32, &mut SmtSession) -> Result<(Formula, Formula), Refusal>,
    ) -> Result<u32, Refusal> {
        let k = sess.fresh_term(format!("@k{}", sess.terms.len()));
        let (then, other) = equalities(k, sess)?;
        self.pending.push(implies(c.clone(), then));
        self.pending.push(implies(not(c.clone()), other));
        Ok(k)
    }

    /// Apply `op` to evaluated arguments whose formula depths are
    /// `self.depths[base..]`, giving the value and its depth. A macro
    /// application schedules its body instead and returns `None`; the body
    /// pushes the value.
    fn apply(
        &mut self,
        sess: &mut SmtSession,
        op: Op,
        mut args: Vec<Value>,
        base: usize,
        node: u32,
    ) -> Result<Option<(Value, u32)>, SmtError> {
        let n = args.len();
        // A connective nests its arguments, so one near the depth limit is
        // first replaced by a proxy atom; lowered formulas stay shallow
        // enough for the recursive passes over them.
        let mut deepest = 0;
        if matches!(op, Op::Not | Op::And | Op::Or | Op::Implies | Op::Ite) {
            for (i, v) in args.iter_mut().enumerate() {
                let d = self.depths[base + i];
                if flattens(op, v) {
                    // Its items join this connective's, one level up.
                    deepest = deepest.max(d - 1);
                } else if d + 4 > MAX_DEPTH {
                    let deep = std::mem::replace(v, Value::B(Formula::True));
                    *v = self.share(sess, deep);
                } else {
                    deepest = deepest.max(d);
                }
            }
        }
        let mut implies_depth = 0;
        let fold = self.simplify;
        let off = (node & POOL == 0).then(|| self.rd.node(node).start);
        let at = move |reason| SmtError {
            reason,
            offset: off,
            output: Vec::new(),
        };
        let bools = |args: Vec<Value>| -> Result<Vec<Formula>, SmtError> {
            args.into_iter()
                .map(|v| match v {
                    Value::B(f) => Ok(f),
                    Value::I(_) => Err(at(Refusal::SortMismatch("Boolean argument"))),
                })
                .collect()
        };
        let ints = |args: Vec<Value>| -> Result<Vec<LinearExpr>, SmtError> {
            args.into_iter()
                .map(|v| match v {
                    Value::I(l) => Ok(l),
                    Value::B(_) => Err(at(Refusal::SortMismatch("integer argument"))),
                })
                .collect()
        };
        let arity = |ok: bool, what: &str| {
            if ok {
                Ok(())
            } else {
                Err(at(Refusal::Arity(what.into())))
            }
        };
        let value = match op {
            Op::Not => {
                arity(n == 1, "not")?;
                Value::B(not(bools(args)?.remove(0)))
            }
            Op::And | Op::Or => {
                // `and` of `and` (and `or` of `or`) is flattened, so a nested
                // chain stays one level deep.
                let mut items = Vec::with_capacity(n);
                for mut f in bools(args)? {
                    match &mut f {
                        Formula::And { items: inner } if matches!(op, Op::And) => {
                            items.append(inner)
                        }
                        Formula::Or { items: inner } if matches!(op, Op::Or) => items.append(inner),
                        _ => items.push(f),
                    }
                }
                Value::B(if matches!(op, Op::And) {
                    Formula::And { items }
                } else {
                    Formula::Or { items }
                })
            }
            Op::Implies => {
                arity(n >= 2, "=>")?;
                let mut fs = bools(args)?;
                // The argument depths, read from the last.
                let mut top = self.depths.len();
                let mut acc = fs.pop().unwrap_or(Formula::True);
                let mut acc_depth = pop_depth(&self.depths, base, &mut top).min(deepest);
                while let Some(f) = fs.pop() {
                    if acc_depth + 2 > MAX_DEPTH {
                        acc = self.shared_formula(sess, acc);
                        acc_depth = 1;
                    }
                    let d = pop_depth(&self.depths, base, &mut top).min(deepest);
                    acc = implies(f, acc);
                    acc_depth = 1 + acc_depth.max(d);
                }
                implies_depth = acc_depth;
                Value::B(acc)
            }
            Op::Ite => {
                arity(n == 3, "ite")?;
                let mut it = args.into_iter();
                let (Some(Value::B(c)), Some(t), Some(e)) = (it.next(), it.next(), it.next())
                else {
                    return Err(at(Refusal::SortMismatch("ite condition")));
                };
                let c = self.shared_formula(sess, c);
                match (t, e) {
                    (Value::B(t), Value::B(e)) => {
                        sess.census.bool_ite();
                        Value::B(Formula::And {
                            items: vec![implies(c.clone(), t), implies(not(c), e)],
                        })
                    }
                    (Value::I(t), Value::I(e)) if !self.simplify => Value::I(LinearExpr::term(
                        self.ite_term(sess, &c, |k, sess| {
                            Ok((equal(sess, k, t)?, equal(sess, k, e)?))
                        })
                        .map_err(at)?,
                        1,
                    )),
                    (Value::I(t), Value::I(e)) => {
                        // An `ite` of the same condition literal and branch
                        // forms as an earlier one is the same term.
                        let key = (c, t, e);
                        let k = match sess.ite_ids.get(&key) {
                            Some(&k) => k,
                            None => {
                                // The key keeps the branch forms, so the
                                // definitions read them in place.
                                let (c, t, e) = &key;
                                let k = self
                                    .ite_term(sess, c, |k, sess| {
                                        Ok((equal_to(sess, k, t)?, equal_to(sess, k, e)?))
                                    })
                                    .map_err(at)?;
                                sess.ite_ids.insert(key, k);
                                k
                            }
                        };
                        Value::I(LinearExpr::term(k, 1))
                    }
                    _ => return Err(at(Refusal::SortMismatch("ite branches"))),
                }
            }
            Op::Eq | Op::Distinct => {
                arity(
                    n >= 2,
                    if matches!(op, Op::Eq) {
                        "="
                    } else {
                        "distinct"
                    },
                )?;
                let eq = matches!(op, Op::Eq);
                if args[0].sort() == Sort::Bool {
                    let mut fs = Vec::with_capacity(n);
                    for f in bools(args)? {
                        fs.push(self.shared_formula(sess, f));
                    }
                    if eq {
                        let items = fs
                            .windows(2)
                            .map(|w| iff(w[0].clone(), w[1].clone()))
                            .collect();
                        Value::B(Formula::And { items })
                    } else if n == 2 {
                        let [a, b] = <[Formula; 2]>::try_from(fs)
                            .map_err(|_| at(Refusal::Malformed("distinct")))?;
                        Value::B(not(iff(a, b)))
                    } else {
                        // Three or more pairwise distinct Booleans cannot exist.
                        Value::B(Formula::False)
                    }
                } else {
                    let ls = ints(args)?;
                    let mut items = Vec::new();
                    if eq {
                        sess.census.int_equality(&ls);
                        for w in ls.windows(2) {
                            items.push(
                                build_comparison(sess, Op::Eq, w[0].clone(), w[1].clone(), fold)
                                    .map_err(at)?,
                            );
                        }
                    } else {
                        // One formula per pair: refuse before building more
                        // pairs than a check could ever hold.
                        if n * (n - 1) / 2 > MAX_FORMULA_NODES {
                            return Err(at(Refusal::NodeCapacity("distinct")));
                        }
                        for i in 0..n {
                            for j in i + 1..n {
                                items.push(
                                    build_comparison(
                                        sess,
                                        Op::Distinct,
                                        ls[i].clone(),
                                        ls[j].clone(),
                                        fold,
                                    )
                                    .map_err(at)?,
                                );
                            }
                        }
                    }
                    Value::B(conj(items))
                }
            }
            Op::Le | Op::Lt | Op::Ge | Op::Gt => {
                if n < 2 {
                    let sym = self.symbol(&mut sess.syms, self.node(node).data)?;
                    return Err(at(Refusal::Arity(sess.syms.name(sym).into())));
                }
                let ls = ints(args)?;
                let items = ls
                    .windows(2)
                    .map(|w| build_comparison(sess, op, w[0].clone(), w[1].clone(), fold))
                    .collect::<Result<_, _>>()
                    .map_err(at)?;
                Value::B(conj(items))
            }
            Op::Add => {
                let mut acc = LinearExpr::default();
                for l in ints(args)? {
                    acc.add_assign(&l).map_err(at)?;
                }
                sess.wide_integer(acc)
            }
            Op::Sub => {
                arity(n >= 1, "-")?;
                let mut ls = ints(args)?.into_iter();
                let mut acc = ls.next().unwrap_or_default();
                if n == 1 {
                    acc.negate().map_err(at)?;
                }
                for mut l in ls {
                    l.negate().map_err(at)?;
                    acc.add_assign(&l).map_err(at)?;
                }
                sess.wide_integer(acc)
            }
            Op::Mul => {
                arity(n >= 2, "*")?;
                let mut ls = ints(args)?.into_iter();
                let mut acc = ls.next().unwrap_or_default();
                for l in ls {
                    if acc.coeffs.is_empty() {
                        let mut l = l;
                        l.scale(acc.constant).map_err(at)?;
                        acc = l;
                    } else if l.coeffs.is_empty() {
                        acc.scale(l.constant).map_err(at)?;
                    } else if let Some(n) = sess.wide_value(&acc) {
                        acc = sess
                            .wide_scale(&l.coeffs, BigInt::from(l.constant), n)
                            .map_err(at)?;
                    } else if let Some(n) = sess.wide_value(&l) {
                        acc = sess
                            .wide_scale(&acc.coeffs, BigInt::from(acc.constant), n)
                            .map_err(at)?;
                    } else {
                        return Err(at(Refusal::Nonlinear));
                    }
                }
                sess.wide_integer(acc)
            }
            Op::Func(sym, ar, sort, slot) => {
                arity(ar as usize == n, sess.syms.name(sym))?;
                let kinds = sess.census.arguments(&args);
                let mut ids = Vec::with_capacity(n);
                for v in args {
                    ids.push(self.term(sess, v).map_err(at)?);
                }
                let app = sess.intern_app(sym, ids);
                sess.census.application(app, slot, kinds);
                match sort {
                    Sort::Int => Value::I(LinearExpr::term(app, 1)),
                    Sort::Bool => Value::B(bool_atom(app)),
                }
            }
            Op::Macro(m) => {
                // A template body may apply only templates defined before it,
                // so expansion cannot recurse.
                if self.barriers.last().is_some_and(|b| m >= b.1) {
                    let name = sess.syms.name(self.templates.macros[m as usize].name);
                    return Err(at(Refusal::RecursiveDefinition(name.into())));
                }
                let t = &self.templates.macros[m as usize];
                let (body, sort) = (t.body, t.sort);
                arity(t.params.len() == n, "define-fun application")?;
                for ((_, sort), v) in t.params.iter().zip(&args) {
                    if v.sort() != *sort {
                        return Err(at(Refusal::SortMismatch("define-fun argument")));
                    }
                }
                let args: Vec<_> = args.into_iter().map(|v| self.share(sess, v)).collect();
                let key = (m, args);
                let (args, key) = if self.simplify {
                    // Hits skip the body's census notes. Specialized classes
                    // forbid bit::MACRO, except constant-false routing. Toggling
                    // global declarations inside a scope can wrongly drop that
                    // bit on pop; census restoration still needs repair.
                    if let Some((value, depth)) = sess.template_values.get(&key) {
                        return Ok(Some((value.clone(), *depth)));
                    }
                    (key.1.clone(), Some(key))
                } else {
                    (key.1, None)
                };
                self.barriers.push((self.bound.len(), m, key));
                let params = self.templates.macros[m as usize].params.clone();
                for ((sym, _), v) in params.into_iter().zip(args) {
                    self.bind(sym, v);
                }
                self.frames.push(Frame::End {
                    count: n as u32,
                    body_sort: Some(sort),
                });
                self.frames.push(Frame::Eval(body));
                return Ok(None);
            }
        };
        let bool_result = value.sort() == Sort::Bool;
        let depth = match op {
            Op::Not | Op::And | Op::Or => 1 + deepest,
            Op::Implies => implies_depth,
            Op::Ite if bool_result => 3 + deepest.max(1),
            Op::Eq | Op::Distinct | Op::Le | Op::Lt | Op::Ge | Op::Gt if bool_result => 4,
            Op::Func(..) if bool_result => 1,
            _ => 0,
        };
        Ok(Some((value, depth)))
    }
}

/// Deepest formula nesting lowering builds; deeper subformulas are shared
/// through proxy atoms.
const MAX_DEPTH: u32 = 1024;
/// Frames one script may run: a constant plus a multiple of the script's
/// and earlier templates' nodes, so template expansion, exponential or
/// repeated, ends in a refusal.
const EXPANSION_BASE: u64 = 1 << 20;
const EXPANSION_FACTOR: u64 = 64;
/// Frames between deadline checks.
const DEADLINE_FRAMES: u64 = 4096;

/// The depth below `top` among `depths[base..top]`, moving `top` down, or 1
/// when none is left.
fn pop_depth(depths: &[u32], base: usize, top: &mut usize) -> u32 {
    if *top > base {
        *top -= 1;
        depths[*top]
    } else {
        1
    }
}

/// Whether `op` absorbs argument `v` by flattening: an `and` argument of
/// `and`, or an `or` argument of `or`.
fn flattens(op: Op, v: &Value) -> bool {
    matches!(
        (op, v),
        (Op::And, Value::B(Formula::And { .. })) | (Op::Or, Value::B(Formula::Or { .. }))
    )
}

/// The operator named by session symbol `sym`.
fn op(syms: &Symbols, sym: u32) -> Result<Op, Refusal> {
    let name = syms.name(sym);
    Ok(match name {
        "not" => Op::Not,
        "and" => Op::And,
        "or" => Op::Or,
        "=>" => Op::Implies,
        "ite" => Op::Ite,
        "=" => Op::Eq,
        "distinct" => Op::Distinct,
        "<=" => Op::Le,
        "<" => Op::Lt,
        ">=" => Op::Ge,
        ">" => Op::Gt,
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "div" | "mod" | "abs" | "/" | "to_real" | "to_int" | "is_int" => {
            return Err(Refusal::UnsupportedOperator(name.into()))
        }
        _ => match *syms.meaning(sym) {
            Meaning::Macro(m) => Op::Macro(m),
            Meaning::Func { arity, sort, slot } => Op::Func(sym, arity, sort, slot),
            _ => return Err(Refusal::Undeclared(name.into())),
        },
    })
}

/// Names lowering gives a fixed meaning; a script may not declare them.
pub(super) fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "true"
            | "false"
            | "not"
            | "and"
            | "or"
            | "=>"
            | "ite"
            | "="
            | "distinct"
            | "<="
            | "<"
            | ">="
            | ">"
            | "+"
            | "-"
            | "*"
            | "div"
            | "mod"
            | "abs"
            | "/"
            | "to_real"
            | "to_int"
            | "is_int"
            | "let"
            | "!"
            | "Int"
            | "Bool"
    )
}

/// Session id of reader symbol `r`, interning its spelling on first use.
fn session_sym(map: &mut [u32], rd: &Reader, src: &[u8], syms: &mut Symbols, r: u32) -> u32 {
    let s = map[r as usize];
    if s != NONE {
        return s;
    }
    let s = syms.intern(rd.symbol(src, r));
    map[r as usize] = s;
    s
}

fn is_literal(f: &Formula) -> bool {
    match f {
        Formula::True | Formula::False | Formula::Atom { .. } => true,
        Formula::Not { inner } => matches!(**inner, Formula::Atom { .. }),
        _ => false,
    }
}

/// The atom `v >= 1`, written `0 - v <= -1`.
fn bool_atom(v: u32) -> Formula {
    Formula::Atom {
        atom: Atom::DiffLe {
            lhs: 0,
            rhs: v,
            bound: -1,
        },
    }
}

fn not(f: Formula) -> Formula {
    Formula::Not { inner: Box::new(f) }
}

fn implies(lhs: Formula, rhs: Formula) -> Formula {
    Formula::Implies {
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn iff(a: Formula, b: Formula) -> Formula {
    Formula::And {
        items: vec![implies(a.clone(), b.clone()), implies(b, a)],
    }
}

fn conj(mut items: Vec<Formula>) -> Formula {
    if items.len() == 1 {
        items.remove(0)
    } else {
        Formula::And { items }
    }
}

/// The formula `k = lin`, read from `lin` without copying it.
fn equal_to(sess: &mut SmtSession, k: u32, lin: &LinearExpr) -> Result<Formula, Refusal> {
    let mut diff = LinearExpr::term(k, 1);
    diff.sub_assign(lin)?;
    build_comparison(sess, Op::Eq, diff, LinearExpr::default(), false)
}

/// The formula `k = lin`.
fn equal(sess: &mut SmtSession, k: u32, lin: LinearExpr) -> Result<Formula, Refusal> {
    build_comparison(sess, Op::Eq, LinearExpr::term(k, 1), lin, false)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct LinearExpr {
    pub(super) coeffs: BTreeMap<u32, i64>,
    pub(super) constant: i64,
}

impl LinearExpr {
    pub(super) fn constant(c: i64) -> Self {
        Self {
            coeffs: BTreeMap::new(),
            constant: c,
        }
    }
    /// Whether the expression is a constant.
    pub(super) fn is_constant(&self) -> bool {
        self.coeffs.is_empty()
    }
    /// The constant part.
    pub(super) fn constant_part(&self) -> i64 {
        self.constant
    }
    /// The term `t` when the expression is exactly `t`.
    pub(super) fn single_term(&self) -> Option<u32> {
        match self.coeffs.iter().next() {
            Some((&t, &1)) if self.constant == 0 && self.coeffs.len() == 1 => Some(t),
            _ => None,
        }
    }
    /// Whether the expression is exactly the term `t`.
    pub(super) fn is_term(&self, t: u32) -> bool {
        self.constant == 0 && self.coeffs.len() == 1 && self.coeffs.get(&t) == Some(&1)
    }
    pub(super) fn term(id: u32, coeff: i64) -> Self {
        let mut coeffs = BTreeMap::new();
        if id != 0 && coeff != 0 {
            coeffs.insert(id, coeff);
        }
        Self {
            coeffs,
            constant: 0,
        }
    }
    // Every operation is checked: a value outside `i64` is refused, never
    // wrapped.
    pub(super) fn add_assign(&mut self, other: &Self) -> Result<(), Refusal> {
        self.constant = checked(self.constant.checked_add(other.constant))?;
        for (&t, &c) in &other.coeffs {
            let e = self.coeffs.entry(t).or_insert(0);
            *e = checked(e.checked_add(c))?;
        }
        self.coeffs.retain(|_, &mut c| c != 0);
        Ok(())
    }
    /// Subtract `other`. From a single term with coefficient 1, as in
    /// [`equal_to`], it refuses exactly where negating `other` and adding it
    /// would: both fail when a coefficient or the constant of `other` is
    /// `i64::MIN`, or when the term's own coefficient in `other` is
    /// `i64::MIN + 1`.
    pub(super) fn sub_assign(&mut self, other: &Self) -> Result<(), Refusal> {
        self.constant = checked(self.constant.checked_sub(other.constant))?;
        for (&t, &c) in &other.coeffs {
            let e = self.coeffs.entry(t).or_insert(0);
            *e = checked(e.checked_sub(c))?;
        }
        self.coeffs.retain(|_, &mut c| c != 0);
        Ok(())
    }
    fn negate(&mut self) -> Result<(), Refusal> {
        self.constant = checked(self.constant.checked_neg())?;
        for c in self.coeffs.values_mut() {
            *c = checked(c.checked_neg())?;
        }
        Ok(())
    }
    fn scale(&mut self, k: i64) -> Result<(), Refusal> {
        self.constant = checked(self.constant.checked_mul(k))?;
        for c in self.coeffs.values_mut() {
            *c = checked(c.checked_mul(k))?;
        }
        self.coeffs.retain(|_, &mut c| c != 0);
        Ok(())
    }
}

fn checked(v: Option<i64>) -> Result<i64, Refusal> {
    v.ok_or(Refusal::Overflow)
}

pub(super) fn make_le(coeffs: &BTreeMap<u32, i64>, bound: i64) -> Formula {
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

/// The formula `lhs op rhs`. With `fold`, a comparison whose sides differ by
/// a constant is that constant comparison's value, `True` or `False`.
fn build_comparison(
    sess: &mut SmtSession,
    op: Op,
    mut lhs: LinearExpr,
    mut rhs: LinearExpr,
    fold: bool,
) -> Result<Formula, Refusal> {
    if sess.needs_wide_operands() {
        sess.wide_operands(&mut lhs, &mut rhs, fold)?;
    }
    let mut neg_rhs = rhs;
    neg_rhs.negate()?;
    lhs.add_assign(&neg_rhs)?;
    if fold && lhs.coeffs.is_empty() {
        // `lhs op rhs` is `c op 0` for the difference `c`.
        let c = lhs.constant;
        let holds = match op {
            Op::Le => c <= 0,
            Op::Lt => c < 0,
            Op::Ge => c >= 0,
            Op::Gt => c > 0,
            Op::Eq => c == 0,
            Op::Distinct => c != 0,
            _ => unreachable!("comparison operators are fixed by `op`"),
        };
        return Ok(if holds { Formula::True } else { Formula::False });
    }
    // Now `lhs.coeffs <= -lhs.constant` corresponds to original `lhs <= rhs`.
    let bound = checked(lhs.constant.checked_neg())?;
    let mut neg = lhs.clone();
    neg.negate()?;
    let neg_coeffs = neg.coeffs;
    let below = || checked(bound.checked_sub(1));
    let neg_bound = || checked(bound.checked_neg());
    let neg_below = || checked(bound.checked_neg().and_then(|b| b.checked_sub(1)));

    let mut le = |coeffs: &BTreeMap<u32, i64>, bound| sess.wide_le(coeffs, bound);
    Ok(match op {
        Op::Le => le(&lhs.coeffs, bound)?,
        Op::Lt => le(&lhs.coeffs, below()?)?,
        Op::Ge => le(&neg_coeffs, neg_bound()?)?,
        Op::Gt => le(&neg_coeffs, neg_below()?)?,
        Op::Eq | Op::Distinct => {
            let pairs: Vec<(u32, i64)> = lhs
                .coeffs
                .iter()
                .filter(|&(_, &c)| c != 0)
                .map(|(&t, &c)| (t, c))
                .collect();
            if bound == 0 {
                match pairs.as_slice() {
                    [(u, 1), (v, -1)] | [(v, -1), (u, 1)] => {
                        return Ok(Formula::Atom {
                            atom: if matches!(op, Op::Eq) {
                                Atom::Eq { lhs: *u, rhs: *v }
                            } else {
                                Atom::Neq { lhs: *u, rhs: *v }
                            },
                        });
                    }
                    [(u, 1)] | [(u, -1)] => {
                        return Ok(Formula::Atom {
                            atom: if matches!(op, Op::Eq) {
                                Atom::Eq { lhs: *u, rhs: 0 }
                            } else {
                                Atom::Neq { lhs: *u, rhs: 0 }
                            },
                        });
                    }
                    _ => {}
                }
            }
            if matches!(op, Op::Eq) {
                Formula::And {
                    items: vec![le(&lhs.coeffs, bound)?, le(&neg_coeffs, neg_bound()?)?],
                }
            } else {
                Formula::Or {
                    items: vec![le(&lhs.coeffs, below()?)?, le(&neg_coeffs, neg_below()?)?],
                }
            }
        }
        _ => unreachable!(),
    })
}

#[cfg(test)]
mod tests;
