//! The build pass: module flattening, literal construction and disjunction
//! distribution, from the admitted node pool into the relational IR.
//!
//! Two phases. The declaring phase records every `module` item and every
//! definition's relation, so a body may reference a definition that appears
//! later and a recursive definition resolves to itself; the flattened relation
//! name is the module chain's spellings followed by the definition's own, and
//! the module parameters become the relation's leading columns. The body phase
//! builds one formula tree per definition into a pool that is cleared between
//! definitions, then distributes its disjunctions into one rule per disjunct.
//!
//! Every traversal is an explicit bounded stack; nothing recurses over the node
//! tree, and nothing allocates.

use super::super::{ErrorCode, Kind, Node, NodeKind, NONE};
use super::{
    Binding, Budget, Fact, Form, Literal, LowerFailure, Module, Relation, Rir, Rule, Span, Task,
    Term, Value, AGG_NAMES, ARITH_ADD, ARITH_MULTIPLY, ARITH_SUBTRACT, BIND_EXISTENTIAL,
    BIND_MODULE, BIND_PARAMETER, CMP_EQ, CMP_GE, CMP_GT, CMP_LE, CMP_LT, CMP_NE, FORM_AND,
    FORM_LITERAL, FORM_OR, FORM_TRUE, LITERAL_ARITHMETIC, LITERAL_FORALL, LITERAL_FORMULA_NOT,
    LITERAL_SINGLETON, MAX_ARITY, MAX_BODY, MAX_COST_SUMMANDS, RELATION_DERIVED_BY_RULE,
    RELATION_FIXED, RELATION_WITNESS, REL_AUXILIARY, REL_DERIVED, REL_INPUT, RULE_SYNTHETIC,
    SIGN_AGGREGATE, SIGN_COMPARISON, SIGN_COST_DEFINITION, SIGN_NEGATIVE, SIGN_POSITIVE,
    TERM_CONSTANT, TERM_VARIABLE, TERM_WILDCARD, TOP, TYPE_BOOL, TYPE_ENTITY, TYPE_INT, TYPE_MIXED,
    TYPE_TEXT, TYPE_UNKNOWN, VALUE_BOOL, VALUE_ENTITY, VALUE_INT, VALUE_TEXT,
};

const ENTER: u32 = 0;
const COMBINE_AND: u32 = 1;
const COMBINE_OR: u32 = 2;
const CLOSE_SCOPE: u32 = 3;
const WITNESS_ENTER: u32 = 5;
const WITNESS_EMIT: u32 = 6;
const WITNESS_FINISH: u32 = 7;

fn fragment(node: Node) -> LowerFailure {
    LowerFailure::at(ErrorCode::OutsideFragment, node.start, node.end, NONE)
}

fn fragment_at(node: Node, related: u32) -> LowerFailure {
    LowerFailure::at(ErrorCode::OutsideFragment, node.start, node.end, related)
}

/// Exact spelling equality over two spans of one source, written as an explicit
/// byte loop rather than a slice comparison whose run-time length lowers to an
/// out-of-line `memcmp`.
#[inline]
fn same(source: &[u8], a: Span, b: Span) -> bool {
    if a.end - a.start != b.end - b.start {
        return false;
    }
    let mut i = 0;
    while a.start + i < a.end {
        if source[(a.start + i) as usize] != source[(b.start + i) as usize] {
            return false;
        }
        i += 1;
    }
    true
}

#[inline]
fn hash_span(source: &[u8], span: Span, seed: u32) -> u32 {
    let mut h = seed;
    let mut i = span.start as usize;
    while i < span.end as usize {
        h = (h ^ u32::from(source[i])).wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

/// The relation index's key hash: FNV-1a over the spelling from a seed that
/// mixes the owning module's node id. One multiply rather than the four
/// byte-wise steps the value dictionary spends on an integer payload, because
/// every spelling byte that follows mixes the seed further.
#[inline]
fn hash_relation(source: &[u8], name: Span, module: u32) -> u32 {
    hash_span(source, name, 0x811c_9dc5 ^ module.wrapping_mul(0x9e37_79b9))
}

fn span_of(node: Node) -> Span {
    Span {
        start: node.start,
        end: node.end,
    }
}

/// Length of a left-nested operator chain, in elements.
fn chain_len(nodes: &[Node], list: u32, op: Kind) -> u32 {
    if list == NONE {
        return 0;
    }
    let mut count = 0u32;
    let mut element = list;
    loop {
        let n = nodes[element as usize];
        count += 1;
        if n.kind == NodeKind::Binary && n.operator == op {
            element = n.a;
            continue;
        }
        return count;
    }
}

/// The `position`-th element of a left-nested operator chain, left to right.
fn chain_at(nodes: &[Node], list: u32, op: Kind, count: u32, position: u32) -> u32 {
    let mut descents = count - 1 - position;
    let mut current = list;
    while descents > 0 {
        current = nodes[current as usize].a;
        descents -= 1;
    }
    let n = nodes[current as usize];
    if n.kind == NodeKind::Binary && n.operator == op {
        n.b
    } else {
        current
    }
}

/// Peels redundant parentheses. A `()` group is the empty tuple and is not
/// peeled, because it is the true formula rather than a wrapper.
fn unwrap(nodes: &[Node], mut node: u32) -> u32 {
    while node != NONE {
        let n = nodes[node as usize];
        if n.kind == NodeKind::Group && n.a != NONE {
            node = n.a;
        } else {
            return node;
        }
    }
    node
}

/// The header of a definition or module: its name node, the argument list of
/// the outermost application, and whether any `[…]` specialization appears in
/// the header spine.
struct Header {
    name: u32,
    arguments: u32,
    bracketed: bool,
}

fn header(nodes: &[Node], item: u32) -> Result<Header, LowerFailure> {
    let mut current = nodes[item as usize].a;
    let mut arguments = NONE;
    let mut bracketed = false;
    loop {
        let n = nodes[current as usize];
        match n.kind {
            NodeKind::Apply | NodeKind::PartialApply => {
                bracketed |= n.kind == NodeKind::PartialApply;
                if arguments == NONE {
                    arguments = n.b;
                }
                current = n.a;
            }
            NodeKind::Atom if n.operator == Kind::Name => {
                return Ok(Header {
                    name: current,
                    arguments,
                    bracketed,
                })
            }
            NodeKind::Entity => {
                return Ok(Header {
                    name: current,
                    arguments,
                    bracketed,
                })
            }
            // A qualified header names one symbol-keyed entry of a relation,
            // which backend v1 has no representation for.
            _ => return Err(fragment(n)),
        }
    }
}

/// The parameter list node of a module header, or [`NONE`].
fn module_parameter_list(nodes: &[Node], module: u32) -> u32 {
    let mut current = nodes[module as usize].a;
    loop {
        let n = nodes[current as usize];
        match n.kind {
            NodeKind::Apply | NodeKind::PartialApply => return n.b,
            NodeKind::Qualified => current = n.a,
            _ => return NONE,
        }
    }
}

/// Number of parameters a module header declares.
fn module_parameters(nodes: &[Node], module: u32) -> u32 {
    chain_len(nodes, module_parameter_list(nodes, module), Kind::Comma)
}

/// The name span of a module header.
fn module_name(nodes: &[Node], module: u32) -> Result<Span, LowerFailure> {
    Ok(span_of(nodes[header(nodes, module)?.name as usize]))
}

fn merge_type(existing: u8, value_kind: u8) -> u8 {
    let observed = match value_kind {
        VALUE_INT => TYPE_INT,
        VALUE_TEXT => TYPE_TEXT,
        VALUE_ENTITY => TYPE_ENTITY,
        _ => TYPE_BOOL,
    };
    if existing == TYPE_UNKNOWN {
        observed
    } else if existing == observed {
        existing
    } else {
        TYPE_MIXED
    }
}

impl Rir {
    fn push_name(&mut self, span: Span) -> Result<(), LowerFailure> {
        if self.names.len() == self.names.capacity() {
            return Err(LowerFailure::budget(
                Budget::Parts,
                self.names.len() as u32 + 1,
                self.names.capacity() as u32,
                span,
                NONE,
            ));
        }
        self.names.push(span);
        Ok(())
    }

    fn push_columns(&mut self, arity: u8, span: Span) -> Result<u32, LowerFailure> {
        if self.columns.len() + usize::from(arity) > self.columns.capacity() {
            return Err(LowerFailure::budget(
                Budget::Columns,
                (self.columns.len() + usize::from(arity)) as u32,
                self.columns.capacity() as u32,
                span,
                NONE,
            ));
        }
        let first = self.columns.len() as u32;
        for _ in 0..arity {
            self.columns.push(TYPE_UNKNOWN);
        }
        Ok(first)
    }

    /// Probes the relation index for `(module, name)`.
    ///
    /// `Ok(id)` is the declared relation. `Err((filter, slot))` is a miss, and
    /// carries the hash filter and the empty slot the declaration will take, so
    /// that a spelling is hashed once per resolution and the insert does not
    /// walk the probe chain a second time. Nothing between a miss and its
    /// `declare_relation` writes this index, so the slot stays the right one.
    #[inline]
    fn probe_relation(&self, source: &[u8], name: Span, module: u32) -> Result<u32, (u16, u32)> {
        let hash = hash_relation(source, name, module);
        let filter = (hash >> 16) as u16;
        let mask = self.relation_index.len() - 1;
        let mut slot = hash as usize & mask;
        while self.relation_index[slot] != 0 {
            let id = (self.relation_index[slot] - 1) as usize;
            let existing = self.relations[id];
            if existing.filter == filter
                && existing.module == module
                && same(
                    source,
                    name,
                    Span {
                        start: existing.start,
                        end: existing.end,
                    },
                )
            {
                return Ok(id as u32);
            }
            slot = (slot + 1) & mask;
        }
        Err((filter, slot as u32))
    }

    /// The relation with this owner and spelling, if one is declared.
    #[inline]
    fn find_relation(&self, source: &[u8], name: Span, module: u32) -> Option<u32> {
        self.probe_relation(source, name, module).ok()
    }

    /// Declares one relation. Several `def` clauses of one relation share it,
    /// so the caller probes for an existing one first and hands back the
    /// `(filter, slot)` that probe returned.
    #[allow(clippy::too_many_arguments)]
    fn declare_relation(
        &mut self,
        name: Span,
        site: u32,
        module: u32,
        parts_first: u32,
        parts: u8,
        arity: u8,
        kind: u8,
        key: (u16, u32),
    ) -> Result<u32, LowerFailure> {
        if self.relations.len() == self.relations.capacity() {
            return Err(LowerFailure::budget(
                Budget::Relations,
                self.relations.len() as u32 + 1,
                self.relations.capacity() as u32,
                name,
                NONE,
            ));
        }
        let columns = self.push_columns(arity, name)?;
        let id = self.relations.len() as u32;
        self.relations.push(Relation {
            start: name.start,
            end: name.end,
            site,
            name: parts_first,
            columns,
            module,
            parts,
            arity,
            kind,
            flags: 0,
            stratum: 0,
            filter: key.0,
        });
        self.output.push(Span::default());
        self.relation_index[key.1 as usize] = id + 1;
        Ok(id)
    }

    /// Interns one typed literal into the value dictionary.
    fn intern(
        &mut self,
        source: &[u8],
        kind: u8,
        int: i64,
        span: Span,
    ) -> Result<u32, LowerFailure> {
        let mut hash = (0x811c_9dc5u32 ^ u32::from(kind)).wrapping_mul(0x0100_0193);
        if kind == VALUE_INT || kind == VALUE_BOOL {
            let bits = int as u64;
            for shift in [0, 8, 16, 24, 32, 40, 48, 56] {
                hash = (hash ^ u32::from((bits >> shift) as u8)).wrapping_mul(0x0100_0193);
            }
        } else {
            hash = hash_span(source, span, hash);
        }
        let mask = self.value_index.len() - 1;
        let mut slot = hash as usize & mask;
        while self.value_index[slot] != 0 {
            let id = (self.value_index[slot] - 1) as usize;
            let value = self.values[id];
            if value.hash == hash && value.kind == kind {
                let matched = if kind == VALUE_INT || kind == VALUE_BOOL {
                    value.int == int
                } else {
                    same(
                        source,
                        span,
                        Span {
                            start: value.start,
                            end: value.end,
                        },
                    )
                };
                if matched {
                    return Ok(id as u32);
                }
            }
            slot = (slot + 1) & mask;
        }
        if self.values.len() == self.values.capacity() {
            return Err(LowerFailure::budget(
                Budget::Values,
                self.values.len() as u32 + 1,
                self.values.capacity() as u32,
                span,
                NONE,
            ));
        }
        let id = self.values.len() as u32;
        self.values.push(Value {
            int,
            start: span.start,
            end: span.end,
            hash,
            id,
            kind,
            reserved: [0; 7],
        });
        // Each distinct value comes from a constant AST node at one of the two
        // callers in this module. Parser node count is capped by Limits::nodes:u32, so
        // id is at most u32::MAX - 1 and this sentinel increment cannot wrap.
        self.value_index[slot] = id + 1;
        Ok(id)
    }

    fn stage_literal(&mut self, literal: Literal) -> Result<u32, LowerFailure> {
        if self.stage_literals.len() == self.stage_literals.capacity() {
            return Err(LowerFailure::budget(
                Budget::Literals,
                self.stage_literals.len() as u32 + 1,
                self.stage_literals.capacity() as u32,
                Span {
                    start: literal.start,
                    end: literal.end,
                },
                NONE,
            ));
        }
        let id = self.stage_literals.len() as u32;
        self.stage_literals.push(literal);
        Ok(id)
    }

    fn stage_term(&mut self, term: Term, span: Span) -> Result<(), LowerFailure> {
        if self.stage_terms.len() == self.stage_terms.capacity() {
            return Err(LowerFailure::budget(
                Budget::Terms,
                self.stage_terms.len() as u32 + 1,
                self.stage_terms.capacity() as u32,
                span,
                NONE,
            ));
        }
        self.stage_terms.push(term);
        self.stage_term_spans.push(span);
        Ok(())
    }

    fn stage_variable(&mut self, var: u16, span: Span) -> Result<(), LowerFailure> {
        self.stage_term(
            Term {
                value: 0,
                var,
                kind: TERM_VARIABLE,
                reserved: 0,
            },
            span,
        )
    }

    fn form(&mut self, a: u32, b: u32, kind: u32, span: Span) -> Result<u32, LowerFailure> {
        if self.forms.len() == self.forms.capacity() {
            return Err(LowerFailure::budget(
                Budget::Literals,
                self.forms.len() as u32 + 1,
                self.forms.capacity() as u32,
                span,
                NONE,
            ));
        }
        let id = self.forms.len() as u32;
        self.forms.push(Form {
            a,
            b,
            kind,
            reserved: 0,
        });
        self.form_first.push(0);
        self.form_last.push(0);
        Ok(id)
    }

    /// Resolves a spelling among the variables in scope, innermost binder
    /// first. That direction is the one the module-scope contract adopts and
    /// the one admission's binder scan already takes; unlike at admission it is
    /// observable here, because the two candidates occupy different columns.
    fn variable(&self, source: &[u8], span: Span) -> Option<u16> {
        let mut i = self.scope.len();
        while i > 0 {
            i -= 1;
            let binding = self.scope[i];
            if same(
                source,
                span,
                Span {
                    start: binding.start,
                    end: binding.end,
                },
            ) {
                return Some(binding.var);
            }
        }
        None
    }

    /// Finds a scalar visible before the restricted binder is introduced.
    fn incoming_variable(&self, source: &[u8], span: Span, target: u16) -> Option<u16> {
        let mut i = self.scope.len();
        while i > 0 {
            i -= 1;
            let binding = self.scope[i];
            if binding.var < target
                && same(
                    source,
                    span,
                    Span {
                        start: binding.start,
                        end: binding.end,
                    },
                )
            {
                return Some(binding.var);
            }
        }
        None
    }
}

/// Builds the relational IR of every definition.
pub(super) fn build<const SIGNED: bool>(
    rir: &mut Rir,
    nodes: &[Node],
    definitions: &[u32],
    modules: &[u32],
    source: &[u8],
) -> Result<(), LowerFailure> {
    declare_modules(rir, nodes, modules)?;
    for &id in definitions {
        declare(rir, nodes, source, id)?;
    }
    for &id in definitions {
        body::<SIGNED>(rir, nodes, source, id)?;
    }
    Ok(())
}

/// Records every module of the source, reading the node ids admission's one
/// scan of the node pool already collected. In ascending node id and so in
/// source order, which is the order the sweep this replaced visited them in, so
/// the first failure is still the first in source order.
fn declare_modules(rir: &mut Rir, nodes: &[Node], modules: &[u32]) -> Result<(), LowerFailure> {
    for &id in modules {
        let node = nodes[id as usize];
        let name = module_name(nodes, id)?;
        if rir.modules.len() == rir.modules.capacity() {
            return Err(LowerFailure::budget(
                Budget::Relations,
                rir.modules.len() as u32 + 1,
                rir.modules.capacity() as u32,
                name,
                NONE,
            ));
        }
        rir.modules.push(Module {
            node: id,
            start: name.start,
            end: name.end,
            parent: if node.parent == NONE {
                TOP
            } else {
                node.parent
            },
        });
    }
    Ok(())
}

/// Fills `rir.chain` with the module chain of a body, outermost module first.
fn chain_of(rir: &mut Rir, nodes: &[Node], parent: u32) -> Result<(), LowerFailure> {
    rir.chain.clear();
    let mut module = parent;
    while module != NONE {
        if rir.chain.len() == rir.chain.capacity() {
            return Err(LowerFailure::budget(
                Budget::Depth,
                rir.chain.len() as u32 + 1,
                rir.chain.capacity() as u32,
                Span::default(),
                NONE,
            ));
        }
        rir.chain.push(module);
        module = nodes[module as usize].parent;
    }
    rir.chain.reverse();
    Ok(())
}

/// Total number of leading columns a module chain contributes.
fn chain_columns(rir: &Rir, nodes: &[Node]) -> u32 {
    let mut total = 0;
    for &module in &rir.chain {
        total += module_parameters(nodes, module);
    }
    total
}

/// Whether a leaf node is a constant, and its dictionary kind and payload.
fn constant(nodes: &[Node], source: &[u8], node: u32) -> Option<(u8, i64, Span)> {
    let n = nodes[node as usize];
    match n.kind {
        NodeKind::Entity => Some((VALUE_ENTITY, 0, span_of(n))),
        NodeKind::Prefix if n.operator == Kind::Minus => negative_constant(nodes, source, n.a),
        NodeKind::Prefix if n.operator == Kind::Plus => constant(nodes, source, n.a),
        NodeKind::Atom => match n.operator {
            Kind::Number => integer(source, span_of(n)).map(|int| (VALUE_INT, int, span_of(n))),
            Kind::String | Kind::RawString | Kind::Character | Kind::Symbol => {
                Some((VALUE_TEXT, 0, span_of(n)))
            }
            Kind::True => Some((VALUE_BOOL, 1, span_of(n))),
            Kind::False => Some((VALUE_BOOL, 0, span_of(n))),
            _ => None,
        },
        _ => None,
    }
}

/// Parses the negative boundary without routing ordinary constants through it.
#[inline(never)]
fn negative_constant(nodes: &[Node], source: &[u8], node: u32) -> Option<(u8, i64, Span)> {
    let child = nodes[unwrap(nodes, node) as usize];
    if child.kind == NodeKind::Atom && child.operator == Kind::Number {
        let mut value = 0i64;
        let span = span_of(child);
        for &byte in &source[span.start as usize..span.end as usize] {
            if byte == b'_' {
                continue;
            }
            if !byte.is_ascii_digit() {
                return None;
            }
            value = value.checked_mul(10)?.checked_sub(i64::from(byte - b'0'))?;
        }
        return Some((VALUE_INT, value, span));
    }
    let (kind, int, span) = constant(nodes, source, node)?;
    if kind != VALUE_INT {
        return None;
    }
    Some((VALUE_INT, int.checked_neg()?, span))
}

/// Decimal integer value of a numeric literal's spelling, or `None` when the
/// spelling is not an integer this stage represents. Underscores separate
/// digits in Rel and are ignored.
fn integer(source: &[u8], span: Span) -> Option<i64> {
    let mut value: i64 = 0;
    let mut digits = 0u32;
    let mut i = span.start as usize;
    while i < span.end as usize {
        let byte = source[i];
        if byte == b'_' {
            i += 1;
            continue;
        }
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
        digits += 1;
        i += 1;
    }
    if digits == 0 {
        None
    } else {
        Some(value)
    }
}

/// Whether a definition body is a set of constant tuples, and the common tuple
/// width. `def edge = {(1, 2); (2, 3)}` declares an input relation whose facts
/// are those tuples, which is how a fragment supplies its extensional data.
fn fact_set(nodes: &[Node], source: &[u8], body: u32) -> Option<u8> {
    let mut cursor = unwrap(nodes, body);
    let mut arity: Option<u8> = None;
    loop {
        let current = nodes[cursor as usize];
        let (tuple_node, next) =
            if current.kind == NodeKind::Binary && current.operator == Kind::Semi {
                (current.b, Some(current.a))
            } else {
                (cursor, None)
            };
        let mut elem_cursor = unwrap(nodes, tuple_node);
        let mut width = 0u32;
        loop {
            let elem = nodes[elem_cursor as usize];
            let (item_node, elem_next) =
                if elem.kind == NodeKind::Binary && elem.operator == Kind::Comma {
                    (elem.b, Some(elem.a))
                } else {
                    (elem_cursor, None)
                };
            let item = unwrap(nodes, item_node);
            constant(nodes, source, item)?;
            width += 1;
            if width > u32::from(u8::MAX) {
                return None;
            }
            match elem_next {
                Some(prev) => elem_cursor = unwrap(nodes, prev),
                None => break,
            }
        }
        if width == 0 {
            return None;
        }
        match arity {
            None => arity = Some(width as u8),
            Some(existing) if u32::from(existing) == width => {}
            Some(_) => return None,
        }
        match next {
            Some(prev) => cursor = unwrap(nodes, prev),
            None => break,
        }
    }
    arity
}

/// Records one definition's relation, and the facts of a fact-set definition.
#[inline(always)]
fn declare(rir: &mut Rir, nodes: &[Node], source: &[u8], id: u32) -> Result<(), LowerFailure> {
    let item = nodes[id as usize];
    let head = header(nodes, id)?;
    if head.bracketed {
        // `def score[k] = …` and `def f[T](x) = …` are specialization, which is
        // second order.
        return Err(fragment(nodes[head.name as usize]));
    }
    let name = span_of(nodes[head.name as usize]);
    chain_of(rir, nodes, item.parent)?;
    let leading = chain_columns(rir, nodes);
    let declared = chain_len(nodes, head.arguments, Kind::Comma);
    let module = if item.parent == NONE {
        TOP
    } else {
        item.parent
    };

    let (arity, kind) = if head.arguments == NONE {
        match fact_set(nodes, source, item.b) {
            Some(width) if leading == 0 => (u32::from(width), REL_INPUT),
            // A fact set inside a parameterized module has no way to supply the
            // module's leading columns.
            Some(_) => return Err(fragment(nodes[head.name as usize])),
            // A definition with no parameter list and a formula body would be a
            // nullary relation, which the backend's fragment does not admit.
            None => return Err(fragment(nodes[head.name as usize])),
        }
    } else {
        (leading + declared, REL_DERIVED)
    };
    if arity == 0 || arity > u32::from(MAX_ARITY) {
        return Err(LowerFailure::budget(
            Budget::Arity,
            arity,
            u32::from(MAX_ARITY),
            name,
            item.start,
        ));
    }

    let relation = match rir.probe_relation(source, name, module) {
        Ok(existing) => {
            let record = rir.relations[existing as usize];
            if u32::from(record.arity) != arity || record.kind != kind {
                return Err(fragment_at(nodes[head.name as usize], record.site));
            }
            existing
        }
        Err(key) => {
            // Name parts: the module chain's spellings, outermost first, then
            // the definition's own. This is the flattening the architecture
            // note fixes.
            let part_count = u32::try_from(rir.chain.len())
                .ok()
                .and_then(|count| count.checked_add(1))
                .unwrap_or(u32::MAX);
            let parts = u8::try_from(part_count).map_err(|_| {
                LowerFailure::budget(
                    Budget::Parts,
                    part_count,
                    u32::from(u8::MAX),
                    name,
                    item.start,
                )
            })?;
            let parts_first = rir.names.len() as u32;
            for index in 0..rir.chain.len() {
                let spelling = module_name(nodes, rir.chain[index])?;
                rir.push_name(spelling)?;
            }
            rir.push_name(name)?;
            rir.declare_relation(
                name,
                item.start,
                module,
                parts_first,
                parts,
                arity as u8,
                kind,
                key,
            )?
        }
    };
    rir.relations[relation as usize].flags |= RELATION_FIXED;
    if kind == REL_INPUT {
        facts(rir, nodes, source, item.b, relation)?;
    }
    Ok(())
}

/// Records the tuples of a fact-set definition in O(N) time without allocation,
/// preserving exact left-to-right source, column, and interning order.
///
/// The parser produces a left-nested `Kind::Semi` spine of tuples. Pass one
/// walks the spine right-to-left and stages each tuple node ID in `rir.facts`,
/// then reverses the appended slice into left-to-right source order. Pass two
/// walks the staged slice left-to-right, collects each tuple's `Kind::Comma`
/// columns on the stack, and interns values in exact source order.
#[inline(always)]
fn facts(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    body: u32,
    relation: u32,
) -> Result<(), LowerFailure> {
    let arity = usize::from(rir.relations[relation as usize].arity);
    let base_facts = rir.facts.len();
    let col_base = rir.relations[relation as usize].columns as usize;
    let mut cursor = unwrap(nodes, body);
    loop {
        let current = nodes[cursor as usize];
        let (node, next) = if current.kind == NodeKind::Binary && current.operator == Kind::Semi {
            (current.b, Some(current.a))
        } else {
            (cursor, None)
        };
        if rir.facts.len() == rir.facts.capacity() {
            return Err(LowerFailure::budget(
                Budget::Facts,
                rir.facts.len() as u32 + 1,
                rir.facts.capacity() as u32,
                span_of(nodes[node as usize]),
                NONE,
            ));
        }
        rir.facts.push(Fact {
            relation,
            first: 0,
            last: 0,
            start: node,
        });
        match next {
            Some(prev) => cursor = unwrap(nodes, prev),
            None => break,
        }
    }
    rir.facts[base_facts..].reverse();

    let mut column_nodes = [0u32; 256];
    for fact_index in base_facts..rir.facts.len() {
        let node = rir.facts[fact_index].start;
        let mut elem_cursor = unwrap(nodes, node);
        let mut col = arity;
        loop {
            let elem = nodes[elem_cursor as usize];
            let (item_node, elem_next) =
                if elem.kind == NodeKind::Binary && elem.operator == Kind::Comma {
                    (elem.b, Some(elem.a))
                } else {
                    (elem_cursor, None)
                };
            col -= 1;
            column_nodes[col] = unwrap(nodes, item_node);
            match elem_next {
                Some(prev) => elem_cursor = unwrap(nodes, prev),
                None => break,
            }
        }
        let first = rir.fact_values.len() as u32;
        for (column, &element) in column_nodes[..arity].iter().enumerate() {
            let (kind, int, span) = constant(nodes, source, element)
                .ok_or_else(|| fragment(nodes[element as usize]))?;
            let value = rir.intern(source, kind, int, span)?;
            if rir.fact_values.len() == rir.fact_values.capacity() {
                return Err(LowerFailure::budget(
                    Budget::Facts,
                    rir.fact_values.len() as u32 + 1,
                    rir.fact_values.capacity() as u32,
                    span,
                    NONE,
                ));
            }
            rir.fact_values.push(value);
            let index = col_base + column;
            rir.columns[index] = merge_type(rir.columns[index], kind);
        }
        let last = rir.fact_values.len() as u32;
        rir.facts[fact_index] = Fact {
            relation,
            first,
            last,
            start: nodes[node as usize].start,
        };
    }
    Ok(())
}

/// Builds one definition's formula tree and distributes it into rules.
fn body<const SIGNED: bool>(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    id: u32,
) -> Result<(), LowerFailure> {
    let item = nodes[id as usize];
    let head = header(nodes, id)?;
    if head.arguments == NONE {
        // A fact-set definition; its relation and tuples are already recorded.
        return Ok(());
    }
    rir.forms.clear();
    rir.form_first.clear();
    rir.form_last.clear();
    rir.stage_literals.clear();
    rir.stage_terms.clear();
    rir.stage_term_spans.clear();
    rir.scope.clear();
    rir.conjuncts.clear();
    rir.members.clear();

    chain_of(rir, nodes, item.parent)?;
    let mut variables = 0u16;

    // Phase A: bind every variable the head introduces, module parameters
    // first — outermost module first, then the definition's own parameters, so
    // that a body parameter shadows a module parameter of the same spelling.
    for index in 0..rir.chain.len() {
        let module = rir.chain[index];
        let list = module_parameter_list(nodes, module);
        let count = chain_len(nodes, list, Kind::Comma);
        for position in 0..count {
            let element = chain_at(nodes, list, Kind::Comma, count, position);
            variables = bind(rir, nodes, element, variables, BIND_MODULE, module)?;
        }
    }
    let declared = chain_len(nodes, head.arguments, Kind::Comma);
    for position in 0..declared {
        let element = chain_at(nodes, head.arguments, Kind::Comma, declared, position);
        let n = nodes[element as usize];
        match n.kind {
            NodeKind::Atom if n.operator == Kind::Underscore => {}
            NodeKind::Atom if n.operator == Kind::Name => {
                variables = bind(rir, nodes, element, variables, BIND_PARAMETER, NONE)?;
            }
            NodeKind::Binary if n.operator == Kind::In => {
                let left = nodes[n.a as usize];
                if left.kind != NodeKind::Atom || left.operator != Kind::Name {
                    return Err(fragment(left));
                }
                variables = bind(rir, nodes, n.a, variables, BIND_PARAMETER, NONE)?;
            }
            _ => return Err(fragment(n)),
        }
    }

    // Phase B: the restriction literals an `x in D` parameter contributes,
    // staged first so that every rule of the definition carries them.
    let mut restrictions = 0u32;
    for position in 0..declared {
        let element = chain_at(nodes, head.arguments, Kind::Comma, declared, position);
        let n = nodes[element as usize];
        if n.kind == NodeKind::Binary && n.operator == Kind::In {
            let span = span_of(nodes[n.a as usize]);
            let var = rir.variable(source, span).expect("parameter just bound");
            restriction(rir, nodes, source, n.b, var)?;
            restrictions += 1;
        }
    }

    // Phase C: the head literal, whose terms are contiguous and staged after
    // every restriction literal's.
    let relation = rir
        .find_relation(
            source,
            span_of(nodes[head.name as usize]),
            if item.parent == NONE {
                TOP
            } else {
                item.parent
            },
        )
        .ok_or_else(|| fragment(nodes[head.name as usize]))?;
    let head_first = rir.stage_terms.len() as u32;
    let mut head_arity = 0u8;
    for index in 0..rir.chain.len() {
        let module = rir.chain[index];
        let list = module_parameter_list(nodes, module);
        let count = chain_len(nodes, list, Kind::Comma);
        for position in 0..count {
            let element = chain_at(nodes, list, Kind::Comma, count, position);
            let span = span_of(nodes[unwrap(nodes, element) as usize]);
            let var = in_scope_module_parameter(rir, source, span, module).ok_or_else(|| {
                LowerFailure::at(
                    ErrorCode::UnboundVariable,
                    span.start,
                    span.end,
                    nodes[module as usize].start,
                )
            })?;
            rir.stage_variable(var, span)?;
            head_arity += 1;
        }
    }
    for position in 0..declared {
        let element = chain_at(nodes, head.arguments, Kind::Comma, declared, position);
        let n = nodes[element as usize];
        match n.kind {
            NodeKind::Atom if n.operator == Kind::Underscore => {
                rir.stage_term(
                    Term {
                        value: 0,
                        var: 0,
                        kind: TERM_WILDCARD,
                        reserved: 0,
                    },
                    span_of(n),
                )?;
            }
            NodeKind::Binary if n.operator == Kind::In => {
                let span = span_of(nodes[n.a as usize]);
                let var = rir.variable(source, span).expect("parameter just bound");
                rir.stage_variable(var, span)?;
            }
            _ => {
                let span = span_of(n);
                let var = rir.variable(source, span).expect("parameter just bound");
                rir.stage_variable(var, span)?;
            }
        }
        head_arity += 1;
    }
    let head_literal = rir.stage_literal(Literal {
        relation,
        first: head_first,
        start: nodes[head.name as usize].start,
        end: nodes[head.name as usize].end,
        node: id,
        arity: head_arity,
        sign: SIGN_POSITIVE,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    })?;
    if u32::from(rir.relations[relation as usize].arity) != u32::from(head_arity) {
        return Err(fragment_at(
            nodes[head.name as usize],
            rir.relations[relation as usize].site,
        ));
    }
    rir.relations[relation as usize].flags |= RELATION_DERIVED_BY_RULE;

    let root = formula::<SIGNED>(rir, nodes, source, item.b, &mut variables)?;
    distribute::<SIGNED>(rir, nodes, id, head_literal, restrictions, root)
}

/// Binds one parameter name.
fn bind(
    rir: &mut Rir,
    nodes: &[Node],
    element: u32,
    variables: u16,
    flags: u16,
    owner: u32,
) -> Result<u16, LowerFailure> {
    let n = nodes[unwrap(nodes, element) as usize];
    if n.kind == NodeKind::Atom && n.operator == Kind::Underscore {
        return Ok(variables);
    }
    if n.kind != NodeKind::Atom || n.operator != Kind::Name {
        return Err(fragment(n));
    }
    if rir.scope.len() == rir.scope.capacity() {
        return Err(LowerFailure::budget(
            Budget::Variables,
            rir.scope.len() as u32 + 1,
            rir.scope.capacity() as u32,
            span_of(n),
            NONE,
        ));
    }
    rir.scope.push(Binding {
        start: n.start,
        end: n.end,
        var: variables,
        flags,
        reserved: owner,
    });
    Ok(variables + 1)
}

/// Stages the positive literal an `x in D` parameter restriction contributes.
fn restriction(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    domain: u32,
    var: u16,
) -> Result<(), LowerFailure> {
    let node = unwrap(nodes, domain);
    let n = nodes[node as usize];
    if n.kind == NodeKind::Binary && n.operator == Kind::Semi {
        return union_restriction(rir, nodes, source, node, var);
    }
    let (relation, instance) = match n.kind {
        NodeKind::Atom if n.operator == Kind::Name => {
            if let Some(incoming) = rir.incoming_variable(source, span_of(n), var) {
                let first = rir.stage_terms.len() as u32;
                rir.stage_variable(var, span_of(n))?;
                rir.stage_variable(incoming, span_of(n))?;
                rir.stage_literal(Literal {
                    relation: NONE,
                    first,
                    start: n.start,
                    end: n.end,
                    node,
                    arity: 2,
                    sign: SIGN_COMPARISON,
                    op: CMP_EQ,
                    flags: LITERAL_SINGLETON,
                    aggregate_column_or_guard_first: 0,
                    guard_last: 0,
                })?;
                rir.has_singletons = true;
                return Ok(());
            }
            (resolve_name(rir, nodes, source, node)?, NONE)
        }
        NodeKind::Qualified => {
            let mut base = node;
            while nodes[base as usize].kind == NodeKind::Qualified {
                base = nodes[base as usize].a;
            }
            if nodes[base as usize].kind == NodeKind::PartialApply {
                base = unwrap(nodes, nodes[base as usize].a);
            }
            if rir
                .variable(source, span_of(nodes[base as usize]))
                .is_some()
            {
                return Err(fragment(n));
            }
            qualified(rir, nodes, source, node)?
        }
        _ => return Err(fragment(n)),
    };
    let first = rir.stage_terms.len() as u32;
    if instance == NONE {
        leading_columns(rir, nodes, source, relation, node)?;
    } else {
        // Instantiation supplies module parameters, never the domain's own
        // columns. Checking the flattened arity alone would let an extra
        // module argument turn a binary relation into a unary domain.
        let mut owner = rir.relations[relation as usize].module;
        let mut expected = 0;
        while owner != TOP && owner != NONE {
            expected += module_parameters(nodes, owner);
            owner = ancestor(rir, owner, 1);
        }
        if chain_len(nodes, instance, Kind::Comma) != expected {
            return Err(fragment(n));
        }
        for position in 0..expected {
            let argument = chain_at(nodes, instance, Kind::Comma, expected, position);
            let supplied = nodes[unwrap(nodes, argument) as usize];
            if supplied.kind == NodeKind::Atom && supplied.operator == Kind::Underscore {
                return Err(fragment(supplied));
            }
        }
        instantiate(rir, nodes, source, instance)?;
    }
    rir.stage_variable(var, span_of(n))?;
    let arity = (rir.stage_terms.len() as u32 - first) as u8;
    check_arity(rir, relation, arity, span_of(n))?;
    if instance != NONE {
        record_column_types(rir, relation, first, arity);
    }
    rir.stage_literal(Literal {
        relation,
        first,
        start: n.start,
        end: n.end,
        node,
        arity,
        sign: SIGN_POSITIVE,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    })?;
    Ok(())
}

/// Stages membership in the set union of two named unary relations.
fn union_restriction(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    var: u16,
) -> Result<(), LowerFailure> {
    let n = nodes[node as usize];
    let span = span_of(n);
    let mut domains = [NONE; 2];
    for (position, leaf) in [n.a, n.b].into_iter().enumerate() {
        let leaf = unwrap(nodes, leaf);
        let record = nodes[leaf as usize];
        if record.kind != NodeKind::Atom
            || record.operator != Kind::Name
            || rir.variable(source, span_of(record)).is_some()
        {
            return Err(fragment(record));
        }
        let relation = resolve_name(rir, nodes, source, leaf)?;
        check_arity(rir, relation, 1, span_of(record))?;
        domains[position] = relation;
    }
    let union = witness_relation(rir, 1, span)?;
    for (branch, relation) in domains.into_iter().enumerate() {
        let head = push_variable_literal(rir, union, &[var], &[span], SIGN_POSITIVE, span)?;
        let first = push_variable_literal(rir, relation, &[var], &[span], SIGN_POSITIVE, span)?;
        if rir.rules.len() == rir.rules.capacity() {
            return Err(LowerFailure::budget(
                Budget::Rules,
                rir.rules.len() as u32 + 1,
                rir.rules.capacity() as u32,
                span,
                NONE,
            ));
        }
        rir.rules.push(Rule {
            head,
            first,
            last: first + 1,
            origin: node,
            vars: 0,
            order: 0,
            disjunct: branch as u16,
            stratum: 0,
            variables: 0,
            flags: RULE_SYNTHETIC,
            reserved: 0,
        });
    }
    let first = rir.stage_terms.len() as u32;
    rir.stage_variable(var, span)?;
    rir.stage_literal(Literal {
        relation: union,
        first,
        start: span.start,
        end: span.end,
        node,
        arity: 1,
        sign: SIGN_POSITIVE,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    })?;
    Ok(())
}

/// Builds the formula tree of one definition body, leaving its root form id.
fn formula<const SIGNED: bool>(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    body: u32,
    variables: &mut u16,
) -> Result<u32, LowerFailure> {
    rir.tasks.clear();
    rir.results.clear();
    push_task(
        rir,
        Task {
            node: body,
            stage: ENTER,
            a: NONE,
            mark: 0,
        },
    )?;
    while let Some(task) = rir.tasks.pop() {
        match task.stage {
            CLOSE_SCOPE => {
                if task.a == NONE {
                    rir.scope.truncate(task.mark as usize);
                } else {
                    close_negation(rir, nodes, task)?;
                }
            }
            COMBINE_AND | COMBINE_OR => {
                let right = rir.results.pop().expect("right operand");
                let left = rir.results.pop().expect("left operand");
                let span = span_of(nodes[task.node as usize]);
                let combined = if task.stage == COMBINE_AND {
                    if rir.forms[left as usize].kind == FORM_TRUE {
                        right
                    } else if rir.forms[right as usize].kind == FORM_TRUE {
                        left
                    } else {
                        rir.form(left, right, FORM_AND, span)?
                    }
                } else {
                    rir.form(left, right, FORM_OR, span)?
                };
                push_result(rir, combined)?;
            }
            _ => enter::<SIGNED>(rir, nodes, source, task.node, variables)?,
        }
    }
    Ok(rir.results.pop().expect("formula root"))
}

/// Wraps an inner form at its lexical boundary. Scope tasks with a variable
/// boundary share the existing close stage, keeping entry dispatch compact.
fn close_negation(rir: &mut Rir, nodes: &[Node], task: Task) -> Result<(), LowerFailure> {
    let root = rir.results.pop().expect("negated formula root");
    let span = span_of(nodes[task.node as usize]);
    let mut columns = [0u16; MAX_ARITY as usize];
    let mut arity = 0usize;
    // Only variables already in lexical scope at entry can escape.
    let end = rir.stage_terms.len();
    for term in &rir.stage_terms[task.mark as usize..end] {
        if term.kind != TERM_VARIABLE || u32::from(term.var) >= task.a {
            continue;
        }
        if columns[..arity].contains(&term.var) {
            continue;
        }
        if arity == columns.len() {
            return Err(LowerFailure::budget(
                Budget::Arity,
                arity as u32 + 1,
                u32::from(MAX_ARITY),
                span,
                NONE,
            ));
        }
        columns[arity] = term.var;
        arity += 1;
    }
    for position in 1..arity {
        let value = columns[position];
        let mut slot = position;
        while slot > 0 && columns[slot - 1] > value {
            columns[slot] = columns[slot - 1];
            slot -= 1;
        }
        columns[slot] = value;
    }
    let first = rir.stage_terms.len() as u32;
    for &var in &columns[..arity] {
        rir.stage_variable(var, span)?;
    }
    let literal = rir.stage_literal(Literal {
        relation: NONE,
        first,
        start: span.start,
        end: span.end,
        node: task.node,
        arity: arity as u8,
        sign: SIGN_NEGATIVE,
        op: 0,
        flags: LITERAL_FORMULA_NOT,
        aggregate_column_or_guard_first: root,
        guard_last: 0,
    })?;
    let form = rir.form(literal, NONE, FORM_LITERAL, span)?;
    push_result(rir, form)?;
    Ok(())
}

fn push_task(rir: &mut Rir, task: Task) -> Result<(), LowerFailure> {
    if rir.tasks.len() == rir.tasks.capacity() {
        return Err(LowerFailure::budget(
            Budget::Depth,
            rir.tasks.len() as u32 + 1,
            rir.tasks.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    rir.tasks.push(task);
    Ok(())
}

fn push_result(rir: &mut Rir, form: u32) -> Result<(), LowerFailure> {
    if rir.results.len() == rir.results.capacity() {
        return Err(LowerFailure::budget(
            Budget::Depth,
            rir.results.len() as u32 + 1,
            rir.results.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    rir.results.push(form);
    Ok(())
}

/// One step of the formula traversal.
fn enter<const SIGNED: bool>(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    variables: &mut u16,
) -> Result<(), LowerFailure> {
    let n = nodes[node as usize];
    match n.kind {
        NodeKind::Group => {
            if n.a == NONE {
                // Figure 4 of arXiv:2504.10323 separates the two empty
                // brackets: `()` is the empty tuple and so the true formula,
                // while `{}` is the empty relation and so the false one. A
                // rule body that is false derives nothing, and the rule
                // contract has no representation for that, so it is rejected
                // rather than silently dropped.
                if n.operator == Kind::LBrace {
                    return Err(fragment(n));
                }
                let form = rir.form(NONE, NONE, FORM_TRUE, span_of(n))?;
                return push_result(rir, form);
            }
            push_task(
                rir,
                Task {
                    node: n.a,
                    stage: ENTER,
                    a: NONE,
                    mark: 0,
                },
            )
        }
        NodeKind::Binary if matches!(n.operator, Kind::And | Kind::Comma) => {
            binary_task(rir, node, n.a, n.b, COMBINE_AND)
        }
        NodeKind::Binary if matches!(n.operator, Kind::Or | Kind::Semi) => {
            binary_task(rir, node, n.a, n.b, COMBINE_OR)
        }
        NodeKind::Binary
            if matches!(
                n.operator,
                Kind::Equal
                    | Kind::NotEqual
                    | Kind::Less
                    | Kind::LessEqual
                    | Kind::Greater
                    | Kind::GreaterEqual
            ) =>
        {
            if SIGNED && n.operator == Kind::Equal {
                let left = unwrap(nodes, n.a);
                let right = unwrap(nodes, n.b);
                let left_arithmetic = arithmetic(nodes[left as usize]);
                let right_arithmetic = arithmetic(nodes[right as usize]);
                if left_arithmetic || right_arithmetic {
                    if left_arithmetic && right_arithmetic {
                        return Err(fragment(n));
                    }
                    let (expression, result) = if left_arithmetic {
                        (left, right)
                    } else {
                        (right, left)
                    };
                    return integer_equality(rir, nodes, source, node, expression, result);
                }
            }
            // Arithmetic equality with a sum on the right defines a cost
            // variable. Keep it distinct from a Boolean comparison literal.
            if !SIGNED && n.operator == Kind::Equal {
                let left = unwrap(nodes, n.a);
                let right = unwrap(nodes, n.b);
                if arithmetic(nodes[left as usize]) {
                    return Err(cost_failure(nodes[left as usize]));
                }
                if arithmetic(nodes[right as usize]) {
                    let rhs = nodes[right as usize];
                    if rhs.kind != NodeKind::Binary || rhs.operator != Kind::Plus {
                        return Err(cost_failure(rhs));
                    }
                    return cost_definition(rir, nodes, source, node, left, right);
                }
            }
            // `s = agg[v: r(t…)]` is an aggregate literal, not a comparison:
            // the aggregate is computed over the certified closure of `r` at a
            // layer boundary and the enclosing rule reads its result relation.
            // Only `=` carries one — `s < sum[…]` would need the aggregate's
            // result in a comparison, which is a second literal the fragment
            // does not build — and only one side may be an aggregate.
            if n.operator == Kind::Equal {
                let left = aggregate_operator(nodes, source, n.a);
                let right = aggregate_operator(nodes, source, n.b);
                match (left, right) {
                    (Some(_), Some(_)) => return Err(fragment(n)),
                    (Some(op), None) => {
                        return aggregate(rir, nodes, source, node, n.a, n.b, op, variables)
                    }
                    (None, Some(op)) => {
                        return aggregate(rir, nodes, source, node, n.b, n.a, op, variables)
                    }
                    (None, None) => {}
                }
            }
            let op = match n.operator {
                Kind::Equal => CMP_EQ,
                Kind::NotEqual => CMP_NE,
                Kind::Less => CMP_LT,
                Kind::LessEqual => CMP_LE,
                Kind::Greater => CMP_GT,
                _ => CMP_GE,
            };
            let first = rir.stage_terms.len() as u32;
            term(rir, nodes, source, n.a)?;
            term(rir, nodes, source, n.b)?;
            // An ordering comparison is decided on integer payloads and is false
            // on anything else. A constant operand that is not an integer is the
            // one case a reader can see from the source, and it is always a
            // mistake — `x < "a"` can never hold — so it is refused here with
            // its span rather than quietly deriving nothing.
            if op >= CMP_LT {
                for offset in 0..2 {
                    let staged = rir.stage_terms[first as usize + offset];
                    if staged.kind == TERM_CONSTANT
                        && rir.values[staged.value as usize].kind != VALUE_INT
                    {
                        return Err(fragment(n));
                    }
                }
            }
            let literal = rir.stage_literal(Literal {
                relation: NONE,
                first,
                start: n.start,
                end: n.end,
                node,
                arity: 2,
                sign: SIGN_COMPARISON,
                op,
                flags: 0,
                aggregate_column_or_guard_first: 0,
                guard_last: 0,
            })?;
            let form = rir.form(literal, NONE, FORM_LITERAL, span_of(n))?;
            push_result(rir, form)
        }
        NodeKind::Prefix if n.operator == Kind::Exists => {
            let inner = nodes[unwrap(nodes, n.a) as usize];
            if inner.kind != NodeKind::Binary || inner.operator != Kind::Colon {
                return Err(fragment(n));
            }
            let mark = rir.scope.len() as u32;
            let count = chain_len(nodes, inner.a, Kind::Comma);
            let mut restricted = false;
            for position in 0..count {
                let element = chain_at(nodes, inner.a, Kind::Comma, count, position);
                let e = nodes[unwrap(nodes, element) as usize];
                let bound = if e.kind == NodeKind::Binary && e.operator == Kind::In {
                    restricted = true;
                    e.a
                } else {
                    element
                };
                *variables = bind(rir, nodes, bound, *variables, BIND_EXISTENTIAL, NONE)?;
            }
            let mut guard = NONE;
            if restricted {
                for position in 0..count {
                    let element = chain_at(nodes, inner.a, Kind::Comma, count, position);
                    let e = nodes[unwrap(nodes, element) as usize];
                    if e.kind == NodeKind::Binary && e.operator == Kind::In {
                        let span = span_of(nodes[unwrap(nodes, e.a) as usize]);
                        let var = rir.variable(source, span).expect("binder just bound");
                        let literal = rir.stage_literals.len() as u32;
                        restriction(rir, nodes, source, e.b, var)?;
                        let form = rir.form(literal, NONE, FORM_LITERAL, span_of(e))?;
                        guard = if guard == NONE {
                            form
                        } else {
                            rir.form(guard, form, FORM_AND, span_of(n))?
                        };
                    }
                }
            }
            push_task(
                rir,
                Task {
                    node,
                    stage: CLOSE_SCOPE,
                    a: NONE,
                    mark,
                },
            )?;
            if guard != NONE {
                push_result(rir, guard)?;
                push_task(
                    rir,
                    Task {
                        node,
                        stage: COMBINE_AND,
                        a: NONE,
                        mark: 0,
                    },
                )?;
            }
            push_task(
                rir,
                Task {
                    node: inner.b,
                    stage: ENTER,
                    a: NONE,
                    mark: 0,
                },
            )
        }
        NodeKind::Prefix if n.operator == Kind::Not => {
            let inner = unwrap(nodes, n.a);
            if nodes[inner as usize].kind == NodeKind::Apply {
                let literal = atom(rir, nodes, source, inner, SIGN_NEGATIVE)?;
                let form = rir.form(literal, NONE, FORM_LITERAL, span_of(n))?;
                return push_result(rir, form);
            }
            push_task(
                rir,
                Task {
                    node,
                    stage: CLOSE_SCOPE,
                    a: u32::from(*variables),
                    mark: rir.stage_terms.len() as u32,
                },
            )?;
            push_task(
                rir,
                Task {
                    node: inner,
                    stage: ENTER,
                    a: NONE,
                    mark: 0,
                },
            )
        }
        // `forall(x in D: F)` is the negated existential
        // `not exists(x: D(x) and not F)`, which the fragment expresses with one
        // witness relation per disjunct: `distribute` derives the witness from
        // the disjunct's own positive literals together with `D(x)` and
        // `not F`, and the enclosing rule reads the witness negatively. What is
        // staged here is the guards and the negated quantified formula, marked
        // so that `distribute` can find them; the expansion needs the
        // disjunct's literals and so cannot happen before distribution.
        NodeKind::Prefix if n.operator == Kind::Forall => {
            let inner = nodes[unwrap(nodes, n.a) as usize];
            if inner.kind != NodeKind::Binary || inner.operator != Kind::Colon {
                return Err(fragment(n));
            }
            let boundary = u32::from(*variables);
            let term_mark = rir.stage_terms.len() as u32;
            let mark = rir.scope.len();
            let count = chain_len(nodes, inner.a, Kind::Comma);
            for position in 0..count {
                let element = chain_at(nodes, inner.a, Kind::Comma, count, position);
                let e = nodes[unwrap(nodes, element) as usize];
                // A `x in D` binder binds `x`; a bare binder binds it too and
                // then fails range restriction in the witness rule, which is
                // the diagnostic a universal over an unrestricted domain
                // deserves.
                let bound = if e.kind == NodeKind::Binary && e.operator == Kind::In {
                    let left = nodes[e.a as usize];
                    if left.kind != NodeKind::Atom || left.operator != Kind::Name {
                        return Err(fragment(left));
                    }
                    e.a
                } else {
                    element
                };
                *variables = bind(rir, nodes, bound, *variables, BIND_EXISTENTIAL, NONE)?;
            }
            let guards_first = rir.stage_literals.len() as u32;
            for position in 0..count {
                let element = chain_at(nodes, inner.a, Kind::Comma, count, position);
                let e = nodes[unwrap(nodes, element) as usize];
                if e.kind == NodeKind::Binary && e.operator == Kind::In {
                    let span = span_of(nodes[e.a as usize]);
                    let var = rir.variable(source, span).expect("binder just bound");
                    restriction(rir, nodes, source, e.b, var)?;
                }
            }
            let guards_last = rir.stage_literals.len() as u32;
            let quantified = unwrap(nodes, inner.b);
            if nodes[quantified as usize].kind != NodeKind::Apply {
                push_task(
                    rir,
                    Task {
                        node,
                        stage: CLOSE_SCOPE,
                        a: NONE,
                        mark: mark as u32,
                    },
                )?;
                push_task(
                    rir,
                    Task {
                        node,
                        stage: CLOSE_SCOPE,
                        a: boundary,
                        mark: term_mark,
                    },
                )?;
                let mut guard = NONE;
                for literal in guards_first..guards_last {
                    let form = rir.form(literal, NONE, FORM_LITERAL, span_of(n))?;
                    guard = if guard == NONE {
                        form
                    } else {
                        rir.form(guard, form, FORM_AND, span_of(n))?
                    };
                }
                if guard != NONE {
                    push_result(rir, guard)?;
                    push_task(
                        rir,
                        Task {
                            node,
                            stage: COMBINE_AND,
                            a: NONE,
                            mark: 0,
                        },
                    )?;
                }
                push_task(
                    rir,
                    Task {
                        node: quantified,
                        stage: CLOSE_SCOPE,
                        a: u32::from(*variables),
                        mark: rir.stage_terms.len() as u32,
                    },
                )?;
                return push_task(
                    rir,
                    Task {
                        node: quantified,
                        stage: ENTER,
                        a: NONE,
                        mark: 0,
                    },
                );
            }
            let literal = atom(rir, nodes, source, quantified, SIGN_NEGATIVE)?;
            rir.scope.truncate(mark);
            let record = &mut rir.stage_literals[literal as usize];
            record.flags |= LITERAL_FORALL;
            record.aggregate_column_or_guard_first = guards_first;
            record.guard_last = guards_last;
            let form = rir.form(literal, NONE, FORM_LITERAL, span_of(n))?;
            push_result(rir, form)
        }
        NodeKind::Apply => {
            let literal = atom(rir, nodes, source, node, SIGN_POSITIVE)?;
            let form = rir.form(literal, NONE, FORM_LITERAL, span_of(n))?;
            push_result(rir, form)
        }
        NodeKind::Atom if n.operator == Kind::True => {
            let form = rir.form(NONE, NONE, FORM_TRUE, span_of(n))?;
            push_result(rir, form)
        }
        _ => Err(fragment(n)),
    }
}

/// The aggregate operator a node names, if it is an aggregate application.
///
/// The shape is `agg[…]`: a square-bracket application whose base is the bare
/// name `count`, `min`, `max` or `sum`. These are ordinary names rather than
/// keywords — the scanner has no token for them — so this is a spelling test,
/// and a source that defines its own relation called `sum` and applies it with
/// square brackets writes an aggregate. That is the surface Rel offers and the
/// report's "Semantics adopted" records it as a deliberate reading.
fn aggregate_operator(nodes: &[Node], source: &[u8], node: u32) -> Option<u8> {
    let n = nodes[unwrap(nodes, node) as usize];
    if n.kind != NodeKind::PartialApply {
        return None;
    }
    let base = nodes[unwrap(nodes, n.a) as usize];
    if base.kind != NodeKind::Atom || base.operator != Kind::Name {
        return None;
    }
    let span = span_of(base);
    let spelling = &source[span.start as usize..span.end as usize];
    AGG_NAMES
        .iter()
        .find(|(name, _)| *name == spelling)
        .map(|(_, op)| *op)
}

/// Builds one aggregate literal from `s = agg[v: r(t₁ … t_k)]`.
///
/// The literal the enclosing rule reads is the atom over the aggregate's own
/// result relation: its terms are the body's arguments other than the
/// aggregated one, in body order, followed by the result. `relation` is the
/// relation being aggregated, so the stratifier makes the non-monotone edge and
/// the layer assignment puts the aggregate strictly after it. The
/// `aggregate_column_or_guard_first` field gives the aggregated argument's
/// position, which is all the backend needs to
/// recover the body's layout, since every other position is a group key in
/// order.
///
/// The fragment: exactly one binder, a body that is one positive application,
/// the binder occurring exactly once in it, no anonymous argument, and the
/// result a variable. Each is a `REL0504` with its own span. A constant argument
/// is admitted and becomes a group-key column the atom reads back as a constant,
/// which is what makes an aggregate over a module member work.
#[allow(clippy::too_many_arguments)]
fn aggregate(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    aggregate_node: u32,
    result_node: u32,
    op: u8,
    variables: &mut u16,
) -> Result<(), LowerFailure> {
    let whole = nodes[node as usize];
    let agg = nodes[unwrap(nodes, aggregate_node) as usize];
    let arguments = nodes[unwrap(nodes, agg.b) as usize];
    if arguments.kind != NodeKind::Binary || arguments.operator != Kind::Colon {
        return Err(fragment(arguments));
    }
    if chain_len(nodes, arguments.a, Kind::Comma) != 1 {
        // Several binders would aggregate over a tuple, which needs a notion of
        // which column the operator applies to that the surface does not give.
        return Err(fragment(arguments));
    }
    // The result must be a variable of the enclosing rule: it is what the
    // aggregate relation's last column binds. A constant there would be a
    // comparison against an aggregate, which is a second literal.
    let result = nodes[unwrap(nodes, result_node) as usize];
    if result.kind != NodeKind::Atom || result.operator != Kind::Name {
        return Err(fragment(result));
    }
    let result_span = span_of(result);
    let Some(result_var) = rir.variable(source, result_span) else {
        return Err(fragment(result));
    };

    // The binder is in scope only while the body is built.
    let mark = rir.scope.len() as u32;
    let binder = rir.scope.len();
    *variables = bind(rir, nodes, arguments.a, *variables, BIND_EXISTENTIAL, NONE)?;
    if rir.scope.len() == binder {
        // `_` as the binder: nothing to aggregate over.
        return Err(fragment(arguments));
    }
    let bound = rir.scope[binder].var;
    let body = unwrap(nodes, arguments.b);
    if nodes[body as usize].kind != NodeKind::Apply {
        let result = aggregate_body(
            rir,
            nodes,
            source,
            node,
            body,
            bound,
            result_var,
            result_span,
            op,
        );
        rir.scope.truncate(mark as usize);
        return result;
    }
    let literal = atom(rir, nodes, source, body, SIGN_AGGREGATE)?;
    rir.scope.truncate(mark as usize);

    let record = rir.stage_literals[literal as usize];
    let first = record.first as usize;
    let width = usize::from(record.arity);
    let mut position = usize::MAX;
    for offset in 0..width {
        let term = rir.stage_terms[first + offset];
        if term.kind == TERM_WILDCARD {
            // An anonymous argument in an aggregated body is an existential
            // inside an aggregate: projection would turn it into a fresh rule
            // variable that the aggregate then appears to bind, a variable the
            // enclosing rule never wrote. Refused at the construct.
            return Err(fragment(whole));
        }
        if term.kind == TERM_CONSTANT {
            // A constant argument stays a group-key column and needs no special
            // treatment: the aggregate groups by every position but the
            // aggregated one, so the constant's value is one of the result
            // relation's columns and the atom reads it back as a constant term
            // that selects exactly that group. This is what makes an aggregate
            // over a module member work, the member reference's leading column
            // being such a constant.
            continue;
        }
        if term.var == bound {
            if position != usize::MAX {
                // The binder twice would make one body column two group keys.
                return Err(fragment(whole));
            }
            position = offset;
        }
    }
    if position == usize::MAX {
        return Err(fragment(whole));
    }
    // The atom's terms: the group keys in body order, then the result. The
    // aggregated column is removed in place, so the staged range stays
    // contiguous and the literal keeps its arity.
    for offset in position..width - 1 {
        rir.stage_terms[first + offset] = rir.stage_terms[first + offset + 1];
        rir.stage_term_spans[first + offset] = rir.stage_term_spans[first + offset + 1];
    }
    rir.stage_terms[first + width - 1] = Term {
        value: 0,
        var: result_var,
        kind: TERM_VARIABLE,
        reserved: 0,
    };
    rir.stage_term_spans[first + width - 1] = result_span;
    let staged = &mut rir.stage_literals[literal as usize];
    staged.op = op;
    staged.start = whole.start;
    staged.end = whole.end;
    staged.node = node;
    staged.aggregate_column_or_guard_first = position as u32;
    staged.guard_last = 0;
    let form = rir.form(literal, NONE, FORM_LITERAL, span_of(whole))?;
    push_result(rir, form)
}

/// Projects a bounded positive join before applying a scalar aggregate.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn aggregate_body(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    body: u32,
    bound: u16,
    result: u16,
    result_span: Span,
    op: u8,
) -> Result<(), LowerFailure> {
    let whole = nodes[node as usize];
    let span = span_of(whole);
    let mut pending = [NONE; MAX_BODY as usize + 1];
    pending[0] = body;
    let mut remaining = 1;
    let first_body = rir.stage_literals.len() as u32;
    let mut count = 0;
    let mut keys = [0u16; MAX_ARITY as usize];
    let mut spans = [Span::default(); MAX_ARITY as usize];
    let mut key_count = 0;
    let mut binder_span = None;
    while remaining != 0 {
        remaining -= 1;
        let current = unwrap(nodes, pending[remaining]);
        let n = nodes[current as usize];
        if n.kind == NodeKind::Binary && n.operator == Kind::And {
            if remaining + 2 > pending.len() {
                return Err(fragment(n));
            }
            pending[remaining] = n.b;
            pending[remaining + 1] = n.a;
            remaining += 2;
            continue;
        }
        if n.kind != NodeKind::Apply || count == MAX_BODY {
            return Err(fragment(n));
        }
        count += 1;
        let staged = atom(rir, nodes, source, current, SIGN_POSITIVE)?;
        let literal = rir.stage_literals[staged as usize];
        for offset in 0..usize::from(literal.arity) {
            let index = literal.first as usize + offset;
            let term = rir.stage_terms[index];
            if term.kind == TERM_WILDCARD {
                return Err(fragment(n));
            }
            if term.kind == TERM_CONSTANT {
                continue;
            }
            if term.var == bound {
                binder_span = Some(rir.stage_term_spans[index]);
            } else if !keys[..key_count].contains(&term.var) {
                if key_count == MAX_ARITY as usize - 1 {
                    return Err(fragment(whole));
                }
                keys[key_count] = term.var;
                spans[key_count] = rir.stage_term_spans[index];
                key_count += 1;
            }
        }
    }
    let Some(binder_span) = binder_span else {
        return Err(fragment(whole));
    };
    let last_body = rir.stage_literals.len() as u32;
    keys[key_count] = bound;
    spans[key_count] = binder_span;
    let arity = (key_count + 1) as u8;
    let relation = witness_relation(rir, arity, span)?;
    let head = push_variable_literal(
        rir,
        relation,
        &keys[..key_count + 1],
        &spans[..key_count + 1],
        SIGN_POSITIVE,
        span,
    )?;
    let first = rir.literals.len() as u32;
    for staged in first_body..last_body {
        copy_literal(rir, staged, span)?;
    }
    if rir.rules.len() == rir.rules.capacity() {
        return Err(LowerFailure::budget(
            Budget::Rules,
            rir.rules.len() as u32 + 1,
            rir.rules.capacity() as u32,
            span,
            NONE,
        ));
    }
    rir.rules.push(Rule {
        head,
        first,
        last: rir.literals.len() as u32,
        origin: node,
        vars: 0,
        order: 0,
        disjunct: 0,
        stratum: 0,
        variables: 0,
        flags: RULE_SYNTHETIC,
        reserved: 0,
    });
    let first = rir.stage_terms.len() as u32;
    for index in 0..key_count {
        rir.stage_variable(keys[index], spans[index])?;
    }
    rir.stage_variable(result, result_span)?;
    let literal = rir.stage_literal(Literal {
        relation,
        first,
        start: whole.start,
        end: whole.end,
        node,
        arity,
        sign: SIGN_AGGREGATE,
        op,
        flags: 0,
        aggregate_column_or_guard_first: key_count as u32,
        guard_last: 0,
    })?;
    let form = rir.form(literal, NONE, FORM_LITERAL, span)?;
    push_result(rir, form)
}

fn binary_task(rir: &mut Rir, node: u32, a: u32, b: u32, combine: u32) -> Result<(), LowerFailure> {
    push_task(
        rir,
        Task {
            node,
            stage: combine,
            a: NONE,
            mark: 0,
        },
    )?;
    push_task(
        rir,
        Task {
            node: b,
            stage: ENTER,
            a: NONE,
            mark: 0,
        },
    )?;
    push_task(
        rir,
        Task {
            node: a,
            stage: ENTER,
            a: NONE,
            mark: 0,
        },
    )
}

/// Builds one literal from an application node.
fn atom(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    sign: u8,
) -> Result<u32, LowerFailure> {
    let n = nodes[node as usize];
    if n.kind != NodeKind::Apply {
        return Err(fragment(n));
    }
    let callee = unwrap(nodes, n.a);
    let arguments = n.b;
    let count = chain_len(nodes, arguments, Kind::Comma);
    let callee_node = nodes[callee as usize];
    let (relation, instance) = match callee_node.kind {
        NodeKind::Atom if callee_node.operator == Kind::Name => {
            (resolve_name(rir, nodes, source, callee)?, NONE)
        }
        NodeKind::Entity => (resolve_name(rir, nodes, source, callee)?, NONE),
        NodeKind::Qualified => qualified(rir, nodes, source, callee)?,
        // A variable or an expression applied to arguments is higher-order
        // application, which backend v1 has no representation for.
        _ => return Err(fragment(callee_node)),
    };
    let first = rir.stage_terms.len() as u32;
    if instance == NONE {
        leading_columns(rir, nodes, source, relation, callee)?;
    } else {
        instantiate(rir, nodes, source, instance)?;
    }
    for position in 0..count {
        let element = chain_at(nodes, arguments, Kind::Comma, count, position);
        term(rir, nodes, source, element)?;
    }
    let staged = rir.stage_terms.len() as u32 - first;
    if staged > u32::from(MAX_ARITY) {
        let site = rir.relations[relation as usize].site;
        return Err(LowerFailure::budget(
            Budget::Arity,
            staged,
            u32::from(MAX_ARITY),
            span_of(n),
            site,
        ));
    }
    let arity = staged as u8;
    check_arity(rir, relation, arity, span_of(n))?;
    record_column_types(rir, relation, first, arity);
    rir.stage_literal(Literal {
        relation,
        first,
        start: n.start,
        end: n.end,
        node,
        arity,
        sign,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    })
}

#[inline(always)]
fn check_arity(rir: &mut Rir, relation: u32, arity: u8, span: Span) -> Result<(), LowerFailure> {
    let existing = rir.relations[relation as usize];
    if existing.flags & RELATION_FIXED == 0 {
        let columns = rir.push_columns(arity, span)?;
        let record = &mut rir.relations[relation as usize];
        record.arity = arity;
        record.columns = columns;
        record.flags |= RELATION_FIXED;
        return Ok(());
    }
    if existing.arity != arity {
        return Err(LowerFailure::at(
            ErrorCode::OutsideFragment,
            span.start,
            span.end,
            existing.site,
        ));
    }
    Ok(())
}

fn record_column_types(rir: &mut Rir, relation: u32, first: u32, arity: u8) {
    let base = rir.relations[relation as usize].columns as usize;
    for column in 0..usize::from(arity) {
        let term = rir.stage_terms[first as usize + column];
        if term.kind != TERM_CONSTANT {
            continue;
        }
        let kind = rir.values[term.value as usize].kind;
        rir.columns[base + column] = merge_type(rir.columns[base + column], kind);
    }
}

/// The module node of a relation's owner chain at `level` steps above it.
fn ancestor(rir: &Rir, owner: u32, level: u32) -> u32 {
    let mut module = owner;
    for _ in 0..level {
        module = rir
            .modules
            .iter()
            .find(|m| m.node == module)
            .map_or(TOP, |record| record.parent);
    }
    module
}

/// The leading columns a relation's owning module chain contributes, filled
/// from the module parameters in scope. A reference from outside the module
/// leaves them unsupplied, which is `REL0501`.
fn leading_columns(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    relation: u32,
    reference: u32,
) -> Result<u32, LowerFailure> {
    let owner = rir.relations[relation as usize].module;
    if owner == TOP || owner == NONE {
        return Ok(0);
    }
    let mut depth = 0;
    let mut module = owner;
    while module != TOP && module != NONE {
        depth += 1;
        module = ancestor(rir, module, 1);
    }
    let mut filled = 0;
    for level in (0..depth).rev() {
        let module = ancestor(rir, owner, level);
        let list = module_parameter_list(nodes, module);
        let count = chain_len(nodes, list, Kind::Comma);
        for position in 0..count {
            let element = chain_at(nodes, list, Kind::Comma, count, position);
            let span = span_of(nodes[unwrap(nodes, element) as usize]);
            let var = match in_scope_module_parameter(rir, source, span, module) {
                Some(var) => var,
                None => {
                    let node = nodes[reference as usize];
                    return Err(LowerFailure::at(
                        ErrorCode::UnboundVariable,
                        node.start,
                        node.end,
                        nodes[module as usize].start,
                    ));
                }
            };
            rir.stage_variable(var, span)?;
            filled += 1;
        }
    }
    Ok(filled)
}

fn in_scope_module_parameter(rir: &Rir, source: &[u8], span: Span, module: u32) -> Option<u16> {
    for binding in &rir.scope {
        if binding.flags & BIND_MODULE != 0
            && binding.reserved == module
            && same(
                source,
                span,
                Span {
                    start: binding.start,
                    end: binding.end,
                },
            )
        {
            return Some(binding.var);
        }
    }
    None
}

/// Stages the terms of an `M[a, b]:f` instantiation, which supplies the
/// module's leading columns explicitly.
fn instantiate(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    arguments: u32,
) -> Result<(), LowerFailure> {
    let count = chain_len(nodes, arguments, Kind::Comma);
    for position in 0..count {
        let element = chain_at(nodes, arguments, Kind::Comma, count, position);
        term(rir, nodes, source, element)?;
    }
    Ok(())
}

/// Resolves a qualified member spine `M:f` or `M[a]:f`, returning the relation
/// and the instantiation argument list.
fn qualified(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
) -> Result<(u32, u32), LowerFailure> {
    let mut steps = 0u32;
    let mut current = node;
    loop {
        let n = nodes[current as usize];
        if n.kind != NodeKind::Qualified {
            break;
        }
        steps += 1;
        current = n.a;
    }
    let mut base = nodes[current as usize];
    let mut instance = NONE;
    if base.kind == NodeKind::PartialApply {
        instance = base.b;
        base = nodes[base.a as usize];
    }
    if base.kind != NodeKind::Atom || base.operator != Kind::Name {
        return Err(fragment(base));
    }
    let base_span = span_of(base);
    // A qualified spine's base is a bare name, so it resolves the way every
    // bare name does: innermost owner first, then outward, and the top level
    // last. The chain holds the outermost module first, so it is walked from
    // its end. Until 2026-09-15 the top level was probed first here, so a
    // top-level module shadowed a nested module of the same spelling inside
    // the enclosing module's bodies; the analogous defect in `resolve_name`
    // was fixed the same day.
    let owner_of = |module: u32| {
        rir.modules.iter().find(|m| {
            m.parent == module
                && same(
                    source,
                    base_span,
                    Span {
                        start: m.start,
                        end: m.end,
                    },
                )
        })
    };
    let mut module = NONE;
    let mut position = rir.chain.len();
    while position > 0 {
        position -= 1;
        if let Some(record) = owner_of(rir.chain[position]) {
            module = record.node;
            break;
        }
    }
    if module == NONE {
        match owner_of(TOP) {
            Some(record) => module = record.node,
            None => return Err(fragment(base)),
        }
    }
    let mut relation = NONE;
    for step in 0..steps {
        let mut descents = steps - 1 - step;
        let mut at = node;
        while descents > 0 {
            at = nodes[at as usize].a;
            descents -= 1;
        }
        let name = nodes[nodes[at as usize].b as usize];
        let span = span_of(name);
        if let Some(record) = rir.modules.iter().find(|m| {
            m.parent == module
                && same(
                    source,
                    span,
                    Span {
                        start: m.start,
                        end: m.end,
                    },
                )
        }) {
            module = record.node;
            continue;
        }
        match rir.find_relation(source, span, module) {
            Some(index) => relation = index,
            None => return Err(fragment(name)),
        }
        if step + 1 != steps {
            // Symbol-keyed access into a relation.
            return Err(fragment(name));
        }
    }
    if relation == NONE {
        return Err(fragment(base));
    }
    Ok((relation, instance))
}

/// Resolves a bare relation name against the body's module chain, declaring an
/// external input relation on first sight.
fn resolve_name(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
) -> Result<u32, LowerFailure> {
    let n = nodes[node as usize];
    let span = span_of(n);
    // Innermost owner first, as the module-scope contract requires: the chain
    // holds the outermost module first, so it is walked from its end, and the
    // top level is probed last. Until 2026-09-15 the top level was probed
    // first, so a top-level definition shadowed a module's own member of the
    // same spelling inside that module's bodies.
    let mut position = rir.chain.len();
    while position > 0 {
        position -= 1;
        if let Ok(index) = rir.probe_relation(source, span, rir.chain[position]) {
            return Ok(index);
        }
    }
    // The top-level miss carries the key the free-name declaration below
    // takes; nothing between that probe and the declaration writes the index.
    let top_key = match rir.probe_relation(source, span, TOP) {
        Ok(index) => return Ok(index),
        Err(key) => key,
    };
    // A free name: an external input relation, global whatever module the use
    // sits in, with its arity fixed by the first application.
    let parts_first = rir.names.len() as u32;
    rir.push_name(span)?;
    rir.declare_relation(span, n.start, TOP, parts_first, 1, 0, REL_INPUT, top_key)
}

/// Stages one argument term.
fn term(rir: &mut Rir, nodes: &[Node], source: &[u8], node: u32) -> Result<(), LowerFailure> {
    let inner = unwrap(nodes, node);
    let n = nodes[inner as usize];
    if n.kind == NodeKind::Atom && n.operator == Kind::Underscore {
        return rir.stage_term(
            Term {
                value: 0,
                var: 0,
                kind: TERM_WILDCARD,
                reserved: 0,
            },
            span_of(n),
        );
    }
    if n.kind == NodeKind::Atom && n.operator == Kind::Name {
        let span = span_of(n);
        return match rir.variable(source, span) {
            Some(var) => rir.stage_variable(var, span),
            // A relation in a term position is a higher-order argument.
            None => Err(fragment(n)),
        };
    }
    match constant(nodes, source, inner) {
        Some((kind, int, span)) => {
            let value = rir.intern(source, kind, int, span)?;
            rir.stage_term(
                Term {
                    value,
                    var: 0,
                    kind: TERM_CONSTANT,
                    reserved: 0,
                },
                span,
            )
        }
        None => Err(fragment(n)),
    }
}

/// Stages one finite signed binary equality, with operand columns first.
fn integer_equality(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    expression: u32,
    result: u32,
) -> Result<(), LowerFailure> {
    let binary = nodes[expression as usize];
    let op = match binary.operator {
        Kind::Plus => ARITH_ADD,
        Kind::Minus => ARITH_SUBTRACT,
        Kind::Star => ARITH_MULTIPLY,
        _ => return Err(fragment(binary)),
    };
    let first = rir.stage_terms.len() as u32;
    for element in [binary.a, binary.b, result] {
        term(rir, nodes, source, element)?;
        let value = *rir.stage_terms.last().expect("staged integer term");
        if value.kind != TERM_VARIABLE && value.kind != TERM_CONSTANT {
            return Err(fragment(nodes[unwrap(nodes, element) as usize]));
        }
    }
    let target = rir.stage_terms[first as usize + 2];
    if target.kind == TERM_CONSTANT && rir.values[target.value as usize].kind != VALUE_INT {
        return Err(fragment(nodes[result as usize]));
    }
    let zero = rir.intern(source, VALUE_INT, 0, span_of(binary))?;
    let whole = nodes[node as usize];
    let literal = rir.stage_literal(Literal {
        relation: NONE,
        first,
        start: whole.start,
        end: whole.end,
        node,
        arity: 3,
        sign: SIGN_AGGREGATE,
        op,
        flags: LITERAL_ARITHMETIC,
        aggregate_column_or_guard_first: 2,
        guard_last: zero,
    })?;
    let form = rir.form(literal, NONE, FORM_LITERAL, span_of(whole))?;
    push_result(rir, form)
}

/// Captures the joint positive operand support of one distributed branch.
#[allow(clippy::too_many_arguments)]
fn integer_operand_relation(
    rir: &mut Rir,
    definition: u32,
    marker: u32,
    restrictions: u32,
    conjunct: Span,
    disjunct: u16,
    span: Span,
) -> Result<u32, LowerFailure> {
    let record = rir.stage_literals[marker as usize];
    let operands = [
        rir.stage_terms[record.first as usize],
        rir.stage_terms[record.first as usize + 1],
    ];
    let relation = witness_relation(
        rir,
        3,
        Span {
            start: record.start,
            end: record.end,
        },
    )?;
    let columns = rir.relations[relation as usize].columns as usize;
    for (position, operand) in operands.iter().enumerate() {
        if operand.kind == TERM_CONSTANT {
            rir.columns[columns + position] =
                merge_type(TYPE_UNKNOWN, rir.values[operand.value as usize].kind);
        }
    }
    rir.columns[columns + 2] = TYPE_INT;
    if operands.iter().all(|term| term.kind == TERM_CONSTANT) {
        // A constant pair is a source-bound hidden input, without an empty rule.
        rir.relations[relation as usize].kind = REL_INPUT;
        rir.relations[relation as usize].flags &= !RELATION_DERIVED_BY_RULE;
        if rir.facts.len() == rir.facts.capacity() {
            return Err(LowerFailure::budget(
                Budget::Facts,
                rir.facts.len() as u32 + 1,
                rir.facts.capacity() as u32,
                span,
                NONE,
            ));
        }
        if rir.fact_values.len() + 3 > rir.fact_values.capacity() {
            return Err(LowerFailure::budget(
                Budget::Facts,
                rir.fact_values.len() as u32 + 3,
                rir.fact_values.capacity() as u32,
                span,
                NONE,
            ));
        }
        let first = rir.fact_values.len() as u32;
        for value in [operands[0].value, operands[1].value, record.guard_last] {
            rir.fact_values.push(value);
        }
        rir.facts.push(Fact {
            relation,
            first,
            last: first + 3,
            start: record.start,
        });
        return Ok(relation);
    }
    let head = copy_literal(rir, marker, span)?;
    let first_term = rir.literals[head as usize].first as usize;
    rir.terms[first_term + 2] = Term {
        value: record.guard_last,
        var: 0,
        kind: TERM_CONSTANT,
        reserved: 0,
    };
    let head_record = &mut rir.literals[head as usize];
    head_record.relation = relation;
    head_record.sign = SIGN_POSITIVE;
    head_record.op = 0;
    head_record.flags = 0;
    head_record.aggregate_column_or_guard_first = 0;
    head_record.guard_last = 0;
    let first = rir.literals.len() as u32;
    for staged in 0..restrictions {
        copy_literal(rir, staged, span)?;
    }
    for member in conjunct.start..conjunct.end {
        let staged = rir.members[member as usize];
        let source = rir.stage_literals[staged as usize];
        if (source.sign == SIGN_POSITIVE && source.relation != NONE && source.flags == 0)
            || source.flags & LITERAL_SINGLETON != 0
        {
            copy_literal(rir, staged, span)?;
        }
    }
    if rir.rules.len() == rir.rules.capacity() {
        return Err(LowerFailure::budget(
            Budget::Rules,
            rir.rules.len() as u32 + 1,
            rir.rules.capacity() as u32,
            span,
            NONE,
        ));
    }
    rir.rules.push(Rule {
        head,
        first,
        last: rir.literals.len() as u32,
        origin: definition,
        vars: 0,
        order: 0,
        disjunct,
        stratum: 0,
        variables: 0,
        flags: RULE_SYNTHETIC,
        reserved: 0,
    });
    Ok(relation)
}

fn arithmetic(node: Node) -> bool {
    node.kind == NodeKind::Binary
        && matches!(
            node.operator,
            Kind::Plus
                | Kind::Minus
                | Kind::Star
                | Kind::Slash
                | Kind::Percent
                | Kind::Power
                | Kind::CustomAdd
                | Kind::CustomMul
                | Kind::CustomOp
        )
}

fn cost_failure(node: Node) -> LowerFailure {
    LowerFailure::at(ErrorCode::CostExpression, node.start, node.end, NONE)
}

/// Stage a defining equality as target followed by nonnegative summands.
/// The explicit stack flattens left- or right-associated addition without
/// recursion and keeps the source order of the terms.
fn cost_definition(
    rir: &mut Rir,
    nodes: &[Node],
    source: &[u8],
    node: u32,
    left: u32,
    right: u32,
) -> Result<(), LowerFailure> {
    let target = rir.stage_terms.len() as u32;
    term(rir, nodes, source, left).map_err(|_| cost_failure(nodes[left as usize]))?;
    if rir.stage_terms[target as usize].kind != TERM_VARIABLE {
        return Err(cost_failure(nodes[left as usize]));
    }
    let mut stack = [NONE; 32];
    let mut top = 1usize;
    stack[0] = right;
    let mut summands = 0u8;
    let mut saw_plus = false;
    while top != 0 {
        top -= 1;
        let current = unwrap(nodes, stack[top]);
        let expression = nodes[current as usize];
        if expression.kind == NodeKind::Binary && expression.operator == Kind::Plus {
            saw_plus = true;
            if top + 2 > stack.len() {
                return Err(cost_failure(expression));
            }
            // Push right then left, so the left operand is emitted first.
            stack[top] = expression.b;
            stack[top + 1] = expression.a;
            top += 2;
            continue;
        }
        if arithmetic(expression) || expression.kind == NodeKind::Binary {
            return Err(cost_failure(expression));
        }
        if summands == MAX_COST_SUMMANDS {
            return Err(cost_failure(expression));
        }
        term(rir, nodes, source, current).map_err(|_| cost_failure(expression))?;
        let staged = rir.stage_terms.last().copied().expect("staged cost term");
        let staged_target = rir.stage_terms[target as usize];
        if staged.kind == TERM_VARIABLE && staged.var == staged_target.var {
            return Err(cost_failure(expression));
        }
        if staged.kind == TERM_CONSTANT {
            let value = rir.values[staged.value as usize];
            if value.kind != VALUE_INT || value.int < 0 {
                return Err(cost_failure(expression));
            }
        }
        summands += 1;
    }
    if !saw_plus || summands == 0 {
        return Err(cost_failure(nodes[right as usize]));
    }
    let literal = rir.stage_literal(Literal {
        relation: NONE,
        first: target,
        start: nodes[node as usize].start,
        end: nodes[node as usize].end,
        node,
        arity: summands + 1,
        sign: SIGN_COST_DEFINITION,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    })?;
    rir.has_cost_definitions = true;
    let form = rir.form(literal, NONE, FORM_LITERAL, span_of(nodes[node as usize]))?;
    push_result(rir, form)
}

/// Distributes one definition's formula tree into one rule per disjunct.
///
/// The form pool is in post-order, so one forward sweep computes each node's
/// disjunct range from its children's: a literal is one conjunct, an `or`
/// concatenates, and an `and` is the cross product with the declared expansion
/// bound.
fn distribute<const SIGNED: bool>(
    rir: &mut Rir,
    nodes: &[Node],
    definition: u32,
    head: u32,
    restrictions: u32,
    root: u32,
) -> Result<(), LowerFailure> {
    let special =
        LITERAL_FORALL | LITERAL_FORMULA_NOT | if SIGNED { LITERAL_ARITHMETIC } else { 0 };
    let bound = rir.limits.disjuncts;
    let item = nodes[definition as usize];
    let span = Span {
        start: item.start,
        end: item.end,
    };
    for index in 0..rir.forms.len() {
        let form = rir.forms[index];
        let first = rir.conjuncts.len() as u32;
        match form.kind {
            FORM_TRUE => {
                let members = rir.members.len() as u32;
                push_conjunct(rir, members, members, span)?;
            }
            FORM_LITERAL => {
                let members = rir.members.len() as u32;
                push_member(rir, form.a, span)?;
                let end = rir.members.len() as u32;
                push_conjunct(rir, members, end, span)?;
            }
            FORM_OR => {
                for side in [form.a, form.b] {
                    let (lo, hi) = (rir.form_first[side as usize], rir.form_last[side as usize]);
                    for position in lo..hi {
                        let conjunct = rir.conjuncts[position as usize];
                        push_conjunct(rir, conjunct.start, conjunct.end, span)?;
                    }
                }
            }
            _ => {
                let (la, lb) = (form.a as usize, form.b as usize);
                let (left_lo, left_hi) = (rir.form_first[la], rir.form_last[la]);
                let (right_lo, right_hi) = (rir.form_first[lb], rir.form_last[lb]);
                for left in left_lo..left_hi {
                    for right in right_lo..right_hi {
                        let a = rir.conjuncts[left as usize];
                        let b = rir.conjuncts[right as usize];
                        let members = rir.members.len() as u32;
                        for position in a.start..a.end {
                            let member = rir.members[position as usize];
                            push_member(rir, member, span)?;
                        }
                        for position in b.start..b.end {
                            let member = rir.members[position as usize];
                            push_member(rir, member, span)?;
                        }
                        let end = rir.members.len() as u32;
                        push_conjunct(rir, members, end, span)?;
                    }
                }
            }
        }
        let last = rir.conjuncts.len() as u32;
        if last - first > bound {
            return Err(LowerFailure {
                start: span.start,
                end: span.end,
                related: NONE,
                found: last - first,
                limit: bound,
                code: ErrorCode::DisjunctionBound,
                budget: Budget::Disjuncts,
            });
        }
        rir.form_first[index] = first;
        rir.form_last[index] = last;
    }

    let (lo, hi) = (rir.form_first[root as usize], rir.form_last[root as usize]);
    for (disjunct, position) in (lo..hi).enumerate() {
        let conjunct = rir.conjuncts[position as usize];
        // Every `forall` of this disjunct becomes its own witness relation and
        // rule, emitted before the enclosing rule's literal range opens so that
        // the range stays one half-open interval. The witness is per disjunct
        // because its body is the disjunct's own positive literals, which is
        // what binds the witness's columns.
        rir.results.clear();
        for member in conjunct.start..conjunct.end {
            let staged = rir.members[member as usize];
            if rir.stage_literals[staged as usize].flags & special == 0 {
                continue;
            }
            let witness =
                if SIGNED && rir.stage_literals[staged as usize].flags & LITERAL_ARITHMETIC != 0 {
                    integer_operand_relation(
                        rir,
                        definition,
                        staged,
                        restrictions,
                        conjunct,
                        disjunct as u16,
                        span,
                    )?
                } else {
                    scoped_witness::<SIGNED>(
                        rir,
                        definition,
                        staged,
                        restrictions,
                        conjunct,
                        disjunct as u16,
                        span,
                    )?
                };
            push_result(rir, staged)?;
            push_result(rir, witness)?;
        }
        let head_literal = copy_literal(rir, head, span)?;
        let first = rir.literals.len() as u32;
        for staged in 0..restrictions {
            copy_literal(rir, staged, span)?;
        }
        for member in conjunct.start..conjunct.end {
            let literal = rir.members[member as usize];
            if rir.stage_literals[literal as usize].flags & special == 0 {
                copy_literal(rir, literal, span)?;
                continue;
            }
            // The enclosing rule reads the witness negatively over exactly the
            // columns the witness rule's head carries, so the literal is a copy
            // of that head with its sign flipped.
            let mut witness = NONE;
            let mut slot = 0;
            while slot + 1 < rir.results.len() {
                if rir.results[slot] == literal {
                    witness = rir.results[slot + 1];
                    break;
                }
                slot += 2;
            }
            debug_assert_ne!(witness, NONE, "every forall marker has a witness");
            if SIGNED && rir.stage_literals[literal as usize].flags & LITERAL_ARITHMETIC != 0 {
                let emitted = copy_literal(rir, literal, span)?;
                let record = &mut rir.literals[emitted as usize];
                record.relation = witness;
                record.flags = 0;
                record.aggregate_column_or_guard_first = 2;
                record.guard_last = 0;
            } else {
                clone_rule_literal(rir, witness, SIGN_NEGATIVE, span)?;
            }
        }
        let last = rir.literals.len() as u32;
        if last == first {
            // A rule with no body atom derives its head unconditionally, which
            // the contract has no representation for.
            return Err(LowerFailure::at(
                ErrorCode::OutsideFragment,
                span.start,
                span.end,
                item.start,
            ));
        }
        if rir.rules.len() == rir.rules.capacity() {
            return Err(LowerFailure::budget(
                Budget::Rules,
                rir.rules.len() as u32 + 1,
                rir.rules.capacity() as u32,
                span,
                NONE,
            ));
        }
        rir.rules.push(Rule {
            head: head_literal,
            first,
            last,
            origin: definition,
            vars: 0,
            order: 0,
            disjunct: disjunct as u16,
            stratum: 0,
            variables: 0,
            flags: 0,
            reserved: 0,
        });
    }
    Ok(())
}

fn push_conjunct(rir: &mut Rir, first: u32, last: u32, span: Span) -> Result<(), LowerFailure> {
    if rir.conjuncts.len() == rir.conjuncts.capacity() {
        return Err(LowerFailure::budget(
            Budget::Rules,
            rir.conjuncts.len() as u32 + 1,
            rir.conjuncts.capacity() as u32,
            span,
            NONE,
        ));
    }
    rir.conjuncts.push(Span {
        start: first,
        end: last,
    });
    Ok(())
}

fn push_member(rir: &mut Rir, literal: u32, span: Span) -> Result<(), LowerFailure> {
    if rir.members.len() == rir.members.capacity() {
        return Err(LowerFailure::budget(
            Budget::Literals,
            rir.members.len() as u32 + 1,
            rir.members.capacity() as u32,
            span,
            NONE,
        ));
    }
    rir.members.push(literal);
    Ok(())
}

/// Declares the witness relation of one `forall`. It has no source spelling;
/// the closing pass names it `fa_<id>`, and it is filtered from readout and
/// kept in the certificate, because it is part of what was proved.
fn witness_relation(rir: &mut Rir, arity: u8, span: Span) -> Result<u32, LowerFailure> {
    if arity == 0 || arity > MAX_ARITY {
        return Err(LowerFailure::budget(
            Budget::Arity,
            u32::from(arity),
            u32::from(MAX_ARITY),
            span,
            NONE,
        ));
    }
    if rir.relations.len() == rir.relations.capacity() {
        return Err(LowerFailure::budget(
            Budget::Relations,
            rir.relations.len() as u32 + 1,
            rir.relations.capacity() as u32,
            span,
            NONE,
        ));
    }
    let columns = rir.push_columns(arity, span)?;
    let id = rir.relations.len() as u32;
    rir.relations.push(Relation {
        start: span.start,
        end: span.end,
        site: span.start,
        name: 0,
        columns,
        module: TOP,
        parts: 0,
        arity,
        kind: REL_AUXILIARY,
        flags: RELATION_DERIVED_BY_RULE | RELATION_FIXED | RELATION_WITNESS,
        stratum: 0,
        // Witnesses are not entered in the relation index: they have no source
        // spelling, so no name resolution can reach one.
        filter: 0,
    });
    rir.output.push(Span::default());
    Ok(id)
}

/// Appends one literal over the given definition-local variables, in the order
/// they are given, directly into the rule pools. Each column carries the span
/// of the variable's own spelling, so a range-restriction failure over a
/// synthetic literal still names the variable a reader wrote.
fn push_variable_literal(
    rir: &mut Rir,
    relation: u32,
    columns: &[u16],
    spans: &[Span],
    sign: u8,
    span: Span,
) -> Result<u32, LowerFailure> {
    if rir.literals.len() == rir.literals.capacity() {
        return Err(LowerFailure::budget(
            Budget::Literals,
            rir.literals.len() as u32 + 1,
            rir.literals.capacity() as u32,
            span,
            NONE,
        ));
    }
    if rir.terms.len() + columns.len() > rir.terms.capacity() {
        return Err(LowerFailure::budget(
            Budget::Terms,
            (rir.terms.len() + columns.len()) as u32,
            rir.terms.capacity() as u32,
            span,
            NONE,
        ));
    }
    let first = rir.terms.len() as u32;
    for (position, &var) in columns.iter().enumerate() {
        rir.terms.push(Term {
            value: 0,
            var,
            kind: TERM_VARIABLE,
            reserved: 0,
        });
        rir.term_spans.push(spans[position]);
    }
    let id = rir.literals.len() as u32;
    rir.literals.push(Literal {
        relation,
        first,
        start: span.start,
        end: span.end,
        node: NONE,
        arity: columns.len() as u8,
        sign,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    });
    Ok(id)
}

/// Appends a copy of one literal already in the rule pools, with its own term
/// range and the given sign.
fn clone_rule_literal(
    rir: &mut Rir,
    literal: u32,
    sign: u8,
    span: Span,
) -> Result<u32, LowerFailure> {
    let record = rir.literals[literal as usize];
    if rir.literals.len() == rir.literals.capacity() {
        return Err(LowerFailure::budget(
            Budget::Literals,
            rir.literals.len() as u32 + 1,
            rir.literals.capacity() as u32,
            span,
            NONE,
        ));
    }
    if rir.terms.len() + usize::from(record.arity) > rir.terms.capacity() {
        return Err(LowerFailure::budget(
            Budget::Terms,
            (rir.terms.len() + usize::from(record.arity)) as u32,
            rir.terms.capacity() as u32,
            span,
            NONE,
        ));
    }
    let first = rir.terms.len() as u32;
    for offset in 0..usize::from(record.arity) {
        let index = record.first as usize + offset;
        let term = rir.terms[index];
        let term_span = rir.term_spans[index];
        rir.terms.push(term);
        rir.term_spans.push(term_span);
    }
    let id = rir.literals.len() as u32;
    rir.literals.push(Literal {
        first,
        sign,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
        ..record
    });
    Ok(id)
}

/// Expands nested scoped witnesses with the same bounded stack as form building.
#[allow(clippy::too_many_arguments)]
fn scoped_witness<const SIGNED: bool>(
    rir: &mut Rir,
    definition: u32,
    marker: u32,
    restrictions: u32,
    conjunct: Span,
    disjunct: u16,
    span: Span,
) -> Result<u32, LowerFailure> {
    let special =
        LITERAL_FORALL | LITERAL_FORMULA_NOT | if SIGNED { LITERAL_ARITHMETIC } else { 0 };
    let root = rir.stage_literals[marker as usize];
    if SIGNED && root.flags & LITERAL_ARITHMETIC != 0 {
        return Err(LowerFailure::at(
            ErrorCode::OutsideFragment,
            root.start,
            root.end,
            NONE,
        ));
    }
    if rir.stage_literals[marker as usize].flags & LITERAL_FORMULA_NOT == 0 {
        return forall_witness(
            rir,
            definition,
            marker,
            restrictions,
            conjunct,
            disjunct,
            span,
        );
    }
    let support = rir.conjuncts.len() as u32;
    push_conjunct(rir, conjunct.start, conjunct.end, span)?;
    rir.tasks.clear();
    push_task(
        rir,
        Task {
            node: marker,
            stage: WITNESS_ENTER,
            a: support,
            mark: 0,
        },
    )?;
    while let Some(task) = rir.tasks.pop() {
        let context = if task.stage == WITNESS_FINISH {
            Span::default()
        } else {
            rir.conjuncts[task.a as usize]
        };
        match task.stage {
            WITNESS_FINISH => push_result(rir, task.node)?,
            WITNESS_EMIT => {
                let mut nested = 0usize;
                for member in context.start..context.end {
                    let literal = rir.stage_literals[rir.members[member as usize] as usize];
                    nested += usize::from(literal.flags & special != 0);
                }
                let base = rir.results.len() - nested;
                // Each branch owns its head terms: projection numbers rules
                // independently and must not rewrite a sibling's head.
                let head = clone_rule_literal(rir, task.node, SIGN_POSITIVE, span)?;
                let first = rir.literals.len() as u32;
                for staged in 0..restrictions {
                    copy_literal(rir, staged, span)?;
                }
                let mut child = base;
                for member in context.start..context.end {
                    let staged = rir.members[member as usize];
                    if rir.stage_literals[staged as usize].flags & special == 0 {
                        copy_literal(rir, staged, span)?;
                    } else {
                        let head = rir.results[child];
                        child += 1;
                        clone_rule_literal(rir, head, SIGN_NEGATIVE, span)?;
                    }
                }
                rir.results.truncate(base);
                let last = rir.literals.len() as u32;
                if rir.rules.len() == rir.rules.capacity() {
                    return Err(LowerFailure::budget(
                        Budget::Rules,
                        rir.rules.len() as u32 + 1,
                        rir.rules.capacity() as u32,
                        span,
                        NONE,
                    ));
                }
                rir.rules.push(Rule {
                    head,
                    first,
                    last,
                    origin: definition,
                    vars: 0,
                    order: 0,
                    disjunct,
                    stratum: 0,
                    variables: 0,
                    flags: RULE_SYNTHETIC,
                    reserved: 0,
                });
            }
            _ => {
                let record = rir.stage_literals[task.node as usize];
                if SIGNED && record.flags & LITERAL_ARITHMETIC != 0 {
                    return Err(LowerFailure::at(
                        ErrorCode::OutsideFragment,
                        record.start,
                        record.end,
                        NONE,
                    ));
                }
                if record.flags & LITERAL_FORMULA_NOT == 0 {
                    let head = forall_witness(
                        rir,
                        definition,
                        task.node,
                        restrictions,
                        context,
                        disjunct,
                        span,
                    )?;
                    push_result(rir, head)?;
                    continue;
                }
                let site = Span {
                    start: record.start,
                    end: record.end,
                };
                if record.arity == 0 {
                    return Err(LowerFailure {
                        start: site.start,
                        end: site.end,
                        related: NONE,
                        found: 0,
                        limit: 0,
                        code: ErrorCode::OutsideFragment,
                        budget: Budget::ClosedNegation,
                    });
                }
                let mut columns = [0u16; MAX_ARITY as usize];
                let mut spans = [Span::default(); MAX_ARITY as usize];
                for offset in 0..usize::from(record.arity) {
                    columns[offset] = rir.stage_terms[record.first as usize + offset].var;
                    spans[offset] = rir.stage_term_spans[record.first as usize + offset];
                }
                let relation = witness_relation(rir, record.arity, site)?;
                let head = push_variable_literal(
                    rir,
                    relation,
                    &columns[..usize::from(record.arity)],
                    &spans[..usize::from(record.arity)],
                    SIGN_POSITIVE,
                    site,
                )?;
                push_task(
                    rir,
                    Task {
                        node: head,
                        stage: WITNESS_FINISH,
                        a: 0,
                        mark: 0,
                    },
                )?;
                let root = record.aggregate_column_or_guard_first as usize;
                for position in (rir.form_first[root]..rir.form_last[root]).rev() {
                    let inner = rir.conjuncts[position as usize];
                    let first = rir.members.len() as u32;
                    // Context may bind a free column only through positive atoms
                    // on this branch. Negative siblings are never support.
                    for member in context.start..context.end {
                        let staged = rir.members[member as usize];
                        let literal = rir.stage_literals[staged as usize];
                        if (literal.sign == SIGN_POSITIVE
                            && literal.relation != NONE
                            && literal.flags == 0)
                            || literal.flags & LITERAL_SINGLETON != 0
                        {
                            push_member(rir, staged, span)?;
                        }
                    }
                    for member in inner.start..inner.end {
                        let staged = rir.members[member as usize];
                        push_member(rir, staged, span)?;
                    }
                    let last = rir.members.len() as u32;
                    let combined = rir.conjuncts.len() as u32;
                    push_conjunct(rir, first, last, span)?;
                    push_task(
                        rir,
                        Task {
                            node: head,
                            stage: WITNESS_EMIT,
                            a: combined,
                            mark: 0,
                        },
                    )?;
                    for member in (first..last).rev() {
                        let staged = rir.members[member as usize];
                        if rir.stage_literals[staged as usize].flags & special != 0 {
                            push_task(
                                rir,
                                Task {
                                    node: staged,
                                    stage: WITNESS_ENTER,
                                    a: combined,
                                    mark: 0,
                                },
                            )?;
                        }
                    }
                }
            }
        }
    }
    Ok(rir.results.pop().expect("scoped witness head"))
}

/// Whether one of a `forall`'s guard literals binds this definition-local
/// variable, which is what distinguishes a quantified variable from a free one.
///
/// Singleton guards (`x in a`) place the quantified variable in column 0 and
/// the outer alias in column 1. Relation guards (`x in D` or `x in M[a]:D`)
/// place any enclosing module parameters first and append the quantified
/// variable in the last column.
fn guarded(rir: &Rir, guards: Span, var: u16) -> bool {
    for staged in guards.start..guards.end {
        let record = rir.stage_literals[staged as usize];
        if record.arity == 0 {
            continue;
        }
        let bound_offset = if record.flags & LITERAL_SINGLETON != 0 {
            0
        } else {
            usize::from(record.arity) - 1
        };
        let term = rir.stage_terms[record.first as usize + bound_offset];
        if term.kind == TERM_VARIABLE && term.var == var {
            return true;
        }
    }
    false
}

/// Expands one `forall` marker of one disjunct into its witness relation and
/// rule, and returns the witness rule's head literal.
///
/// The witness of `forall(x in D: F)` holds the free variables of `F` — every
/// variable the guards do not bind — and is derived from the disjunct's own
/// positive literals together with `D(x)` and `not F`. The disjunct's positive
/// literals are what range-restrict those columns: the enclosing rule asks
/// `not witness(Y)` only at values of `Y` those same literals produce, and at
/// such a `Y` the witness holds exactly when some `x` in `D` falsifies `F`. So
/// the witness is the negated existential, and the enclosing rule's negative
/// literal over it is the universal.
#[allow(clippy::too_many_arguments)]
fn forall_witness(
    rir: &mut Rir,
    definition: u32,
    marker: u32,
    restrictions: u32,
    conjunct: Span,
    disjunct: u16,
    span: Span,
) -> Result<u32, LowerFailure> {
    let record = rir.stage_literals[marker as usize];
    let guards = Span {
        start: record.aggregate_column_or_guard_first,
        end: record.guard_last,
    };
    let marker_span = Span {
        start: record.start,
        end: record.end,
    };
    let mut columns = [0u16; MAX_ARITY as usize];
    let mut spans = [Span::default(); MAX_ARITY as usize];
    let mut arity = 0usize;
    if rir.has_singletons {
        for guard in guards.start..guards.end {
            let alias = rir.stage_literals[guard as usize];
            if alias.flags & LITERAL_SINGLETON == 0 {
                continue;
            }
            let mut source_var = rir.stage_terms[alias.first as usize + 1].var;
            loop {
                let previous = source_var;
                for other in guards.start..guards.end {
                    let other = rir.stage_literals[other as usize];
                    if other.flags & LITERAL_SINGLETON != 0
                        && rir.stage_terms[other.first as usize].var == source_var
                    {
                        source_var = rir.stage_terms[other.first as usize + 1].var;
                        break;
                    }
                }
                if previous == source_var {
                    break;
                }
            }
            if columns[..arity].contains(&source_var) {
                continue;
            }
            if arity == columns.len() {
                return Err(LowerFailure::budget(
                    Budget::Arity,
                    arity as u32 + 1,
                    u32::from(MAX_ARITY),
                    marker_span,
                    NONE,
                ));
            }
            columns[arity] = source_var;
            spans[arity] = rir.stage_term_spans[alias.first as usize + 1];
            arity += 1;
        }
    }
    for offset in 0..usize::from(record.arity) {
        let index = record.first as usize + offset;
        let term = rir.stage_terms[index];
        let term_span = rir.stage_term_spans[index];
        if term.kind == TERM_CONSTANT {
            continue;
        }
        if term.kind == TERM_WILDCARD {
            // An anonymous argument under a universal is an existential inside
            // it — "for every x there is some y" — and the fragment's single
            // negation has no representation for the inner quantifier.
            return Err(LowerFailure::at(
                ErrorCode::OutsideFragment,
                term_span.start,
                term_span.end,
                NONE,
            ));
        }
        if guarded(rir, guards, term.var) {
            continue;
        }
        let mut seen = false;
        for &column in &columns[..arity] {
            seen |= column == term.var;
        }
        if seen {
            continue;
        }
        if arity == columns.len() {
            return Err(LowerFailure::budget(
                Budget::Arity,
                arity as u32 + 1,
                u32::from(MAX_ARITY),
                marker_span,
                NONE,
            ));
        }
        columns[arity] = term.var;
        spans[arity] = term_span;
        arity += 1;
    }
    if arity == 0 {
        // Every variable of the quantified formula is quantified, so the
        // universal is a closed sentence and its witness would be nullary.
        return Err(LowerFailure {
            start: marker_span.start,
            end: marker_span.end,
            related: NONE,
            found: 0,
            limit: 0,
            code: ErrorCode::OutsideFragment,
            budget: Budget::ClosedForall,
        });
    }
    // Ascending column order, by insertion over at most four entries, so the
    // witness is a function of the rule rather than of the order the quantified
    // formula happened to write its arguments.
    for position in 1..arity {
        let value = columns[position];
        let value_span = spans[position];
        let mut slot = position;
        while slot > 0 && columns[slot - 1] > value {
            columns[slot] = columns[slot - 1];
            spans[slot] = spans[slot - 1];
            slot -= 1;
        }
        columns[slot] = value;
        spans[slot] = value_span;
    }
    let relation = witness_relation(rir, arity as u8, marker_span)?;
    let head = push_variable_literal(
        rir,
        relation,
        &columns[..arity],
        &spans[..arity],
        SIGN_POSITIVE,
        marker_span,
    )?;
    let first = rir.literals.len() as u32;
    for staged in 0..restrictions {
        copy_literal(rir, staged, span)?;
    }
    for member in conjunct.start..conjunct.end {
        let staged = rir.members[member as usize];
        let other = rir.stage_literals[staged as usize];
        if other.sign != SIGN_POSITIVE
            || other.relation == NONE
            || other.flags & LITERAL_FORALL != 0
        {
            continue;
        }
        copy_literal(rir, staged, span)?;
    }
    for staged in guards.start..guards.end {
        copy_literal(rir, staged, span)?;
    }
    let negated = copy_literal(rir, marker, span)?;
    let copy = &mut rir.literals[negated as usize];
    copy.flags = 0;
    copy.aggregate_column_or_guard_first = 0;
    copy.guard_last = 0;
    let last = rir.literals.len() as u32;
    if rir.rules.len() == rir.rules.capacity() {
        return Err(LowerFailure::budget(
            Budget::Rules,
            rir.rules.len() as u32 + 1,
            rir.rules.capacity() as u32,
            marker_span,
            NONE,
        ));
    }
    rir.rules.push(Rule {
        head,
        first,
        last,
        origin: definition,
        vars: 0,
        order: 0,
        disjunct,
        stratum: 0,
        variables: 0,
        flags: RULE_SYNTHETIC,
        reserved: 0,
    });
    Ok(head)
}

/// Copies one staged literal into the rule pools, with its own term range so
/// projection can renumber each rule's variables independently.
fn copy_literal(rir: &mut Rir, staged: u32, span: Span) -> Result<u32, LowerFailure> {
    let literal = rir.stage_literals[staged as usize];
    if rir.literals.len() == rir.literals.capacity() {
        return Err(LowerFailure::budget(
            Budget::Literals,
            rir.literals.len() as u32 + 1,
            rir.literals.capacity() as u32,
            span,
            NONE,
        ));
    }
    if rir.terms.len() + usize::from(literal.arity) > rir.terms.capacity() {
        return Err(LowerFailure::budget(
            Budget::Terms,
            (rir.terms.len() + usize::from(literal.arity)) as u32,
            rir.terms.capacity() as u32,
            span,
            NONE,
        ));
    }
    let first = rir.terms.len() as u32;
    for offset in 0..usize::from(literal.arity) {
        let index = literal.first as usize + offset;
        rir.terms.push(rir.stage_terms[index]);
        rir.term_spans.push(rir.stage_term_spans[index]);
    }
    let id = rir.literals.len() as u32;
    rir.literals.push(Literal { first, ..literal });
    Ok(id)
}
