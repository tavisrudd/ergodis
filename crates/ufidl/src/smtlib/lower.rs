//! Iterative lowering of SMT-LIB2 terms into `QF_UFLIA` formulas.
//!
//! [`Lowering::lower`] walks the reader's node pool, or a `define-fun`
//! template's copy of it, with an explicit frame stack and a value stack; it
//! never recurses over the input. `let` bindings live in a table indexed by
//! session symbol ids with a shadow stack for scopes. A binding to a
//! compound formula is shared through a fresh proxy atom and its definition,
//! so formulas that reuse bindings stay linear in the input. Lowering still builds the boxed [`Formula`] tree and allocates.
//!
//! Every lowered [`Value`] knows its sort, and [`Lowering::check`] checks an
//! application's arguments once, before it is built. A `define-fun` body is
//! checked when it is defined, by the same walk with nothing built.
//!
//! Encodings, each equisatisfiable with its source:
//! - a Boolean constant or Boolean-valued application `b` is the atom
//!   `v >= 1` over an integer term `v`;
//! - a Boolean passed to a function is first replaced by a fresh term `k` with
//!   `b => k = 1` and `!b => k = 0`, so congruence sees only 0 and 1;
//! - an integer `ite` is a fresh term `k` with `c => k = t` and `!c => k = e`;
//! - a function argument that is not a plain term is a fresh term equal to it;
//! - an uninterpreted sort is represented by the integers. The sort check
//!   leaves only equality, `ite` and functions on it, and a formula without
//!   quantifiers cannot bound a sort's size: adding elements to a model
//!   changes no term it reads. So it has a model exactly when it has one
//!   over the integers.

use super::needed::Definition;
use super::reader::{Node, NodeKind, Reader, NONE};
use super::refusal::{AppliedFunction, ArityMismatch, Refusal, Refused, SortMismatch};
use super::symbols::{Meaning, Symbols, Template, Templates, POOL};
use super::wide::Arith;
use super::SmtSession;
use crate::contract::{Atom, Formula, UfidlError, MAX_APP_ARITY, MAX_FORMULA_NODES};
use num_bigint::BigInt;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sort {
    Int,
    Bool,
    /// An uninterpreted sort, by its index in the session's symbols.
    Declared(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Value {
    B(Formula),
    I(LinearExpr),
    /// A term of a declared sort, as `(sort, term)`.
    U(u32, u32),
}

pub(super) type TemplateKey = (u32, Vec<Value>);

impl Value {
    pub(super) fn sort(&self) -> Sort {
        match self {
            Value::B(_) => Sort::Bool,
            Value::I(_) => Sort::Int,
            Value::U(sort, _) => Sort::Declared(*sort),
        }
    }

    /// The value of `sort` that term `term` represents.
    fn of_term(sort: Sort, term: u32) -> Self {
        match sort {
            Sort::Int => Value::I(LinearExpr::term(term, 1)),
            Sort::Bool => Value::B(bool_atom(term)),
            Sort::Declared(s) => Value::U(s, term),
        }
    }

    /// Some value of `sort`, where only the sort is read.
    fn placeholder(sort: Sort) -> Self {
        match sort {
            Sort::Int => Value::I(LinearExpr::default()),
            Sort::Bool => Value::B(Formula::True),
            Sort::Declared(s) => Value::U(s, 0),
        }
    }

    /// The formula of a value whose sort was checked to be Boolean.
    pub(super) fn formula(self) -> Formula {
        match self {
            Value::B(f) => f,
            _ => unreachable!("the sort check admits only a Boolean"),
        }
    }

    /// The integer form of a value whose sort was checked not to be Boolean.
    fn linear(self) -> LinearExpr {
        match self {
            Value::I(l) => l,
            Value::U(_, term) => LinearExpr::term(term, 1),
            Value::B(_) => unreachable!("the sort check admits no Boolean"),
        }
    }
}

fn formulas(args: Vec<Value>) -> impl DoubleEndedIterator<Item = Formula> {
    args.into_iter().map(Value::formula)
}

fn linears(args: Vec<Value>) -> impl ExactSizeIterator<Item = LinearExpr> {
    args.into_iter().map(Value::linear)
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
    /// Checked like the others, and refused where they would be lowered: a
    /// template that is never applied may use them.
    Div,
    Mod,
    Abs,
    /// A declared function: session symbol, signature index, result sort and
    /// census slot.
    Func(u32, u32, Sort, u32),
    /// A `define-fun` template index.
    Macro(u32),
}

const _: () = assert!(std::mem::size_of::<Op>() == 24 && std::mem::align_of::<Op>() == 8);

/// What an operator takes and gives.
pub(super) struct Operands {
    /// The fewest and the most arguments.
    pub(super) least: usize,
    pub(super) most: usize,
    /// The sort of each argument, or nothing when they share any one sort.
    pub(super) sort: Option<Sort>,
    result: Sort,
    /// Whether it can be lowered.
    pub(super) supported: bool,
}

impl Op {
    /// What an operator takes whose arguments all have one sort. `ite` and
    /// functions have none.
    #[inline(always)]
    fn operands(self) -> Option<Operands> {
        const MANY: usize = usize::MAX;
        use Sort::{Bool, Int};
        // The standard wants two arguments of `and`, `or`, `+` and `*`;
        // generators often write one, which is the result. `-` negates one.
        let (least, most, sort, result) = match self {
            Op::And | Op::Or => (1, MANY, Some(Bool), Bool),
            Op::Not => (1, 1, Some(Bool), Bool),
            Op::Implies => (2, MANY, Some(Bool), Bool),
            Op::Eq | Op::Distinct => (2, MANY, None, Bool),
            Op::Le | Op::Lt | Op::Ge | Op::Gt => (2, MANY, Some(Int), Bool),
            Op::Add | Op::Sub | Op::Mul => (1, MANY, Some(Int), Int),
            Op::Div => (2, MANY, Some(Int), Int),
            Op::Mod => (2, 2, Some(Int), Int),
            Op::Abs => (1, 1, Some(Int), Int),
            Op::Ite | Op::Func(..) | Op::Macro(_) => return None,
        };
        Some(Operands {
            least,
            most,
            sort,
            result,
            supported: !matches!(self, Op::Div | Op::Mod | Op::Abs),
        })
    }
}

/// What the operator `name` takes, as [`Op::operands`] has it.
pub(super) fn operands(syms: &Symbols, name: &str) -> Option<Operands> {
    op(syms, name, NONE).ok()?.operands()
}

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
    /// Leave a labelled term, and set [`Lowering::closed`] back to `outer`.
    Unlabel {
        outer: u32,
    },
}

/// An open application of a template.
#[repr(C)]
struct Barrier {
    /// The binding depth below which the body cannot see `let` names.
    depth: usize,
    template: u32,
    /// The application, read only once its body was refused.
    node: u32,
    /// The application to remember when the body finishes.
    key: Option<TemplateKey>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Barrier>() == 48 && std::mem::align_of::<Barrier>() == 8);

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
    /// How many of the open bindings were open before the innermost labelled
    /// term around the one at hand, which may not use them.
    closed: u32,
    /// `(symbol, previous env entry)` per open binding, parallel to `bound`.
    shadow: Vec<(u32, u32)>,
    /// The open template applications, the one in the script first.
    barriers: Vec<Barrier>,
    frames: Vec<Frame>,
    values: Vec<Value>,
    /// Formula nesting depth of each entry of `values`; integers are 0.
    depths: Vec<u32>,
    /// Frames the script may still run, across all its [`Lowering::lower`]
    /// calls, so template expansion is bounded per script. Each command
    /// adds its share before it runs ([`Lowering::allow`]).
    budget: u64,
    /// Time after which lowering stops with [`Refusal::Deadline`].
    deadline: Option<std::time::Instant>,
    /// Share template applications and integer `ite` terms, and fold
    /// constant comparisons ([`super::SmtOptions::simplify`]).
    simplify: bool,
    scratch: Vec<u32>,
    /// The nodes of the `:named` labels in the term lowered last, outside the
    /// templates it applies.
    labels: Vec<u32>,
    pending: Vec<Definition>,
    /// See [`Lowering::take_undecided`].
    undecided: bool,
    /// Whether each template may be refused where it is used, known only while
    /// terms are checked after a mistake.
    refusable: Vec<bool>,
}

/// What lowering keeps between the parts of one script that is read as it
/// arrives: the session's templates, the session id of each reader symbol,
/// and the frames left to run.
pub(super) struct Carry {
    templates: Templates,
    sym_map: Vec<u32>,
    budget: u64,
}

impl Carry {
    /// The state at the start of a script, with the session's templates.
    pub(super) fn new(templates: Templates) -> Self {
        let budget = EXPANSION_BASE + EXPANSION_FACTOR * templates.nodes.len() as u64;
        Self {
            templates,
            sym_map: Vec::new(),
            budget,
        }
    }

    /// The session's templates, at the end of the script.
    pub(super) fn templates(self) -> Templates {
        self.templates
    }
}

impl<'a> Lowering<'a> {
    /// Lowering of the script that `rd` has read from `src`, continuing
    /// from `carry`.
    pub(super) fn new(
        rd: &'a Reader,
        src: &'a [u8],
        carry: Carry,
        deadline: Option<std::time::Instant>,
        simplify: bool,
    ) -> Self {
        let Carry {
            templates,
            mut sym_map,
            budget,
        } = carry;
        sym_map.resize(rd.symbol_count(), NONE);
        Self {
            rd,
            src,
            templates,
            sym_map,
            env: Vec::new(),
            bound: Vec::new(),
            closed: 0,
            shadow: Vec::new(),
            barriers: Vec::new(),
            frames: Vec::new(),
            values: Vec::new(),
            depths: Vec::new(),
            budget,
            deadline,
            simplify,
            scratch: Vec::new(),
            labels: Vec::new(),
            pending: Vec::new(),
            undecided: false,
            refusable: Vec::new(),
        }
    }

    /// Return what the next part of the script continues from.
    pub(super) fn finish(self) -> Carry {
        Carry {
            templates: self.templates,
            sym_map: self.sym_map,
            budget: self.budget,
        }
    }

    /// Add the frames of `nodes` reader nodes: those of the whole script when
    /// it is read at once, or of each command before it runs when the script
    /// arrives in parts. A part's commands then cannot use the shares of the
    /// text that has not arrived, so a script sent in parts may reach the
    /// limit earlier than the same script read at once.
    pub(super) fn allow(&mut self, nodes: usize) {
        let frames = EXPANSION_FACTOR.saturating_mul(nodes as u64);
        self.budget = self.budget.saturating_add(frames);
    }

    /// Definitions of fresh terms introduced since the last call.
    pub(super) fn take_pending(&mut self) -> Vec<Definition> {
        std::mem::take(&mut self.pending)
    }

    /// Check the body at reader node `body` of a template with parameters
    /// `params` and result sort `sort`, building nothing: every name it uses
    /// has a meaning where it is used, and every sort matches. The body may
    /// not name the template, `name`, itself.
    pub(super) fn check_template(
        &mut self,
        sess: &mut SmtSession,
        name: u32,
        params: &[(u32, Sort)],
        sort: Sort,
        body: u32,
    ) -> Result<(), Refused> {
        self.reset();
        for &(sym, sort) in params {
            self.bind_once(sess, 0, sym, Value::placeholder(sort), NONE)?;
        }
        // The walk visits each node of the body once and expands no
        // template, so it is not charged to the expansion budget.
        let budget = std::mem::replace(&mut self.budget, u64::MAX);
        let checked = self.run::<true, false>(sess, body);
        self.budget = budget;
        match checked {
            Ok(value) => self.expect_sort(&sess.syms, &value, sort, "define-fun body", body),
            Err(e) => Err(self.own_use(&sess.syms, sess.syms.name(name), e)),
        }
    }

    /// The refusal `e` of a template whose parameters are at node `params`. One
    /// that repeats a parameter stopped at it, the last one bound.
    pub(super) fn repeated_parameter(&self, params: u32, mut e: Refused) -> Refused {
        if matches!(e.reason, Refusal::Repeated(_)) && e.node == NONE {
            let params = self.children(self.node(params).data);
            e.node = self.node(params[self.bound.len() - 1]).data;
        }
        e
    }

    /// The refusal `e` of the body of a `define-fun` of `name`, which is
    /// recursion when the undeclared name is its own. A parameter, a `let`
    /// name or an earlier declaration of the same name is what the body means,
    /// not the function.
    pub(super) fn own_use(&self, syms: &Symbols, name: &str, mut e: Refused) -> Refused {
        let own = matches!(&e.reason, Refusal::Undeclared(n) if **n == *name);
        if own && !is_reserved(name) && !self.knows(syms, name) {
            e.reason = Refusal::RecursiveDefinition(name.into());
        }
        e
    }

    /// The sort of the term at reader node `root`, when no mistake is found in
    /// it where lowering stopped. It only reads, so it can follow a refusal. It
    /// gives up on `let`, `!` and defined functions, on operators that are not
    /// supported, and on products of two parts that are not plain numbers.
    pub(super) fn sort_of(&self, syms: &Symbols, root: u32) -> Option<Sort> {
        let end = self.rd.node(root).end;
        let after = (root + 1..self.rd.node_count() as u32).take_while(|&i| self.offset(i) < end);
        // Backwards, the arguments of a list come before it, the first one last.
        let mut values = Vec::new();
        for id in (root..=root + after.count() as u32).rev() {
            let sort = match self.rd.kind(id) {
                NodeKind::Numeral => Sort::Int,
                NodeKind::Symbol if id != root && self.rd.is_head(id) => continue,
                NodeKind::Symbol => self.value_sort(syms, self.symbol_text(id).ok()?)?,
                NodeKind::List => {
                    let items = self.children(self.rd.node(id).data);
                    let (&head, given) = items.split_first()?;
                    let name = self.symbol_text(head).ok()?;
                    // An operator that no formula has used yet has no id.
                    let sym = syms.find(name).unwrap_or(NONE);
                    let hidden = sym != NONE && self.local(sym).is_some();
                    let unknown = |&&id: &&u32| self.kind(id) != NodeKind::Numeral;
                    match op(syms, name, sym).ok()? {
                        Op::Macro(_) => return None,
                        op if op.operands().is_some_and(|takes| !takes.supported) => return None,
                        Op::Func(..) if hidden => return None,
                        Op::Mul if given.iter().filter(unknown).count() > 1 => return None,
                        op => {
                            let mut args = values.split_off(values.len().checked_sub(given.len())?);
                            args.reverse();
                            self.check(syms, op, &args, id).ok()?
                        }
                    }
                }
                _ => return None,
            };
            values.push(Value::placeholder(sort));
        }
        values.pop().map(|value| value.sort())
    }

    /// The sort of the value that `name` stands for where lowering stopped.
    pub(super) fn value_sort(&self, syms: &Symbols, name: &str) -> Option<Sort> {
        let sym = syms.find(name);
        let local = sym.and_then(|sym| self.local(sym));
        local.or(match sym.map(|sym| syms.meaning(sym)) {
            Some(Meaning::Const { sort, .. }) => Some(*sort),
            Some(Meaning::Def(value)) => Some(value.sort()),
            _ => matches!(name, "true" | "false").then_some(Sort::Bool),
        })
    }

    /// Keep the body at reader node `body`, already checked, as a template
    /// and return its index.
    pub(super) fn add_template(
        &mut self,
        syms: &mut Symbols,
        name: u32,
        params: Vec<(u32, Sort)>,
        sort: Sort,
        body: u32,
    ) -> u32 {
        let (rd, src, map) = (self.rd, self.src, &mut self.sym_map);
        let body = self
            .templates
            .copy(rd, src, body, |r| session_sym(map, rd, src, syms, r));
        self.templates.macros.push(Template {
            name,
            params,
            sort,
            body,
        });
        self.templates.macros.len() as u32 - 1
    }

    /// Keep only the signature of a template that is never expanded, and
    /// return its index. `body` is a reader node.
    pub(super) fn add_signature(
        &mut self,
        syms: &mut Symbols,
        name: u32,
        params: Vec<(u32, Sort)>,
        sort: Sort,
        body: u32,
    ) -> u32 {
        let refusable = self.is_refusable(syms, &params, body);
        self.refusable.push(refusable);
        self.templates.macros.push(Template {
            name,
            params,
            sort,
            body: NONE,
        });
        self.templates.macros.len() as u32 - 1
    }

    /// Find which templates of the session may be refused where they are used,
    /// before terms are only checked. Each body is read once.
    pub(super) fn find_refusable(&mut self, syms: &mut Symbols) {
        for index in 0..self.templates.macros.len() {
            let Template { params, body, .. } = &self.templates.macros[index];
            let (params, body) = (params.clone(), *body);
            let refusable = self.is_refusable(syms, &params, body);
            self.refusable.push(refusable);
        }
    }

    /// Whether lowering may refuse the body at node `body`, whose names and
    /// sorts were right where it was defined: it has an operator that is not
    /// supported, a product of parts that are not numbers, a template that may
    /// be refused, or a name that has no meaning now, as after `pop`.
    fn is_refusable(&mut self, syms: &mut Symbols, params: &[(u32, Sort)], body: u32) -> bool {
        let end = self.node(body).end;
        let last = match body & POOL {
            0 => self.rd.node_count() as u32,
            _ => self.templates.nodes.len() as u32 | POOL,
        };
        let inside = |&id: &u32| id == body || self.node(id).start < end;
        let nodes: Vec<u32> = (body..last).take_while(inside).collect();
        nodes.into_iter().any(|id| {
            if self.kind(id) == NodeKind::List && self.node(id).data != NONE {
                let items = self.children(self.node(id).data);
                let open = |&&id: &&u32| self.kind(id) != NodeKind::Numeral;
                let factors = items[1..].iter().filter(open).count();
                let head = self.symbol(syms, items[0]);
                return factors > 1 && head.is_ok_and(|sym| syms.name(sym) == "*");
            }
            let Ok(sym) = self.symbol(syms, id) else {
                return false;
            };
            match syms.meaning(sym) {
                Meaning::Macro(index) => self.refusable.get(*index as usize) != Some(&false),
                Meaning::Free => {
                    let name = syms.name(sym);
                    let supported = is_reserved(name) && !matches!(name, "div" | "mod" | "abs");
                    !supported && params.iter().all(|&(param, _)| param != sym)
                }
                _ => false,
            }
        })
    }

    pub(super) fn template_count(&self) -> usize {
        self.templates.macros.len()
    }

    /// Forget the signatures added after the first `count` templates.
    pub(super) fn forget_templates(&mut self, count: usize) {
        self.refusable.clear();
        self.templates.macros.truncate(count);
    }

    /// The names that the application where lowering stopped rests on: the
    /// templates open there, and every name in the body of the innermost one.
    pub(super) fn expanded_names(&self) -> Vec<u32> {
        let template = |open: &Barrier| &self.templates.macros[open.template as usize];
        let mut names: Vec<u32> = self.barriers.iter().map(|b| template(b).name).collect();
        if let Some(open) = self.barriers.last() {
            let first = template(open).body;
            let end = self.node(first).end;
            // The body is copied without gaps, so its nodes start before its end.
            let nodes = (first..self.templates.nodes.len() as u32 | POOL)
                .take_while(|&id| self.node(id).start < end);
            let symbols = nodes.filter(|&id| self.kind(id) == NodeKind::Symbol);
            names.extend(symbols.map(|id| self.node(id).data));
        }
        names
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

    /// A refusal of the part at node `node`.
    pub(super) fn at(&self, reason: Refusal, node: u32) -> Refused {
        Refused { reason, node }
    }

    /// The part of the script to mark for a refusal at node `node`: that part, or the
    /// application whose expansion reached it in the body of a template.
    pub(super) fn marked(&self, node: u32) -> u32 {
        match self.barriers.first() {
            Some(outermost) if node & POOL != 0 => outermost.node,
            _ => node,
        }
    }

    /// The template whose body holds the refused node `node`, and how many
    /// nodes of the body come before it. Lowering stops in the innermost body.
    pub(super) fn in_body(&self, node: u32) -> Option<(&Template, u32)> {
        let template = &self.templates.macros[self.barriers.last()?.template as usize];
        // A node of the script is less than every node of a template.
        Some((template, node.checked_sub(template.body)?))
    }

    /// Where reader node `id` starts in the script.
    pub(super) fn offset(&self, id: u32) -> u32 {
        self.rd.node(id).start
    }

    /// Refuse `value`, lowered from node `id`, unless its sort is `sort`.
    pub(super) fn expect_sort(
        &self,
        syms: &Symbols,
        value: &Value,
        sort: Sort,
        context: &'static str,
        id: u32,
    ) -> Result<(), Refused> {
        if value.sort() == sort {
            return Ok(());
        }
        Err(self.mismatch(syms, value.sort(), sort, context, None, id))
    }

    /// The refusal of the term at node `id`, of sort `found` where `context`
    /// requires `expected`; `applied` is the function it is an argument of.
    #[cold]
    #[inline(never)]
    fn mismatch(
        &self,
        syms: &Symbols,
        found: Sort,
        expected: Sort,
        context: &'static str,
        applied: Option<AppliedFunction>,
        id: u32,
    ) -> Refused {
        let text = |sort| syms.sort_name(sort).to_string().into();
        let reason = Refusal::SortMismatch(Box::new(SortMismatch {
            context,
            expected: text(expected),
            found: text(found),
            applied,
        }));
        self.at(reason, id)
    }

    /// Check the number and sorts of the evaluated arguments of `op` at node
    /// `node`, and return the sort of the application.
    fn check(&self, syms: &Symbols, op: Op, args: &[Value], node: u32) -> Result<Sort, Refused> {
        let Some(Operands {
            least,
            most,
            sort,
            result,
            ..
        }) = op.operands()
        else {
            return match op {
                Op::Func(_, signature, result, _) => {
                    let params = syms.signature(signature).iter().copied();
                    self.check_params(syms, params, args, node)?;
                    Ok(result)
                }
                Op::Macro(m) => {
                    let t = &self.templates.macros[m as usize];
                    self.check_params(syms, t.params.iter().map(|p| p.1), args, node)?;
                    Ok(t.sort)
                }
                _ => {
                    let [c, t, e] = args else {
                        return Err(self.miscounted(syms, node, 3, 3, args.len()));
                    };
                    if c.sort() != Sort::Bool {
                        return Err(self.misfit(syms, node, 0, c.sort(), Sort::Bool, "condition"));
                    }
                    if e.sort() != t.sort() {
                        return Err(self.misfit(syms, node, 2, e.sort(), t.sort(), "branches"));
                    }
                    Ok(t.sort())
                }
            };
        };
        let sort = sort.unwrap_or_else(|| args.first().map_or(Sort::Bool, Value::sort));
        if args.len() < least || args.len() > most {
            return Err(self.miscounted(syms, node, least, most, args.len()));
        }
        for (i, v) in args.iter().enumerate() {
            if v.sort() != sort {
                return Err(self.misfit(syms, node, i, v.sort(), sort, "argument"));
            }
        }
        Ok(result)
    }

    /// Check the arguments of a declared or defined function.
    fn check_params(
        &self,
        syms: &Symbols,
        params: impl ExactSizeIterator<Item = Sort>,
        args: &[Value],
        node: u32,
    ) -> Result<(), Refused> {
        let n = params.len();
        if args.len() != n {
            return Err(self.miscounted(syms, node, n, n, args.len()));
        }
        for (i, (v, sort)) in args.iter().zip(params).enumerate() {
            if v.sort() != sort {
                return Err(self.misfit(syms, node, i, v.sort(), sort, "argument"));
            }
        }
        Ok(())
    }

    /// The function or operator the application at node `node` names.
    fn applied(&self, syms: &Symbols, node: u32) -> AppliedFunction {
        let head = self.node(node).data;
        let name = match self.symbol_text(head) {
            Ok(name) => name,
            Err(_) => syms.name(self.node(head).data),
        };
        AppliedFunction {
            name: name.into(),
            declared: syms.find(name).and_then(|sym| syms.declared_at(sym)),
        }
    }

    /// The refusal of `found` arguments in the application at node `node`.
    #[cold]
    #[inline(never)]
    fn miscounted(
        &self,
        syms: &Symbols,
        node: u32,
        least: usize,
        most: usize,
        found: usize,
    ) -> Refused {
        let reason = Refusal::Arity(Box::new(ArityMismatch {
            applied: self.applied(syms, node),
            least,
            most: (most != usize::MAX).then_some(most),
            found,
        }));
        self.at(reason, node)
    }

    /// The refusal of the application at node `node` to its `found` arguments.
    #[cold]
    #[inline(never)]
    fn overfull(&self, syms: &Symbols, node: u32, found: usize) -> Refused {
        let applied = Box::new(self.applied(syms, node));
        self.at(Refusal::ArgumentCapacity(applied, found), node)
    }

    /// The refusal of argument `i`, of sort `found`, in the application at
    /// node `node`.
    #[cold]
    #[inline(never)]
    fn misfit(
        &self,
        syms: &Symbols,
        node: u32,
        i: usize,
        found: Sort,
        expected: Sort,
        context: &'static str,
    ) -> Refused {
        let mut id = self.node(self.node(node).data).next;
        for _ in 0..i {
            id = self.node(id).next;
        }
        let applied = Some(self.applied(syms, node));
        self.mismatch(syms, found, expected, context, applied, id)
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

    pub(super) fn list_children(&self, id: u32) -> Result<Vec<u32>, Refused> {
        if self.kind(id) != NodeKind::List {
            return Err(self.at(Refusal::Malformed("list"), id));
        }
        Ok(self.children(self.node(id).data))
    }

    /// Session id of the symbol at node `id`.
    pub(super) fn symbol(&mut self, syms: &mut Symbols, id: u32) -> Result<u32, Refused> {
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
    pub(super) fn symbol_text(&self, id: u32) -> Result<&'a str, Refused> {
        if id & POOL != 0 || self.rd.kind(id) != NodeKind::Symbol {
            return Err(self.at(Refusal::Malformed("symbol"), id));
        }
        std::str::from_utf8(self.rd.symbol(self.src, self.rd.node(id).data))
            .map_err(|_| self.at(Refusal::NotUtf8, id))
    }

    /// The first name in the brackets at reader node `id`, when they apply a
    /// sort to arguments, as `(Array Int Int)` and `(_ BitVec 8)` do. The
    /// sorts of this solver take none.
    pub(super) fn applied_sort(&self, syms: &Symbols, id: u32) -> Option<&'a str> {
        let head = self.rd.node(id).data;
        let applied =
            self.rd.kind(id) == NodeKind::List && head != NONE && self.rd.node(head).next != NONE;
        let name = applied.then(|| self.symbol_text(head).ok()).flatten()?;
        (!syms.is_type(name)).then_some(name)
    }

    /// Whether `name` has a meaning of any kind where lowering stopped.
    pub(super) fn knows(&self, syms: &Symbols, name: &str) -> bool {
        syms.find(name).is_some_and(|sym| {
            self.local(sym).is_some() || !matches!(syms.meaning(sym), Meaning::Free)
        })
    }

    /// The sort of the `let` name or parameter `sym` where lowering stopped.
    pub(super) fn local(&self, sym: u32) -> Option<Sort> {
        self.binding(sym).map(Value::sort)
    }

    /// The `let` names and parameters visible where lowering stopped.
    pub(super) fn locals(&self) -> impl Iterator<Item = u32> + '_ {
        self.shadow.iter().map(|&(sym, _)| sym)
    }

    /// The number of parameters of the defined function `template`.
    pub(super) fn parameters(&self, template: u32) -> usize {
        self.templates.macros[template as usize].params.len()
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

    pub(super) fn numeral(&self, id: u32) -> Result<i64, Refused> {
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

    /// Lower the term at `root` without recursion. With `CHECK`, only look
    /// for a mistake in it, as [`Lowering::run`] does for one that is used. The
    /// check expands no template, so it is not charged to the expansion budget.
    #[inline(always)]
    pub(super) fn lower<const CHECK: bool>(
        &mut self,
        sess: &mut SmtSession,
        root: u32,
    ) -> Result<Value, Refused> {
        self.reset();
        if CHECK {
            let budget = std::mem::replace(&mut self.budget, u64::MAX);
            let checked = self.run::<true, true>(sess, root);
            self.budget = budget;
            return checked;
        }
        self.run::<false, true>(sess, root)
    }

    /// Clear what an earlier term, perhaps refused, left open.
    pub(super) fn reset(&mut self) {
        self.unwind(0);
        self.closed = 0;
        self.barriers.clear();
        self.frames.clear();
        self.values.clear();
        self.depths.clear();
        self.labels.clear();
    }

    /// The labels that the term lowered last gives.
    pub(super) fn take_labels(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.labels)
    }

    /// Lower the term at `root` under the open bindings. With `CHECK`, only
    /// check it: the result is a placeholder of its sort, and the session
    /// gains no terms or definitions. A term that is `USED`, and not kept as a
    /// template, is also checked for what lowering would refuse in it.
    fn run<const CHECK: bool, const USED: bool>(
        &mut self,
        sess: &mut SmtSession,
        root: u32,
    ) -> Result<Value, Refused> {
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
                Frame::Eval(id) => self.eval::<CHECK>(sess, id)?,
                Frame::Apply { op, argc, node } => {
                    let first = self.values.len() - argc as usize;
                    let sort = self.check(&sess.syms, op, &self.values[first..], node)?;
                    // The arguments' depths stay on the stack while `apply`
                    // reads them, so no vector is split off for them.
                    let base = self.depths.len() - argc as usize;
                    let applied = if CHECK {
                        let value = match USED {
                            true => self.applicable(sess, op, sort, first, node)?,
                            false => Value::placeholder(sort),
                        };
                        self.values.truncate(first);
                        Some((value, 0))
                    } else {
                        let args = self.values.split_off(first);
                        self.apply(sess, op, sort, args, base, node)?
                    };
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
                    let first = self.bound.len();
                    for v in vals {
                        let name = self.node(b).data;
                        let sym = self.symbol(&mut sess.syms, name)?;
                        let v = self.share(sess, v);
                        self.bind_once(sess, first, sym, v, name)?;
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
                        self.end_template(sess, sort);
                    }
                }
                Frame::Unlabel { outer } => self.closed = outer,
            }
        }
        self.depths.clear();
        match (self.values.pop(), self.values.is_empty()) {
            (Some(v), true) => Ok(v),
            _ => Err(self.at(internal("a term without one value"), root)),
        }
    }

    /// The refusal of `op`, a `div`, `mod` or `abs`, at node `node`.
    #[cold]
    #[inline(never)]
    fn unsupported(&self, op: Op, node: u32) -> Refused {
        let name = match op {
            Op::Div => "div",
            Op::Mod => "mod",
            _ => "abs",
        };
        let head = self.node(node).data;
        self.at(Refusal::UnsupportedOperator(name.into()), head)
    }

    /// Stand in for [`Lowering::apply`] of `op` to the values from `first` on:
    /// refuse what it is certain to refuse, and give a placeholder. An integer
    /// one is a constant or a term where the result is certainly fixed or not,
    /// and the term [`NONE`] where only computing it would tell.
    fn applicable(
        &mut self,
        sess: &SmtSession,
        op: Op,
        sort: Sort,
        first: usize,
        node: u32,
    ) -> Result<Value, Refused> {
        let args = &self.values[first..];
        let open = |l: &LinearExpr| l.single_term() == Some(NONE);
        let fixed = |value: &Value| match value {
            Value::I(l) => l.is_constant() || (!open(l) && sess.wide_value(l).is_some()),
            _ => false,
        };
        match op {
            Op::Div | Op::Mod | Op::Abs => return Err(self.unsupported(op, node)),
            Op::Mul if args.iter().filter(|value| !fixed(value)).count() > 1 => {
                let open = |value: &Value| matches!(value, Value::I(l) if open(l));
                // A factor 0 would remove the others.
                let digit = |&digit: &u8| digit != b'0';
                let nonzero = |id: u32| {
                    self.kind(id) == NodeKind::Numeral && self.numeral_bytes(id).iter().any(digit)
                };
                let factors = self.children(self.node(node).data);
                let mut factors = args.iter().zip(&factors[1..]);
                if factors.all(|(value, &id)| match fixed(value) {
                    true => nonzero(id),
                    false => !open(value),
                }) {
                    return Err(self.at(Refusal::Nonlinear, node));
                }
                self.undecided = true;
            }
            Op::Macro(m) => self.undecided |= self.refusable[m as usize],
            _ => {}
        }
        if sort != Sort::Int {
            return Ok(Value::placeholder(sort));
        }
        Ok(match op {
            Op::Func(..) | Op::Ite => Value::of_term(sort, sess.unknown_term()),
            Op::Add | Op::Sub | Op::Mul if self.values[first..].iter().all(fixed) => {
                Value::placeholder(sort)
            }
            _ => Value::of_term(sort, NONE),
        })
    }

    /// Whether a term checked since the last call has a product or a defined
    /// function that may be refused, so that no later mistake in its command is
    /// certain.
    pub(super) fn take_undecided(&mut self) -> bool {
        std::mem::take(&mut self.undecided)
    }

    /// Close the template barrier and keep the body, whose sort was checked
    /// when it was defined.
    #[cold]
    #[inline(never)]
    fn end_template(&mut self, sess: &mut SmtSession, sort: Sort) {
        debug_assert_eq!(self.values.last().map(Value::sort), Some(sort));
        if let Some(key) = self.barriers.pop().and_then(|open| open.key) {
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
    }

    fn eval<const CHECK: bool>(&mut self, sess: &mut SmtSession, id: u32) -> Result<(), Refused> {
        let node = self.node(id);
        match self.kind(id) {
            NodeKind::Numeral if CHECK => {
                self.values.push(Value::placeholder(Sort::Int));
                self.depths.push(0);
            }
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
                        if first_arg == NONE || self.node(first_arg).next == NONE {
                            return Err(self.at(Refusal::Malformed("annotation"), id));
                        }
                        // After the term come keywords, each with at most
                        // one value.
                        let mut a = self.node(first_arg).next;
                        let mut value = false;
                        let labels = self.labels.len();
                        while a != NONE {
                            let keyword = self.kind(a) == NodeKind::Keyword;
                            if !keyword && !value {
                                return Err(self.at(Refusal::Malformed("annotation"), a));
                            }
                            let next = self.node(a).next;
                            if next != NONE
                                && self.kind(next) == NodeKind::Symbol
                                && self.keyword_text(a) == b":named"
                            {
                                self.labels.push(next);
                            }
                            value = keyword;
                            a = next;
                        }
                        if self.labels.len() > labels && !self.bound.is_empty() {
                            let outer = self.closed;
                            self.frames.push(Frame::Unlabel { outer });
                            self.closed = self.bound.len() as u32;
                        }
                        self.frames.push(Frame::Eval(first_arg));
                    }
                    name => {
                        let op = op(&sess.syms, name, sym).map_err(|r| self.at(r, head))?;
                        if matches!(op, Op::Func(..) | Op::Macro(_)) && self.binding(sym).is_some()
                        {
                            // The name is a value here, not the function.
                            return Err(self.at(Refusal::Undeclared(name.into()), head));
                        }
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

    /// The slot of the binding by a `let` or a template parameter visible here
    /// that gives `sym` its value.
    fn slot(&self, sym: u32) -> Option<u32> {
        let slot = *self.env.get(sym as usize)?;
        let visible = slot != NONE && slot as usize >= self.barriers.last().map_or(0, |b| b.depth);
        visible.then_some(slot)
    }

    /// The value a `let` or a template parameter visible here gives `sym`.
    fn binding(&self, sym: u32) -> Option<&Value> {
        self.slot(sym).map(|slot| &self.bound[slot as usize])
    }

    fn resolve(&mut self, sess: &mut SmtSession, id: u32) -> Result<Value, Refused> {
        let sym = self.symbol(&mut sess.syms, id)?;
        if let Some(slot) = self.slot(sym) {
            if slot < self.closed {
                let name = sess.syms.name(sym);
                return Err(self.at(Refusal::LabelledLocal(name.into()), id));
            }
            return Ok(self.bound[slot as usize].clone());
        }
        Ok(match sess.syms.meaning(sym) {
            Meaning::Const { term, sort } => Value::of_term(*sort, *term),
            Meaning::Def(v) => v.clone(),
            _ => match sess.syms.name(sym) {
                "true" => Value::B(Formula::True),
                "false" => Value::B(Formula::False),
                name => return Err(self.at(Refusal::Undeclared(name.into()), id)),
            },
        })
    }

    /// Bind `sym` to `v`, and return the slot of the binding it hides, or
    /// [`NONE`].
    fn bind(&mut self, sym: u32, v: Value) -> u32 {
        if self.env.len() <= sym as usize {
            self.env.resize(sym as usize + 1, NONE);
        }
        let slot = self.bound.len() as u32;
        self.bound.push(v);
        let hidden = std::mem::replace(&mut self.env[sym as usize], slot);
        self.shadow.push((sym, hidden));
        hidden
    }

    /// [`Lowering::bind`] for the name at node `node`, which the bindings from
    /// slot `first` on must not hold already.
    #[inline(always)]
    fn bind_once(
        &mut self,
        sess: &SmtSession,
        first: usize,
        sym: u32,
        v: Value,
        node: u32,
    ) -> Result<(), Refused> {
        // `NONE` becomes 0.
        if self.bind(sym, v).wrapping_add(1) as usize > first {
            return Err(self.at(Refusal::Repeated(sess.syms.name(sym).into()), node));
        }
        Ok(())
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

    /// Keep `formula` as a definition of the fresh term `term`.
    fn define(&mut self, term: u32, formula: Formula) {
        self.pending.push(Definition::new(term, formula));
    }

    /// Replace a compound formula by a proxy atom whose definition is pending.
    pub(super) fn share(&mut self, sess: &mut SmtSession, v: Value) -> Value {
        match v {
            Value::B(f) if !is_literal(&f) => {
                let p = sess.fresh_term(format!("@b{}", sess.terms.len()));
                let atom = bool_atom(p);
                self.define(p, iff(atom.clone(), f));
                Value::B(atom)
            }
            v => v,
        }
    }

    fn shared_formula(&mut self, sess: &mut SmtSession, f: Formula) -> Formula {
        match self.share(sess, Value::B(f)) {
            Value::B(f) => f,
            Value::I(_) | Value::U(..) => unreachable!("share keeps the sort"),
        }
    }

    /// A plain term id for a function argument.
    fn term(&mut self, sess: &mut SmtSession, v: Value) -> Result<u32, Refusal> {
        Ok(match v {
            Value::U(_, term) => term,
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
                self.define(k, equal(sess, k, lin)?);
                k
            }
            Value::B(f) => {
                let f = self.shared_formula(sess, f);
                let k = sess.fresh_term(format!("@k{}", sess.terms.len()));
                let (one, zero) = (LinearExpr::constant(1), LinearExpr::constant(0));
                self.define(k, implies(f.clone(), equal(sess, k, one)?));
                self.define(k, implies(not(f), equal(sess, k, zero)?));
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
        self.define(k, implies(c.clone(), then));
        self.define(k, implies(not(c.clone()), other));
        Ok(k)
    }

    /// Apply `op` to evaluated arguments that [`Lowering::check`] admitted
    /// with result sort `sort`, and whose formula depths are
    /// `self.depths[base..]`, giving the value and its depth. A macro
    /// application schedules its body instead and returns `None`; the body
    /// pushes the value.
    fn apply(
        &mut self,
        sess: &mut SmtSession,
        op: Op,
        sort: Sort,
        mut args: Vec<Value>,
        base: usize,
        node: u32,
    ) -> Result<Option<(Value, u32)>, Refused> {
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
        let at = move |reason| Refused { reason, node };
        let value = match op {
            Op::Not => Value::B(not(formulas(args).next().expect("one checked argument"))),
            Op::And | Op::Or => {
                // `and` of `and` (and `or` of `or`) is flattened, so a nested
                // chain stays one level deep.
                let mut items = Vec::with_capacity(n);
                for mut f in formulas(args) {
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
                let mut fs = formulas(args).rev();
                // The argument depths, read from the last.
                let mut top = self.depths.len();
                let mut acc = fs.next().unwrap_or(Formula::True);
                let mut acc_depth = pop_depth(&self.depths, base, &mut top).min(deepest);
                for f in fs {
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
                let [c, t, e] =
                    <[Value; 3]>::try_from(args).expect("the check admits three arguments");
                let c = self.shared_formula(sess, c.formula());
                if sort == Sort::Bool {
                    sess.census.bool_ite();
                    Value::B(Formula::And {
                        items: vec![
                            implies(c.clone(), t.formula()),
                            implies(not(c), e.formula()),
                        ],
                    })
                } else if !self.simplify {
                    let (t, e) = (t.linear(), e.linear());
                    let k = self
                        .ite_term(sess, &c, |k, sess| {
                            Ok((equal(sess, k, t)?, equal(sess, k, e)?))
                        })
                        .map_err(at)?;
                    Value::of_term(sort, k)
                } else {
                    // An `ite` of the same condition literal and branch
                    // forms as an earlier one is the same term.
                    let key = (c, t.linear(), e.linear());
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
                    Value::of_term(sort, k)
                }
            }
            Op::Eq | Op::Distinct => {
                let eq = matches!(op, Op::Eq);
                if args[0].sort() == Sort::Bool {
                    let mut fs = Vec::with_capacity(n);
                    for f in formulas(args) {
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
                            .map_err(|_| at(internal("a pair of other length")))?;
                        Value::B(not(iff(a, b)))
                    } else {
                        // Three or more pairwise distinct Booleans cannot exist.
                        Value::B(Formula::False)
                    }
                } else {
                    let ls: Vec<_> = linears(args).collect();
                    if eq {
                        sess.census.int_equality(&ls);
                        Value::B(chain(sess, op, ls, fold).map_err(at)?)
                    } else {
                        // One formula per pair: refuse before building more
                        // pairs than a check could ever hold.
                        if pairs(n) > MAX_FORMULA_NODES as u64 {
                            return Err(at(Refusal::DistinctCapacity(n)));
                        }
                        let mut items = Vec::new();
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
                        Value::B(conj(items))
                    }
                }
            }
            Op::Le | Op::Lt | Op::Ge | Op::Gt => {
                let ls = linears(args).collect();
                Value::B(chain(sess, op, ls, fold).map_err(at)?)
            }
            Op::Add | Op::Sub | Op::Mul => {
                let arith = match op {
                    Op::Add => Arith::Add,
                    Op::Sub => Arith::Sub,
                    _ => Arith::Mul,
                };
                let value = if narrow_arithmetic(arith, &args) {
                    arithmetic(sess, arith, linears(args))
                } else {
                    // Kept, to be computed exactly if 64 bits overflow.
                    let ls: Vec<_> = linears(args).collect();
                    match arithmetic(sess, arith, ls.iter().cloned()) {
                        Err(Refusal::Overflow) => sess.wide_arithmetic(arith, &ls),
                        value => value,
                    }
                };
                sess.wide_integer(value.map_err(at)?)
            }
            Op::Div | Op::Mod | Op::Abs => return Err(self.unsupported(op, node)),
            Op::Func(sym, _, _, slot) => {
                if n > MAX_APP_ARITY {
                    return Err(self.overfull(&sess.syms, node, n));
                }
                let kinds = sess.census.arguments(&args);
                let mut ids = Vec::with_capacity(n);
                for v in args {
                    ids.push(self.term(sess, v).map_err(at)?);
                }
                let app = sess.intern_app(sym, ids);
                sess.census.application(app, slot, kinds);
                Value::of_term(sort, app)
            }
            Op::Macro(m) => {
                // A template body applies only templates defined before it, so
                // expansion cannot recurse.
                if self.barriers.last().is_some_and(|b| m >= b.template) {
                    return Err(at(internal("a template that applies a later one")));
                }
                let body = self.templates.macros[m as usize].body;
                let args: Vec<_> = args.into_iter().map(|v| self.share(sess, v)).collect();
                let key = (m, args);
                let (args, key) = if self.simplify {
                    // Hits skip the body's census notes. Specialized classes
                    // forbid bit::MACRO, except constant-false routing.
                    if let Some((value, depth)) = sess.template_values.get(&key) {
                        return Ok(Some((value.clone(), *depth)));
                    }
                    (key.1.clone(), Some(key))
                } else {
                    (key.1, None)
                };
                self.barriers.push(Barrier {
                    depth: self.bound.len(),
                    template: m,
                    node,
                    key,
                });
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
        let bool_result = sort == Sort::Bool;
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
/// Frames one script may run: a constant plus a multiple of the script's and
/// earlier templates' nodes, counting only the commands that have arrived
/// when the script arrives in parts, so template expansion, exponential or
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

/// The pairs that a `distinct` of `n` arguments compares. Where `usize` has 32
/// bits, a script can hold arguments enough to overflow it.
pub(super) fn pairs(n: usize) -> u64 {
    let n = n as u64;
    n * n.saturating_sub(1) / 2
}

/// The operator `name`, or the function of session symbol `sym`, which is
/// [`NONE`] for a name that the session has not met.
fn op(syms: &Symbols, name: &str, sym: u32) -> Result<Op, Refusal> {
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
        "div" => Op::Div,
        "mod" => Op::Mod,
        "abs" => Op::Abs,
        "xor" | "/" | "to_real" | "to_int" | "is_int" => {
            return Err(Refusal::UnsupportedOperator(name.into()))
        }
        _ if sym == NONE => return Err(Refusal::Undeclared(name.into())),
        _ => match *syms.meaning(sym) {
            Meaning::Macro(m) => Op::Macro(m),
            Meaning::Func {
                signature,
                sort,
                slot,
            } => Op::Func(sym, signature, sort, slot),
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
            | "xor"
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

/// A state that lowering never reaches.
#[cold]
fn internal(why: &str) -> Refusal {
    Refusal::Internal(UfidlError(why.into()))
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

/// The conjunction of `op` over each two neighbours of `ls`. Only an
/// expression in two comparisons is copied.
fn chain(
    sess: &mut SmtSession,
    op: Op,
    ls: Vec<LinearExpr>,
    fold: bool,
) -> Result<Formula, Refusal> {
    let mut ls = ls.into_iter();
    let mut lhs = ls.next().unwrap_or_default();
    let mut items = Vec::with_capacity(ls.len());
    while let Some(rhs) = ls.next() {
        let next = if ls.len() > 0 {
            rhs.clone()
        } else {
            LinearExpr::default()
        };
        items.push(build_comparison(sess, op, lhs, rhs, fold)?);
        lhs = next;
    }
    Ok(conj(items))
}

/// The formula `k = lin`, read from `lin` without copying it unless the
/// difference leaves `i64`.
fn equal_to(sess: &mut SmtSession, k: u32, lin: &LinearExpr) -> Result<Formula, Refusal> {
    let mut diff = LinearExpr::term(k, 1);
    match diff.sub_assign(lin) {
        Ok(()) => build_comparison(sess, Op::Eq, diff, LinearExpr::default(), false),
        Err(_) => equal(sess, k, lin.clone()),
    }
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
    /// Subtract `other` when the difference and the negation of each of its
    /// coefficients and of its constant fit `i64`, and return whether it
    /// did; otherwise `self` is left as it was.
    pub(super) fn negatable_sub_assign(&mut self, other: &Self) -> bool {
        let Some(constant) = self.constant.checked_sub(other.constant) else {
            return false;
        };
        let mut failed = None;
        for (i, (&t, &c)) in other.coeffs.iter().enumerate() {
            let e = self.coeffs.entry(t).or_insert(0);
            match e.checked_sub(c) {
                Some(v) => *e = v,
                None => {
                    failed = Some(i);
                    break;
                }
            }
        }
        let undo = |coeffs: &mut BTreeMap<u32, i64>, done: usize| {
            // Each step succeeded, so adding it back is exact.
            for (&t, &c) in other.coeffs.iter().take(done) {
                *coeffs.get_mut(&t).expect("subtracted above") += c;
            }
            coeffs.retain(|_, &mut c| c != 0);
        };
        if let Some(done) = failed {
            undo(&mut self.coeffs, done);
            return false;
        }
        let mut negatable = constant != i64::MIN;
        self.coeffs.retain(|_, &mut c| {
            negatable &= c != i64::MIN;
            c != 0
        });
        if !negatable {
            // Restore the entries the subtraction emptied, then undo it.
            for &t in other.coeffs.keys() {
                self.coeffs.entry(t).or_insert(0);
            }
            undo(&mut self.coeffs, other.coeffs.len());
            return false;
        }
        self.constant = constant;
        true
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
    // A refusal owns data, so one is made only when it is returned.
    match v {
        Some(v) => Ok(v),
        None => Err(Refusal::Overflow),
    }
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

/// The largest magnitude of `v`'s constant and coefficients.
fn magnitude(v: &Value) -> u128 {
    match v {
        Value::I(l) => l
            .coeffs
            .values()
            .map(|c| c.unsigned_abs())
            .fold(l.constant.unsigned_abs(), u64::max)
            .into(),
        Value::U(..) => 1,
        Value::B(_) => unreachable!("the sort check admits no Boolean"),
    }
}

/// Whether `arith` over `args` keeps every constant and coefficient below
/// 2^63 in magnitude, so 64-bit arithmetic cannot overflow: the sum of the
/// operands' largest magnitudes, or their product, is below it. A product
/// with two operands that hold terms is never narrow: one of them stands
/// for a wide constant, whose value the magnitudes do not show.
fn narrow_arithmetic(arith: Arith, args: &[Value]) -> bool {
    let with_terms = |v: &Value| match v {
        Value::I(l) => !l.coeffs.is_empty(),
        Value::U(..) | Value::B(_) => true,
    };
    if matches!(arith, Arith::Mul) && args.iter().filter(|v| with_terms(v)).count() > 1 {
        return false;
    }
    let limit = u128::from(i64::MAX.unsigned_abs());
    let mut bound: u128 = match arith {
        Arith::Mul => 1,
        Arith::Add | Arith::Sub => 0,
    };
    for v in args {
        bound = match arith {
            Arith::Mul => bound.saturating_mul(magnitude(v)),
            Arith::Add | Arith::Sub => bound.saturating_add(magnitude(v)),
        };
        if bound > limit {
            return false;
        }
    }
    true
}

/// The sum (`Arith::Add`), difference (`Arith::Sub`, the negation of a
/// single operand) or product (`Arith::Mul`, of which at most one operand is
/// not a fixed number) of `ls` in 64-bit arithmetic. It is the reader's
/// common path; [`SmtSession::wide_arithmetic`] computes the same exactly
/// where this one overflows.
fn arithmetic(
    sess: &mut SmtSession,
    arith: Arith,
    mut ls: impl ExactSizeIterator<Item = LinearExpr>,
) -> Result<LinearExpr, Refusal> {
    let single = ls.len() == 1;
    let mut acc = ls.next().unwrap_or_default();
    match arith {
        Arith::Add => {
            for l in ls {
                acc.add_assign(&l)?;
            }
        }
        Arith::Sub if single => acc.negate()?,
        Arith::Sub => {
            for l in ls {
                acc.sub_assign(&l)?;
            }
        }
        Arith::Mul => {
            for mut l in ls {
                if acc.coeffs.is_empty() {
                    l.scale(acc.constant)?;
                    acc = l;
                } else if l.coeffs.is_empty() {
                    acc.scale(l.constant)?;
                } else if let Some(n) = sess.wide_value(&acc) {
                    acc = sess.wide_scale(&l.coeffs, BigInt::from(l.constant), n)?;
                } else if let Some(n) = sess.wide_value(&l) {
                    acc = sess.wide_scale(&acc.coeffs, BigInt::from(acc.constant), n)?;
                } else {
                    return Err(Refusal::Nonlinear);
                }
            }
        }
    }
    Ok(acc)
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
    if !lhs.negatable_sub_assign(&rhs) {
        lhs = sess.wide_difference(&lhs, &rhs)?;
    }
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
    // Over the integers, `d < 0` is `d + 1 <= 0` and `d > 0` is `d - 1 >= 0`.
    let shift = match op {
        Op::Lt => 1,
        Op::Gt => -1,
        _ => 0,
    };
    sess.wide_shift(&mut lhs, shift)?;
    // Now `lhs.coeffs <= -lhs.constant` corresponds to the original
    // `lhs <= rhs` or `lhs < rhs`.
    let bound = checked(lhs.constant.checked_neg())?;
    let bound_of_negation = lhs.constant;

    let mut le = |coeffs: &BTreeMap<u32, i64>, bound| sess.wide_le(coeffs, bound);
    Ok(match op {
        Op::Le | Op::Lt => le(&lhs.coeffs, bound)?,
        Op::Ge | Op::Gt => {
            lhs.negate()?;
            le(&lhs.coeffs, bound_of_negation)?
        }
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
            // `d = 0` is `d <= 0` and `-d <= 0`; `d != 0` is `d <= -1` or
            // `-d <= -1`.
            let gap = i64::from(matches!(op, Op::Distinct));
            let below = |bound: i64| checked(bound.checked_sub(gap));
            let first = le(&lhs.coeffs, below(bound)?)?;
            lhs.negate()?;
            let items = vec![first, le(&lhs.coeffs, below(bound_of_negation)?)?];
            if matches!(op, Op::Eq) {
                Formula::And { items }
            } else {
                Formula::Or { items }
            }
        }
        _ => unreachable!(),
    })
}

#[cfg(test)]
mod tests;
