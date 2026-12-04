//! The normalizing passes over the relational IR: existential projection,
//! range restriction, stratification, body planning and domain closing.
//!
//! Each is a bounded in-place traversal of pools `Workspace::new` reserved. No
//! pass recurses, allocates or grows a pool; a pass that cannot proceed returns
//! a `REL05xx` [`LowerFailure`] with its spans and, for a budget, its numbers.

use super::super::{ErrorCode, NONE};
use super::{
    BindSite, BodyPolicy, Budget, Component, Edge, Literal, LowerFailure, Lowering, Relation, Rir,
    Rule, Span, Term, Value, VarBinding, AGG_MIN, LITERAL_SINGLETON, MAX_ARITY, MAX_NAME,
    MAX_RELATIONS, MAX_RULES, MAX_VARIABLES, RELATION_AGGREGATED, RELATION_DERIVED_BY_RULE,
    RELATION_NEGATED, RELATION_WITNESS, REL_AUXILIARY, REL_DERIVED, REL_INPUT, RULE_BINARIZED,
    RULE_SYNTHETIC, SIGN_AGGREGATE, SIGN_COMPARISON, SIGN_COST_DEFINITION, SIGN_NEGATIVE,
    SIGN_POSITIVE, TERM_CONSTANT, TERM_VARIABLE, TERM_WILDCARD, TOP, TYPE_INT, TYPE_KINDS,
    TYPE_UNKNOWN, VALUE_ENTITY, VALUE_TEXT,
};

const UNMAPPED: u16 = u16::MAX;
const ON_STACK: u32 = 1;
const VISITED: u32 = 2;

/// Collapses directed singleton aliases within each distributed rule.
/// Alias targets were introduced after their sources, so IDs strictly decrease.
pub(super) fn singleton_aliases(rir: &mut Rir) {
    let mut literal_cursor = 0u32;
    let mut term_cursor = 0u32;
    for index in 0..rir.rules.len() {
        let rule = rir.rules[index];
        let head = rir.literals[rule.head as usize];
        for offset in 0..usize::from(head.arity) {
            singleton_term(rir, rule, head.first as usize + offset);
        }
        for literal in rule.first..rule.last {
            let record = rir.literals[literal as usize];
            if record.flags & LITERAL_SINGLETON != 0 {
                continue;
            }
            for offset in 0..usize::from(record.arity) {
                singleton_term(rir, rule, record.first as usize + offset);
            }
        }
        // Every rule owns a head followed by its body, in pool order. Move
        // retained records only after this rule's alias lookups have finished.
        debug_assert!(literal_cursor <= rule.head && rule.head < rule.first);
        compact_singleton_literal(rir, rule.head, literal_cursor, &mut term_cursor);
        rir.rules[index].head = literal_cursor;
        literal_cursor += 1;
        rir.rules[index].first = literal_cursor;
        for literal in rule.first..rule.last {
            if rir.literals[literal as usize].flags & LITERAL_SINGLETON == 0 {
                compact_singleton_literal(rir, literal, literal_cursor, &mut term_cursor);
                literal_cursor += 1;
            }
        }
        rir.rules[index].last = literal_cursor;
    }
    rir.literals.truncate(literal_cursor as usize);
    rir.terms.truncate(term_cursor as usize);
    rir.term_spans.truncate(term_cursor as usize);
}

fn compact_singleton_literal(rir: &mut Rir, source: u32, target: u32, term_cursor: &mut u32) {
    let mut record = rir.literals[source as usize];
    debug_assert!(*term_cursor <= record.first);
    for offset in 0..u32::from(record.arity) {
        let from = (record.first + offset) as usize;
        let to = (*term_cursor + offset) as usize;
        rir.terms[to] = rir.terms[from];
        rir.term_spans[to] = rir.term_spans[from];
    }
    record.first = *term_cursor;
    *term_cursor += u32::from(record.arity);
    rir.literals[target as usize] = record;
}

fn singleton_term(rir: &mut Rir, rule: Rule, index: usize) {
    if rir.terms[index].kind != TERM_VARIABLE {
        return;
    }
    let mut var = rir.terms[index].var;
    loop {
        let previous = var;
        for literal in rule.first..rule.last {
            let record = rir.literals[literal as usize];
            if record.flags & LITERAL_SINGLETON != 0 && rir.terms[record.first as usize].var == var
            {
                var = rir.terms[record.first as usize + 1].var;
                break;
            }
        }
        if previous == var {
            break;
        }
        debug_assert!(var < previous);
    }
    rir.terms[index].var = var;
}

/// Existential projection and per-rule variable numbering.
///
/// Variables are numbered per definition while the body is built, because that
/// is the scope the binders live in; after distribution each rule carries only
/// the subset of them its own literals mention, so this pass renumbers them by
/// first occurrence in head-then-body order and records each one's span. Every
/// wildcard becomes a fresh rule-local variable here, which is what makes an
/// anonymous argument an existential projection and a wildcard in the head an
/// unbound variable the next pass rejects.
pub(super) fn project(rir: &mut Rir) -> Result<(), LowerFailure> {
    if rir.var_map.len() != rir.limits.binders as usize {
        rir.var_map.clear();
        rir.var_map.resize(rir.limits.binders as usize, UNMAPPED);
    }
    for index in 0..rir.rules.len() {
        let rule = rir.rules[index];
        let base = rir.vars.len() as u32;
        let mut next = 0u16;
        // The definition-local slots this rule mapped, so the map is restored
        // without a bulk clear of a pool sized to the binder limit. One slot
        // wider than the variables budget, because the assignment that overruns
        // the budget writes the map before the check refuses it and must be
        // restored too: `Rir::clear` does not clear this pool, so a slot left
        // behind by a failed lowering would renumber the next one.
        let mut touched = [UNMAPPED; MAX_VARIABLES as usize + 1];
        let mut result = number(rir, rule.head, base, &mut next, &mut touched);
        if result.is_ok() {
            for literal in rule.first..rule.last {
                result = number(rir, literal, base, &mut next, &mut touched);
                if result.is_err() {
                    break;
                }
            }
        }
        // `next` is how far the numbering got, on the failing path as well as
        // on the successful one, so this restores every slot either wrote.
        for slot in &touched[..usize::from(next).min(touched.len())] {
            if *slot != UNMAPPED {
                rir.var_map[usize::from(*slot)] = UNMAPPED;
            }
        }
        result?;
        let record = &mut rir.rules[index];
        record.vars = base;
        record.variables = next as u8;
    }
    Ok(())
}

fn number(
    rir: &mut Rir,
    literal: u32,
    base: u32,
    next: &mut u16,
    touched: &mut [u16; MAX_VARIABLES as usize + 1],
) -> Result<(), LowerFailure> {
    let record = rir.literals[literal as usize];
    for offset in 0..usize::from(record.arity) {
        let index = record.first as usize + offset;
        let term = rir.terms[index];
        let span = rir.term_spans[index];
        let assigned = match term.kind {
            TERM_CONSTANT => continue,
            TERM_WILDCARD => {
                let assigned = *next;
                *next += 1;
                assigned
            }
            _ => {
                let slot = usize::from(term.var);
                if rir.var_map[slot] != UNMAPPED {
                    rir.terms[index].var = rir.var_map[slot];
                    continue;
                }
                if usize::from(*next) < touched.len() {
                    touched[usize::from(*next)] = term.var;
                }
                rir.var_map[slot] = *next;
                let assigned = *next;
                *next += 1;
                assigned
            }
        };
        if u32::from(*next) > u32::from(MAX_VARIABLES) {
            return Err(LowerFailure::budget(
                Budget::Variables,
                u32::from(*next),
                u32::from(MAX_VARIABLES),
                span,
                NONE,
            ));
        }
        if rir.vars.len() == rir.vars.capacity() {
            return Err(LowerFailure::budget(
                Budget::Variables,
                rir.vars.len() as u32 + 1,
                rir.vars.capacity() as u32,
                span,
                NONE,
            ));
        }
        debug_assert_eq!(rir.vars.len() as u32, base + u32::from(assigned));
        rir.vars.push(span);
        rir.terms[index].var = assigned;
        rir.terms[index].kind = TERM_VARIABLE;
    }
    Ok(())
}

/// Range restriction: every head variable, and every variable of a negative or
/// comparison literal, must be bound by a positive body literal — or by an
/// aggregate literal, which binds.
///
/// An aggregate literal binds rather than requires binding, because the backend
/// projects it into a positive atom over the relation it computes at the layer
/// boundary: that relation's columns are the group keys and the result, and
/// joining it supplies values for all of them exactly as any other positive atom
/// does. The result variable in particular has nothing else that could bind it,
/// which is the whole point of writing `s = agg[v: r(t…)]`. The aggregated
/// variable is the aggregate's own binder and never appears in the literal at
/// all, so it is not a variable of the enclosing rule and there is nothing here
/// for it to be checked against.
pub(super) fn range_restrict(rir: &Rir) -> Result<(), LowerFailure> {
    if rir.has_cost_definitions {
        range_restrict_impl::<true>(rir)
    } else {
        range_restrict_impl::<false>(rir)
    }
}

fn range_restrict_impl<const COST: bool>(rir: &Rir) -> Result<(), LowerFailure> {
    for rule in &rir.rules {
        let mut bound = 0u16;
        for literal in rule.first..rule.last {
            let record = rir.literals[literal as usize];
            if record.sign != SIGN_POSITIVE && record.sign != SIGN_AGGREGATE {
                continue;
            }
            bound |= mask_of(rir, literal);
        }
        let head = rir.literals[rule.head as usize];
        let mut defining = 0u16;
        if COST {
            for literal in rule.first..rule.last {
                let record = rir.literals[literal as usize];
                if record.sign != SIGN_COST_DEFINITION {
                    continue;
                }
                let target = rir.terms[record.first as usize];
                if target.kind != TERM_VARIABLE {
                    return Err(LowerFailure::at(
                        ErrorCode::CostExpression,
                        record.start,
                        record.end,
                        NONE,
                    ));
                }
                let bit = 1u16 << target.var;
                if defining != 0 || mask_of(rir, rule.head) & bit == 0 {
                    return Err(LowerFailure::at(
                        ErrorCode::CostExpression,
                        record.start,
                        record.end,
                        NONE,
                    ));
                }
                let addend_first = record.first as usize + 1;
                for (addend_offset, term) in rir.terms
                    [addend_first..record.first as usize + usize::from(record.arity)]
                    .iter()
                    .enumerate()
                {
                    let addend_span = rir.term_spans[addend_first + addend_offset];
                    if term.kind == TERM_VARIABLE && term.var == target.var {
                        return Err(LowerFailure::at(
                            ErrorCode::CostExpression,
                            record.start,
                            record.end,
                            NONE,
                        ));
                    }
                    if term.kind == TERM_VARIABLE {
                        let mut found_site = false;
                        for body_literal in rule.first..rule.last {
                            let body = rir.literals[body_literal as usize];
                            if body.sign != SIGN_POSITIVE {
                                continue;
                            }
                            for column in 0..usize::from(body.arity) {
                                let bound = rir.terms[body.first as usize + column];
                                if bound.kind == TERM_VARIABLE && bound.var == term.var {
                                    found_site = true;
                                    let kind = rir.column_types(body.relation)[column];
                                    if kind != TYPE_INT && kind != TYPE_UNKNOWN {
                                        return Err(LowerFailure::at(
                                            ErrorCode::CostExpression,
                                            addend_span.start,
                                            addend_span.end,
                                            NONE,
                                        ));
                                    }
                                }
                            }
                        }
                        if !found_site {
                            return Err(LowerFailure::at(
                                ErrorCode::CostExpression,
                                addend_span.start,
                                addend_span.end,
                                NONE,
                            ));
                        }
                    }
                }
                defining |= bit;
            }
        }
        let unbound = mask_of(rir, rule.head) & !bound & !defining;
        if unbound != 0 {
            let variable = unbound.trailing_zeros();
            let span = rir.vars[rule.vars as usize + variable as usize];
            return Err(LowerFailure::at(
                ErrorCode::UnboundVariable,
                span.start,
                span.end,
                head.start,
            ));
        }
        for literal in rule.first..rule.last {
            let record = rir.literals[literal as usize];
            if record.sign == SIGN_POSITIVE || record.sign == SIGN_AGGREGATE {
                continue;
            }
            let mut required = mask_of(rir, literal);
            if COST && record.sign == SIGN_COST_DEFINITION {
                required &= !(1u16 << rir.terms[record.first as usize].var);
            }
            let unbound = required & !bound;
            if unbound != 0 {
                let variable = unbound.trailing_zeros();
                let span = rir.vars[rule.vars as usize + variable as usize];
                return Err(LowerFailure::at(
                    ErrorCode::UnboundVariable,
                    span.start,
                    span.end,
                    record.start,
                ));
            }
        }
    }
    Ok(())
}

/// Binding sites: for every rule-local variable, the columns of the positive
/// body literals of its own rule that bind it.
///
/// This is the static half of the per-column domain construction. `Dᵢ`, the set
/// of values argument `i` of a negative literal can take, is a singleton when
/// that argument is a constant and otherwise the union, over these sites, of the
/// values the named column holds in the certified closure of the named relation.
/// The pass records only the provenance, because the values are not known until
/// the backend has closed the preceding layer.
///
/// It runs after range restriction, which has just established that every
/// variable of every negative literal has at least one such site, and before
/// binarization, so a site names a relation the source wrote rather than an
/// auxiliary binarization introduced. The synthetic rules binarization appends
/// share their parent rule's `vars` base, so they read the same sites without
/// the pass running again.
pub(super) fn bind(rir: &mut Rir) -> Result<(), LowerFailure> {
    rir.bindings.clear();
    rir.bind_sites.clear();
    if rir.bindings.capacity() < rir.vars.len() {
        return Err(LowerFailure::budget(
            Budget::Variables,
            rir.vars.len() as u32,
            rir.bindings.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    rir.bindings.resize(rir.vars.len(), VarBinding::default());
    for index in 0..rir.rules.len() {
        let rule = rir.rules[index];
        for variable in 0..u16::from(rule.variables) {
            let first = rir.bind_sites.len() as u32;
            for literal in rule.first..rule.last {
                let record = rir.literals[literal as usize];
                if record.sign != SIGN_POSITIVE || record.relation == NONE {
                    continue;
                }
                for offset in 0..usize::from(record.arity) {
                    let term = rir.terms[record.first as usize + offset];
                    if term.kind != TERM_VARIABLE || term.var != variable {
                        continue;
                    }
                    if rir.bind_sites.len() == rir.bind_sites.capacity() {
                        return Err(LowerFailure::budget(
                            Budget::Terms,
                            rir.bind_sites.len() as u32 + 1,
                            rir.bind_sites.capacity() as u32,
                            Span {
                                start: record.start,
                                end: record.end,
                            },
                            NONE,
                        ));
                    }
                    rir.bind_sites.push(BindSite {
                        relation: record.relation,
                        column: offset as u8,
                        reserved: [0; 3],
                    });
                }
            }
            let slot = rule.vars as usize + usize::from(variable);
            rir.bindings[slot] = VarBinding {
                first,
                last: rir.bind_sites.len() as u32,
            };
        }
    }
    Ok(())
}

fn mask_of(rir: &Rir, literal: u32) -> u16 {
    let record = rir.literals[literal as usize];
    let mut mask = 0u16;
    for offset in 0..usize::from(record.arity) {
        let term = rir.terms[record.first as usize + offset];
        if term.kind == TERM_VARIABLE {
            mask |= 1u16 << term.var;
        }
    }
    mask
}

/// Stratification: Tarjan's strongly connected components over the relation
/// dependency graph, with an explicit frame stack rather than recursion.
///
/// Edges run from a rule's head relation to each relation its body reads, so a
/// component is closed only after everything it depends on, and the emission
/// order is a stratum order. A non-monotone edge — a negative or aggregate
/// literal — inside one component is `REL0502`; in milestone (a) every edge is
/// positive and the result is one stratum per component, but the pass is
/// complete now.
pub(super) fn stratify<const SIGNED: bool>(rir: &mut Rir) -> Result<(), LowerFailure> {
    let count = rir.relations.len();
    rir.edge_offsets.clear();
    rir.edge_offsets.resize(count + 1, 0);
    rir.components.clear();
    rir.components.resize(count, Component::default());
    rir.component_stack.clear();
    rir.frames.clear();
    rir.edges.clear();

    for rule in &rir.rules {
        let head = rir.literals[rule.head as usize].relation;
        for literal in rule.first..rule.last {
            if rir.literals[literal as usize].relation == NONE {
                continue;
            }
            rir.edge_offsets[head as usize + 1] += 1;
        }
    }
    for index in 1..=count {
        rir.edge_offsets[index] += rir.edge_offsets[index - 1];
    }
    let total = rir.edge_offsets[count] as usize;
    if total > rir.edges.capacity() {
        return Err(LowerFailure::budget(
            Budget::Literals,
            total as u32,
            rir.edges.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    rir.edges.resize(
        total,
        Edge {
            target: NONE,
            literal: NONE,
        },
    );
    // `Component::index` doubles as the fill cursor while the adjacency is
    // written; Tarjan overwrites it before reading it.
    for index in 0..count {
        rir.components[index].index = rir.edge_offsets[index];
    }
    for rule in &rir.rules {
        let head = rir.literals[rule.head as usize].relation as usize;
        for literal in rule.first..rule.last {
            let record = rir.literals[literal as usize];
            if record.relation == NONE {
                continue;
            }
            let cursor = rir.components[head].index as usize;
            rir.edges[cursor] = Edge {
                target: record.relation,
                literal,
            };
            rir.components[head].index += 1;
        }
    }
    for index in 0..count {
        rir.components[index] = Component::default();
    }

    let mut counter = 1u32;
    let mut components = 0u32;
    for root in 0..count {
        if rir.components[root].flags & VISITED != 0 {
            continue;
        }
        open(rir, root as u32, &mut counter)?;
        while let Some(frame) = rir.frames.last().copied() {
            let node = frame.start as usize;
            let cursor = frame.end;
            if cursor < rir.edge_offsets[node + 1] {
                let last = rir.frames.len() - 1;
                rir.frames[last].end = cursor + 1;
                let target = rir.edges[cursor as usize].target as usize;
                if rir.components[target].flags & VISITED == 0 {
                    open(rir, target as u32, &mut counter)?;
                } else if rir.components[target].flags & ON_STACK != 0 {
                    let low = rir.components[target].index;
                    if low < rir.components[node].low {
                        rir.components[node].low = low;
                    }
                }
                continue;
            }
            rir.frames.pop();
            if let Some(parent) = rir.frames.last().copied() {
                let low = rir.components[node].low;
                let up = parent.start as usize;
                if low < rir.components[up].low {
                    rir.components[up].low = low;
                }
            }
            if rir.components[node].low == rir.components[node].index {
                loop {
                    let member = rir.component_stack.pop().expect("component member") as usize;
                    rir.components[member].flags &= !ON_STACK;
                    rir.components[member].comp = components;
                    if member == node {
                        break;
                    }
                }
                components += 1;
            }
        }
    }

    // A non-monotone edge inside one component is a cycle through negation or
    // aggregation, except for the one aggregate literal recognized as a
    // recursive weighted min boundary.
    let mut weighted_aggregates: Option<Vec<u32>> = None;
    for relation in 0..count {
        for cursor in rir.edge_offsets[relation]..rir.edge_offsets[relation + 1] {
            let edge = rir.edges[cursor as usize];
            let literal = rir.literals[edge.literal as usize];
            let monotone = literal.sign == SIGN_POSITIVE;
            if !monotone
                && rir.components[relation].comp == rir.components[edge.target as usize].comp
            {
                if !SIGNED && literal.sign == SIGN_AGGREGATE && literal.op == AGG_MIN {
                    if weighted_aggregates.is_none() {
                        let aggregates = super::recognize_pairs(rir)?
                            .into_iter()
                            .map(|pair| pair.aggregate_literal)
                            .collect::<Vec<_>>();
                        if aggregates.is_empty() {
                            return Err(LowerFailure::at(
                                ErrorCode::NotStratifiable,
                                literal.start,
                                literal.end,
                                rir.relations[relation].site,
                            ));
                        }
                        weighted_aggregates = Some(aggregates);
                    }
                    if weighted_aggregates
                        .as_ref()
                        .is_some_and(|aggregates| aggregates.contains(&edge.literal))
                    {
                        continue;
                    }
                }
                return Err(LowerFailure::at(
                    ErrorCode::NotStratifiable,
                    literal.start,
                    literal.end,
                    rir.relations[relation].site,
                ));
            }
        }
    }
    for index in 0..count {
        rir.relations[index].stratum = rir.components[index].comp as u16;
    }
    for index in 0..rir.rules.len() {
        let head = rir.literals[rir.rules[index].head as usize].relation as usize;
        rir.rules[index].stratum = rir.relations[head].stratum;
    }
    rir.strata = components;
    Ok(())
}

fn open(rir: &mut Rir, node: u32, counter: &mut u32) -> Result<(), LowerFailure> {
    let index = *counter;
    *counter += 1;
    let record = &mut rir.components[node as usize];
    record.index = index;
    record.low = index;
    record.flags = VISITED | ON_STACK;
    if rir.component_stack.len() == rir.component_stack.capacity() {
        return Err(LowerFailure::budget(
            Budget::Relations,
            rir.component_stack.len() as u32 + 1,
            rir.component_stack.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    rir.component_stack.push(node);
    if rir.frames.len() == rir.frames.capacity() {
        return Err(LowerFailure::budget(
            Budget::Depth,
            rir.frames.len() as u32 + 1,
            rir.frames.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    rir.frames.push(Span {
        start: node,
        end: rir.edge_offsets[node as usize],
    });
    Ok(())
}

/// The left-deep join order of one rule's body literals.
///
/// The policy is the variable-sharing heuristic the architecture note fixes,
/// with one tiebreak added: the literal sharing the most already-bound
/// variables first, then one whose join with what is already accumulated leaves
/// something the rest of the rule still needs, then the one with fewer
/// variables, then source order. It is one function so that a later cost-based
/// order is a policy swap rather than a rewrite of binarization.
///
/// The middle tiebreak is what keeps a chain from carrying nothing forward. A
/// literal all of whose variables are absent from the head and from every
/// unplaced literal contributes no column to the next link, and a fully ground
/// literal contributes none by construction, so both sort behind a literal that
/// does contribute. `head` is the head literal's variable mask, which is the
/// suffix the last link must still supply.
///
/// A negative literal is ordered exactly like a positive one, and until
/// milestone (b) this function was named `order_positives` because no other
/// kind reached it. The stratified backend projects `not R(t)` into a positive
/// atom over the materialized complement of `R`, so a negative literal is a
/// join over a finite relation and may sit anywhere in the chain; range
/// restriction has already made every one of its variables bound by a positive
/// literal of the unbinarized rule, which is what makes the complement exact.
#[allow(clippy::needless_range_loop)]
fn order_body(rir: &Rir, order: &mut [u32], count: usize, head: u16) {
    // Prefix and suffix unions over the unplaced range, so that "every unplaced
    // literal except this candidate" is two lookups rather than a rescan; the
    // whole function stays quadratic in the body length.
    let mut prefix = [0u16; 65];
    let mut suffix = [0u16; 65];
    let mut bound = 0u16;
    for position in 0..count {
        prefix[position] = 0;
        for candidate in position..count {
            prefix[candidate + 1] = prefix[candidate] | mask_of(rir, order[candidate]);
        }
        suffix[count] = 0;
        for candidate in (position..count).rev() {
            suffix[candidate] = suffix[candidate + 1] | mask_of(rir, order[candidate]);
        }
        let mut best = position;
        let mut best_shared = u32::MAX;
        let mut best_live = false;
        let mut best_width = u32::MAX;
        for candidate in position..count {
            let mask = mask_of(rir, order[candidate]);
            let shared = (mask & bound).count_ones();
            let width = mask.count_ones();
            // What the next link would still carry: the head's variables and
            // those of every unplaced literal other than this candidate.
            let rest = head | prefix[candidate] | suffix[candidate + 1];
            let live = (bound | mask) & rest != 0;
            let better = best_shared == u32::MAX
                || shared > best_shared
                || (shared == best_shared && live && !best_live)
                || (shared == best_shared && live == best_live && width < best_width);
            if better {
                best = candidate;
                best_shared = shared;
                best_live = live;
                best_width = width;
            }
        }
        order.swap(position, best);
        bound |= mask_of(rir, order[position]);
    }
}

/// Body planning: a body longer than the policy keeps becomes a chain through
/// auxiliary relations, each carrying exactly the variables live in the
/// remaining chain, and the chain stops as soon as what is left fits.
///
/// Under [`BodyPolicy::Binarize`] the policy keeps two atoms and this is
/// binarization exactly as milestone (a) shipped it. Under
/// [`BodyPolicy::Nary`] it keeps [`MAX_BODY`], so a body of three or four atoms
/// is left whole for the backend to join and only a longer one is chained —
/// down to four rather than to two, through the same auxiliaries and the same
/// join order.
///
/// A negative literal is chained like a positive one, because the stratified
/// backend projects it into a positive atom over a materialized complement
/// relation of the same arity and the same terms. A comparison or aggregate
/// literal names no relation, so a body that carries one is left alone: the
/// backend rejects it with `REL0504` before anything evaluates it, and fixing a
/// join order across a filter would commit the milestone that adds them to a
/// choice it has not made.
pub(super) fn plan_bodies(rir: &mut Rir, policy: BodyPolicy) -> Result<(), LowerFailure> {
    let keep = policy.keep() as usize;
    let original = rir.rules.len();
    for index in 0..original {
        let rule = rir.rules[index];
        let count = (rule.last - rule.first) as usize;
        if count <= keep {
            continue;
        }
        // A body is chained when every literal is one the backend can project
        // into a positive atom over a finite relation: a positive literal over
        // its own relation, a negative one over the materialized complement, a
        // comparison over the materialized filter relation of the pairs that
        // satisfy it, or an aggregate over the relation computed at the layer
        // boundary. An aggregate literal names the relation it aggregates,
        // which is not the relation the atom reads, so it is chained on the
        // arity of its own head; `mask_of` reads its terms either way.
        let chainable = (rule.first..rule.last).all(|literal| {
            let record = rir.literals[literal as usize];
            match record.sign {
                SIGN_POSITIVE | SIGN_NEGATIVE | SIGN_AGGREGATE => record.relation != NONE,
                SIGN_COMPARISON => true,
                _ => false,
            }
        });
        if !chainable {
            continue;
        }
        chain(rir, index as u32, keep)?;
    }
    // Every rule records its body literals in the order the join runs them.
    for index in 0..rir.rules.len() {
        let rule = rir.rules[index];
        let first = rir.order.len() as u32;
        let count = (rule.last - rule.first) as usize;
        if rir.order.len() + count > rir.order.capacity() {
            return Err(LowerFailure::budget(
                Budget::Literals,
                (rir.order.len() + count) as u32,
                rir.order.capacity() as u32,
                Span::default(),
                NONE,
            ));
        }
        for literal in rule.first..rule.last {
            rir.order.push(literal);
        }
        rir.rules[index].order = first;
    }
    Ok(())
}

const MAX_CHAIN_ORDER: usize = 64;

/// Chains one body down to `keep` atoms. `keep` is at least two, and `count` is
/// greater than it, so at least one auxiliary is built.
fn chain(rir: &mut Rir, index: u32, keep: usize) -> Result<(), LowerFailure> {
    let rule = rir.rules[index as usize];
    let count = (rule.last - rule.first) as usize;
    // The chosen order, in a scratch buffer bounded by the body length.
    let mut order = [0u32; MAX_CHAIN_ORDER];
    if count > order.len() {
        return Err(LowerFailure::budget(
            Budget::BodyAtoms,
            count as u32,
            order.len() as u32,
            Span {
                start: rir.literals[rule.head as usize].start,
                end: rir.literals[rule.head as usize].end,
            },
            NONE,
        ));
    }
    for (slot, literal) in (rule.first..rule.last).enumerate() {
        order[slot] = literal;
    }
    let head_mask = mask_of(rir, rule.head);
    order_body(rir, &mut order[..count], count, head_mask);

    // Suffix masks: the variables still needed from step `i` onward.
    let mut suffix = [0u16; MAX_CHAIN_ORDER + 1];
    suffix[count] = head_mask;
    for position in (0..count).rev() {
        suffix[position] = suffix[position + 1] | mask_of(rir, order[position]);
    }

    let head_span = Span {
        start: rir.literals[rule.head as usize].start,
        end: rir.literals[rule.head as usize].end,
    };
    let stratum = rir.relations[rir.literals[rule.head as usize].relation as usize].stratum;
    let mut accumulator = order[0];
    let mut accumulated = mask_of(rir, accumulator);
    // Auxiliaries are built until the accumulator plus the atoms still unplaced
    // fit the policy's body length. With `keep` two that is `1..count - 1`,
    // which is the shape binarization has always had; with `keep` four a body
    // of five atoms builds one auxiliary and the rule keeps four.
    for position in 1..count + 1 - keep {
        let right = order[position];
        let joined = accumulated | mask_of(rir, right);
        let mut live = joined & suffix[position + 1];
        // An auxiliary that carries nothing would be a nullary relation, which
        // the contract has no carrier for. Keeping one variable of the join
        // instead is exact: the auxiliary is non-empty exactly when its two
        // atoms are jointly satisfiable, the kept column is by construction
        // absent from every later atom and from the head, so the next link
        // joins it as a cross product and the projection drops it, and the
        // derived head tuples are unchanged. It can add intermediate tuples; it
        // cannot change the fixed point.
        //
        // Since `order_body` gained its live tiebreak this is a guarded
        // fallback rather than a path any admitted source takes, and it is worth
        // saying exactly why. Range restriction puts every head variable in some
        // positive body literal, and the head of an admitted rule always has at
        // least one variable — a constant head parameter is rejected when the
        // parameter is bound and an anonymous one is an unbound variable — so at
        // position zero there is always a candidate whose mask meets the head's,
        // whose `live` is therefore true, and which the tiebreak places first.
        // `accumulated` is that mask or a later non-empty `live`, so `joined` is
        // never zero and this branch is never taken. It stays because it is the
        // only thing standing between a future ordering policy, or a fragment
        // that admits a variable-free head, and a nullary auxiliary.
        if live == 0 && joined != 0 {
            live = 1 << joined.trailing_zeros();
        }
        let arity = live.count_ones();
        if arity == 0 {
            // A conjunction of ground atoms is a truth value, and the rule
            // contract carries relations of one to four columns and nothing
            // else. This is the fragment refusing a shape it cannot express,
            // not a budget: the diagnostic names the shape and reports no
            // numbers, because there is no bound to compare against.
            return Err(LowerFailure {
                start: head_span.start,
                end: head_span.end,
                related: NONE,
                found: 0,
                limit: 0,
                code: ErrorCode::OutsideFragment,
                budget: Budget::GroundBody,
            });
        }
        if arity > u32::from(MAX_ARITY) {
            return Err(LowerFailure::budget(
                Budget::Arity,
                arity,
                u32::from(MAX_ARITY),
                head_span,
                NONE,
            ));
        }
        let relation = auxiliary(rir, arity as u8, stratum, head_span)?;
        // head, then the two body literals, contiguously.
        let aux_head = push_literal(rir, relation, live, head_span)?;
        let left_copy = clone_literal(rir, accumulator, head_span)?;
        let right_copy = clone_literal(rir, right, head_span)?;
        debug_assert_eq!(left_copy + 1, right_copy);
        if rir.rules.len() == rir.rules.capacity() {
            return Err(LowerFailure::budget(
                Budget::Rules,
                rir.rules.len() as u32 + 1,
                rir.rules.capacity() as u32,
                head_span,
                NONE,
            ));
        }
        rir.rules.push(Rule {
            head: aux_head,
            first: left_copy,
            last: right_copy + 1,
            origin: rule.origin,
            vars: rule.vars,
            order: 0,
            disjunct: rule.disjunct,
            stratum,
            variables: rule.variables,
            flags: RULE_SYNTHETIC,
            reserved: 0,
        });
        // The accumulator for the next step is the auxiliary just derived.
        accumulator = aux_head;
        accumulated = live;
    }
    // The rule itself keeps the accumulator and the atoms the chain did not
    // place, contiguously and in the chosen order.
    let left_copy = clone_literal(rir, accumulator, head_span)?;
    let mut right_copy = left_copy;
    for &literal in order[..count].iter().skip(count + 1 - keep) {
        right_copy = clone_literal(rir, literal, head_span)?;
    }
    let record = &mut rir.rules[index as usize];
    record.first = left_copy;
    record.last = right_copy + 1;
    record.flags |= RULE_BINARIZED;
    Ok(())
}

/// Declares one auxiliary relation. It has no source spelling; the closing pass
/// gives it a generated backend name.
fn auxiliary(rir: &mut Rir, arity: u8, stratum: u16, span: Span) -> Result<u32, LowerFailure> {
    if rir.relations.len() == rir.relations.capacity() {
        return Err(LowerFailure::budget(
            Budget::Relations,
            rir.relations.len() as u32 + 1,
            rir.relations.capacity() as u32,
            span,
            NONE,
        ));
    }
    if rir.columns.len() + usize::from(arity) > rir.columns.capacity() {
        return Err(LowerFailure::budget(
            Budget::Columns,
            (rir.columns.len() + usize::from(arity)) as u32,
            rir.columns.capacity() as u32,
            span,
            NONE,
        ));
    }
    let columns = rir.columns.len() as u32;
    for _ in 0..arity {
        rir.columns.push(TYPE_UNKNOWN);
    }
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
        flags: RELATION_DERIVED_BY_RULE,
        stratum,
        // Auxiliaries are not entered in the relation index and carry no hash
        // filter: binarization runs after the build pass, which owns every
        // name resolution, so nothing probes the index again. An auxiliary has
        // no name parts and its span is a rule's, not a spelling's, so a probe
        // that did reach it could only have matched by accident.
        filter: 0,
    });
    rir.output.push(Span::default());
    Ok(id)
}

/// Appends one literal over the variables of `mask`, in ascending index order.
fn push_literal(rir: &mut Rir, relation: u32, mask: u16, span: Span) -> Result<u32, LowerFailure> {
    let arity = mask.count_ones() as u8;
    if rir.literals.len() == rir.literals.capacity() {
        return Err(LowerFailure::budget(
            Budget::Literals,
            rir.literals.len() as u32 + 1,
            rir.literals.capacity() as u32,
            span,
            NONE,
        ));
    }
    if rir.terms.len() + usize::from(arity) > rir.terms.capacity() {
        return Err(LowerFailure::budget(
            Budget::Terms,
            (rir.terms.len() + usize::from(arity)) as u32,
            rir.terms.capacity() as u32,
            span,
            NONE,
        ));
    }
    let first = rir.terms.len() as u32;
    for variable in 0..16u16 {
        if mask & (1u16 << variable) == 0 {
            continue;
        }
        rir.terms.push(Term {
            value: 0,
            var: variable,
            kind: TERM_VARIABLE,
            reserved: 0,
        });
        rir.term_spans.push(span);
    }
    let id = rir.literals.len() as u32;
    rir.literals.push(Literal {
        relation,
        first,
        start: span.start,
        end: span.end,
        node: NONE,
        arity,
        sign: SIGN_POSITIVE,
        op: 0,
        flags: 0,
        aggregate_column_or_guard_first: 0,
        guard_last: 0,
    });
    Ok(id)
}

/// Appends a copy of one literal, so that a chain link owns its body range.
fn clone_literal(rir: &mut Rir, literal: u32, span: Span) -> Result<u32, LowerFailure> {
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
        let span = rir.term_spans[index];
        rir.terms.push(term);
        rir.term_spans.push(span);
    }
    let id = rir.literals.len() as u32;
    rir.literals.push(Literal { first, ..record });
    Ok(id)
}

/// Closing the domain: the backend name of every relation, the domain the value
/// dictionary defines, and every budget the core rule contract and its
/// demand-driven evaluator impose, checked with its numbers before anything is
/// built.
pub(super) fn close(rir: &mut Rir, source: &[u8]) -> Result<Lowering, LowerFailure> {
    let value_count = rir.values.len();
    mangle(rir, source)?;

    // Every relation a rule negates: the stratified backend materializes its
    // finite complement, so the relation is marked here once and the bound
    // below is checked with its numbers before anything is built.
    for index in 0..rir.rules.len() {
        let rule = rir.rules[index];
        for literal in rule.first..rule.last {
            let record = rir.literals[literal as usize];
            if record.relation == NONE {
                continue;
            }
            if record.sign == SIGN_NEGATIVE {
                rir.relations[record.relation as usize].flags |= RELATION_NEGATED;
            }
            if record.sign == SIGN_AGGREGATE {
                rir.relations[record.relation as usize].flags |= RELATION_AGGREGATED;
            }
        }
    }

    let relations = rir.relations.len() as u32;
    if relations == 0 {
        // A program with no relation is not something the rule contract
        // represents, and reporting it here keeps the failure a frontend
        // diagnostic with a span instead of an opaque core refusal.
        return Err(LowerFailure::at(ErrorCode::OutsideFragment, 0, 0, NONE));
    }
    if relations > MAX_RELATIONS {
        return Err(LowerFailure::budget(
            Budget::Relations,
            relations,
            MAX_RELATIONS,
            Span::default(),
            NONE,
        ));
    }
    let rules = rir.rules.len() as u32;
    if rules > MAX_RULES {
        return Err(LowerFailure::budget(
            Budget::Rules,
            rules,
            MAX_RULES,
            Span::default(),
            NONE,
        ));
    }
    // A relation that some rule reads as the second atom of a binary body is
    // indexed on its bound columns, whose key space is bounded by its own
    // tuple universe.
    for index in 0..rir.relations.len() {
        let record = rir.relations[index];
        let span = Span {
            start: record.start,
            end: record.end,
        };
        if record.arity == 0 || u32::from(record.arity) > u32::from(MAX_ARITY) {
            return Err(LowerFailure::budget(
                Budget::Arity,
                u32::from(record.arity),
                u32::from(MAX_ARITY),
                span,
                record.site,
            ));
        }
        // A negated relation's complement is the product of its columns'
        // per-use-site domains minus its closure. Milestone (b) checked
        // `domain^arity` here, because every column was the whole dictionary;
        // per-column domains make the product a property of a use site and of
        // closures this pass has not seen, so `MAX_COMPLEMENT` moved to the
        // stratified backend, which checks `∏ᵢ |Dᵢ|` with its numbers before it
        // materializes anything. Checking `domain^arity` here as well would
        // refuse programs the route now runs, which is the whole point of the
        // change.
    }
    // Every valid relation arity admits domain cardinalities through 65,536.
    // Keep the common small-domain close to its single arity-validation pass;
    // only larger dictionaries need the extra widest-relation scan. Compare
    // the full usize count before narrowing it to the core's u32 cardinality.
    if value_count <= 65_536 {
        rir.domain = (value_count as u32).max(1);
    } else {
        let Some(widest_relation) = rir.relations.iter().max_by_key(|record| record.arity) else {
            return Err(LowerFailure::at(ErrorCode::OutsideFragment, 0, 0, NONE));
        };
        let domain_limit = super::max_domain_for_arity(widest_relation.arity);
        if value_count > domain_limit as usize {
            // A count of 2^32 cannot fit LowerFailure::found; saturate its
            // number instead of wrapping. The refusal still names the domain
            // budget, the arity-derived limit and the widest relation.
            return Err(LowerFailure::budget(
                Budget::Domain,
                u32::try_from(value_count).unwrap_or(u32::MAX),
                domain_limit,
                Span {
                    start: widest_relation.start,
                    end: widest_relation.end,
                },
                widest_relation.site,
            ));
        }
        // Passing the comparison above proves this count is representable.
        rir.domain = value_count as u32;
    }
    // Ordering the dictionary is the last thing the close does, after every
    // budget has been met, because only a program that lowers has a backend or a
    // canonical form to read the order; refused programs should not pay for it.
    order_dictionary(rir);
    retain_value_bytes(rir, source)?;

    let mut summary = Lowering {
        relations,
        rules,
        facts: rir.facts.len() as u32,
        values: rir.values.len() as u32,
        strata: rir.strata,
        domain: rir.domain,
        ..Lowering::default()
    };
    for record in &rir.rules {
        summary.literals += record.last - record.first + 1;
        summary.terms += u32::from(rir.literals[record.head as usize].arity);
        for literal in record.first..record.last {
            summary.terms += u32::from(rir.literals[literal as usize].arity);
            match rir.literals[literal as usize].sign {
                SIGN_NEGATIVE => summary.negated += 1,
                SIGN_COMPARISON => summary.comparisons += 1,
                SIGN_AGGREGATE => summary.aggregates += 1,
                _ => {}
            }
        }
        if record.flags & RULE_BINARIZED != 0 {
            summary.binarized += 1;
        }
        if record.disjunct > 0 {
            summary.distributed += 1;
        }
    }
    for record in &rir.relations {
        match record.kind {
            REL_INPUT => summary.inputs += 1,
            REL_DERIVED => summary.derived += 1,
            _ => summary.auxiliaries += 1,
        }
        if record.flags & RELATION_NEGATED != 0 {
            summary.complements += 1;
        }
        if record.flags & RELATION_WITNESS != 0 {
            summary.witnesses += 1;
        }
        if record.flags & RELATION_AGGREGATED != 0 {
            summary.aggregated += 1;
        }
    }
    summary.fingerprint = rir.fingerprint();
    Ok(summary)
}

/// Own the backend-read spellings after the dictionary has its final order.
/// Distinct text/entity values retain disjoint literal-token spans, so their
/// total length fits the admitted source-byte bound. Keep a bounded refusal
/// if a future representation violates that invariant.
fn retain_value_bytes(rir: &mut Rir, source: &[u8]) -> Result<(), LowerFailure> {
    for kind in [VALUE_TEXT, VALUE_ENTITY] {
        let range = rir.type_ranges[usize::from(kind)];
        for value in &rir.values[range.start as usize..range.end as usize] {
            let spelling = &source[value.start as usize..value.end as usize];
            let needed = rir.value_bytes.len().saturating_add(spelling.len());
            if needed > rir.value_bytes.capacity() {
                return Err(LowerFailure::at(
                    ErrorCode::OutsideFragment,
                    value.start,
                    value.end,
                    NONE,
                ));
            }
            rir.value_bytes.extend_from_slice(spelling);
        }
    }
    Ok(())
}

/// Orders the value dictionary by typed-literal kind, so that each kind
/// occupies a contiguous dense id range, and rewrites every constant term and
/// every fact value to the new ids.
///
/// Interning assigns ids in first-occurrence order, which interleaves the kinds.
/// A column whose type is known can then only select its values one at a time.
/// After this pass `Rir::type_range(kind)` is two integers, so a per-column
/// domain over a type is an interval, a typed readout is a range test, and
/// milestone (c)'s aggregates over integers have the integer sub-range without
/// scanning the dictionary.
///
/// It is a counting sort over the four kinds, stable inside a kind so the order
/// within a type is still the order the source interned them: two passes over
/// the dictionary, one over the terms and one over the fact values, all inside
/// reserved capacity.
fn order_dictionary(rir: &mut Rir) {
    rir.type_ranges = [Span::default(); TYPE_KINDS];
    if rir.values.is_empty() {
        return;
    }
    let mut counts = [0u32; TYPE_KINDS];
    for value in &rir.values {
        let kind = usize::from(value.kind).min(TYPE_KINDS - 1);
        counts[kind] += 1;
    }
    // A dictionary of one kind is already ordered: its kind's range is the whole
    // dictionary, every other range is empty, and no id moves. This is the
    // common case — a program that interns only integers, which is every
    // generated cohort but `columns` and `columns3` and most hand-written
    // sources — so it skips the permutation and both remaps after one pass that
    // the counting sort has to make anyway.
    let sole = counts
        .iter()
        .position(|&count| count as usize == rir.values.len());
    if let Some(kind) = sole {
        rir.type_ranges[kind] = Span {
            start: 0,
            end: rir.values.len() as u32,
        };
        return;
    }
    let mut cursors = [0u32; TYPE_KINDS];
    let mut next = 0u32;
    for kind in 0..TYPE_KINDS {
        cursors[kind] = next;
        rir.type_ranges[kind] = Span {
            start: next,
            end: next + counts[kind],
        };
        next += counts[kind];
    }
    rir.value_rank.clear();
    rir.value_rank.resize(rir.values.len(), 0);
    for (old, value) in rir.values.iter().enumerate() {
        let kind = usize::from(value.kind).min(TYPE_KINDS - 1);
        rir.value_rank[old] = cursors[kind];
        cursors[kind] += 1;
    }
    rir.value_order.clear();
    rir.value_order.resize(rir.values.len(), rir.values[0]);
    for (old, value) in rir.values.iter().enumerate() {
        let new = rir.value_rank[old];
        rir.value_order[new as usize] = Value { id: new, ..*value };
    }
    std::mem::swap(&mut rir.values, &mut rir.value_order);
    for term in rir.terms.iter_mut() {
        if term.kind == TERM_CONSTANT {
            term.value = rir.value_rank[term.value as usize];
        }
    }
    for value in rir.fact_values.iter_mut() {
        *value = rir.value_rank[*value as usize];
    }
}

/// Gives every relation an ASCII identifier the core rule contract admits.
///
/// The candidate is the flattened source spelling with every byte outside
/// `[A-Za-z0-9_]` dropped and the name parts joined by `_`; a candidate that is
/// empty or does not start with a letter gains an `r` prefix, an auxiliary is
/// named for its relation id, and a candidate that collides with an earlier
/// relation's name gains its own id as a suffix. The rule is a function of the
/// relation order alone, so the mangled names are as deterministic as the IR.
/// FNV-1a over a mangled name, which lives in the IR's own byte pool rather
/// than in the source.
#[inline]
fn hash_mangled(mangled: &[u8], span: Span) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    let mut i = span.start as usize;
    while i < span.end as usize {
        h = (h ^ u32::from(mangled[i])).wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

/// Exact equality of two mangled names, written as an explicit byte loop rather
/// than a slice comparison so runtime-length calls do not emit out-of-line `bcmp`.
#[inline]
fn same_mangled(mangled: &[u8], a: Span, b: Span) -> bool {
    if a.end - a.start != b.end - b.start {
        return false;
    }
    let mut i = 0;
    while a.start + i < a.end {
        if mangled[(a.start + i) as usize] != mangled[(b.start + i) as usize] {
            return false;
        }
        i += 1;
    }
    true
}

fn mangle(rir: &mut Rir, source: &[u8]) -> Result<(), LowerFailure> {
    rir.mangled.clear();
    // The name index is written rather than pushed, and only this pass writes
    // it, so it is sized inside its reserved capacity here and cleared in place
    // afterwards. A lowering that fails before the close never pays for it.
    let slots = super::index_slots(rir.limits.relations);
    super::clear_index(&mut rir.mangled_index, slots);
    for index in 0..rir.relations.len() {
        let record = rir.relations[index];
        let first = rir.mangled.len();
        if record.parts == 0 {
            // A relation with no source spelling: either a binarization
            // auxiliary or a `forall` witness. The two prefixes keep the
            // certificate's relation names legible about which pass built them.
            if record.flags & RELATION_WITNESS != 0 {
                push_bytes(rir, b"fa_")?;
            } else {
                push_bytes(rir, b"aux_")?;
            }
            push_decimal(rir, index as u32)?;
        } else {
            // The prefix is decided before any byte is written, so the name
            // pool is only ever appended to.
            if !first_kept(rir, source, record).is_some_and(|b| b.is_ascii_alphabetic()) {
                push_bytes(rir, b"r")?;
            }
            for part in 0..usize::from(record.parts) {
                let span = rir.names[record.name as usize + part];
                if part > 0 {
                    push_bytes(rir, b"_")?;
                }
                for index in 0..(span.end - span.start) as usize {
                    let byte = source[span.start as usize + index];
                    if byte.is_ascii_alphanumeric() || byte == b'_' {
                        push_bytes(rir, &[byte])?;
                    }
                }
            }
        }
        let mut last = rir.mangled.len();
        if last - first > MAX_NAME - 8 {
            rir.mangled.truncate(first + MAX_NAME - 8);
            last = rir.mangled.len();
        }
        // Collision with an earlier relation's name is broken by the id, which
        // is unique by construction. One probe of the name index answers it;
        // a miss stops on the slot this name will take.
        let base_last = last;
        let mut suffix = index as u32;
        let mask = rir.mangled_index.len() - 1;
        let mut slot;
        loop {
            let span = Span {
                start: first as u32,
                end: last as u32,
            };
            let hash = hash_mangled(&rir.mangled, span);
            slot = hash as usize & mask;
            let mut collides = false;
            while rir.mangled_index[slot] != 0 {
                let earlier = (rir.mangled_index[slot] - 1) as usize;
                if same_mangled(&rir.mangled, rir.output[earlier], span) {
                    collides = true;
                    break;
                }
                slot = (slot + 1) & mask;
            }
            if !collides {
                break;
            }
            rir.mangled.truncate(base_last);
            push_bytes(rir, b"_")?;
            push_decimal(rir, suffix)?;
            last = rir.mangled.len();
            suffix = suffix.wrapping_add(1);
        }
        if last - first > MAX_NAME {
            return Err(LowerFailure::budget(
                Budget::Parts,
                (last - first) as u32,
                MAX_NAME as u32,
                Span {
                    start: record.start,
                    end: record.end,
                },
                record.site,
            ));
        }
        rir.output[index] = Span {
            start: first as u32,
            end: last as u32,
        };
        // Entered only once the name is final and `output` names it, so every
        // probe above reads a span that is written.
        rir.mangled_index[slot] = index as u32 + 1;
    }
    Ok(())
}

/// The first byte a relation's mangled name would keep, before any prefix.
fn first_kept(rir: &Rir, source: &[u8], record: Relation) -> Option<u8> {
    for part in 0..usize::from(record.parts) {
        let span = rir.names[record.name as usize + part];
        for &byte in &source[span.start as usize..span.end as usize] {
            if byte.is_ascii_alphanumeric() || byte == b'_' {
                return Some(byte);
            }
        }
    }
    None
}

fn push_bytes(rir: &mut Rir, bytes: &[u8]) -> Result<(), LowerFailure> {
    if rir.mangled.len() + bytes.len() > rir.mangled.capacity() {
        return Err(LowerFailure::budget(
            Budget::Parts,
            (rir.mangled.len() + bytes.len()) as u32,
            rir.mangled.capacity() as u32,
            Span::default(),
            NONE,
        ));
    }
    for &byte in bytes {
        rir.mangled.push(byte);
    }
    Ok(())
}

fn push_decimal(rir: &mut Rir, mut value: u32) -> Result<(), LowerFailure> {
    let mut digits = [0u8; 10];
    let mut length = 0;
    loop {
        digits[length] = b'0' + (value % 10) as u8;
        value /= 10;
        length += 1;
        if value == 0 {
            break;
        }
    }
    while length > 0 {
        length -= 1;
        push_bytes(rir, &[digits[length]])?;
    }
    Ok(())
}
