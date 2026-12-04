//! Pure recognition of recursive weighted-min rule shape within the frontend.
//!
//! This module deliberately has no dependency on the private weighted adapter,
//! so the standalone native/WASM frontend probe exercises the same boundary.

use super::{
    ErrorCode, Literal, LowerFailure, Rir, Span, Term, AGG_MIN, NONE, REL_INPUT, SIGN_AGGREGATE,
    SIGN_COMPARISON, SIGN_COST_DEFINITION, SIGN_NEGATIVE, SIGN_POSITIVE, TERM_CONSTANT,
    TERM_VARIABLE, TYPE_INT,
};

/// The candidate/min boundary to fuse in the weighted route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeightedPair {
    /// The min relation whose final column receives the cost.
    pub min_relation: u32,
    /// The virtual candidate relation whose final column is its cost.
    pub candidate_relation: u32,
    /// The unique source rule defining the min relation.
    pub min_rule: u32,
    /// The exact aggregate literal whose cyclic edge is admitted as monotone.
    pub aggregate_literal: u32,
    /// Every source rule defining the candidate relation, in RIR order.
    pub candidate_rules: Vec<u32>,
    /// Source span of the min aggregate expression.
    pub min_span: Span,
    /// Source span of the candidate relation declaration.
    pub candidate_span: Span,
}

/// Recognize one recursive min-plus candidate pair.
///
/// `Ok(None)` leaves ordinary nonrecursive aggregates on the Boolean route.
/// A recursive pair with a shape this route cannot preserve is a `REL0507`
/// refusal, never a partial recognition.
pub fn recognize(rir: &Rir) -> Result<Option<WeightedPair>, LowerFailure> {
    let mut pairs = recognize_pairs(rir)?;
    if pairs.len() > 1 {
        return Err(refuse(rir.literals()[pairs[1].aggregate_literal as usize]));
    }
    Ok(pairs.pop())
}

/// Recognize the supported recursive min pairs, including the bounded
/// two-pair shape used by the weighted bridge. Returned pairs are ordered
/// upstream first in dependency order. More than two recursive pairs,
/// overlapping pairs, or a cyclic
/// dependency between pairs is refused.
pub fn recognize_pairs(rir: &Rir) -> Result<Vec<WeightedPair>, LowerFailure> {
    let mut found: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (rule_id, rule) in rir.rules().iter().enumerate() {
        let min_head = rir.literals()[rule.head as usize].relation;
        let mut recursive_aggregate = None;
        for literal_id in rule.first..rule.last {
            let literal = rir.literals()[literal_id as usize];
            if literal.sign == SIGN_AGGREGATE && literal.op == AGG_MIN {
                if literal.relation == min_head {
                    return Err(refuse(literal));
                }
                let candidate_rules = rules_for_head(rir, literal.relation);
                let recursive = candidate_rules.iter().any(|&candidate_rule| {
                    let candidate = rir.rules()[candidate_rule as usize];
                    (candidate.first..candidate.last).any(|body_id| {
                        let body = rir.literals()[body_id as usize];
                        body.sign == SIGN_POSITIVE && body.relation == min_head
                    })
                });
                if recursive
                    && recursive_aggregate
                        .replace((literal_id, literal.relation))
                        .is_some()
                {
                    return Err(refuse(literal));
                }
            }
        }
        let Some((aggregate_id, candidate_relation)) = recursive_aggregate else {
            continue;
        };
        if found.len() == 2 {
            return Err(refuse(rir.literals()[aggregate_id as usize]));
        }
        found.push((rule_id as u32, min_head, aggregate_id, candidate_relation));
    }

    let mut pairs = Vec::with_capacity(found.len());
    for (min_rule, min_relation, aggregate_id, candidate_relation) in found {
        let aggregate = rir.literals()[aggregate_id as usize];
        if candidate_relation == min_relation {
            return Err(refuse(aggregate));
        }
        let candidate_rules = rules_for_head(rir, candidate_relation);
        if candidate_rules.is_empty() {
            return Err(refuse(aggregate));
        }

        // The min relation has one definition, consisting only of the recognized
        // aggregate. Additional definitions would change its Boolean semantics.
        let mut min_definitions = 0usize;
        for (rule_id, rule) in rir.rules().iter().enumerate() {
            if rir.literals()[rule.head as usize].relation == min_relation {
                min_definitions += 1;
                if rule_id != min_rule as usize || rule.last - rule.first != 1 {
                    return Err(refuse(rir.literals()[rule.head as usize]));
                }
            }
        }
        if min_definitions != 1 {
            return Err(refuse(aggregate));
        }

        let candidate_arity = usize::from(rir.relations()[candidate_relation as usize].arity);
        let min_head = rir.literals()[rir.rules()[min_rule as usize].head as usize];
        if candidate_arity == 0
            || aggregate.aggregate_column_or_guard_first as usize != candidate_arity - 1
            || usize::from(aggregate.arity) != candidate_arity
            || usize::from(min_head.arity) != candidate_arity
        {
            return Err(refuse(aggregate));
        }
        let aggregate_terms = rir.literal_terms(aggregate_id);
        let head_terms = rir.literal_terms(rir.rules()[min_rule as usize].head);
        for column in 0..candidate_arity {
            if !same_term(aggregate_terms[column], head_terms[column]) {
                return Err(refuse(aggregate));
            }
        }

        // Candidate is virtual in this route: its only source-level literal use is
        // the min aggregate that consumes it.
        for (rule_id, rule) in rir.rules().iter().enumerate() {
            for literal_id in rule.first..rule.last {
                let literal = rir.literals()[literal_id as usize];
                if literal.relation == candidate_relation
                    && !(rule_id == min_rule as usize && literal_id == aggregate_id)
                {
                    return Err(refuse(literal));
                }
            }
        }

        for &candidate_rule_id in &candidate_rules {
            validate_candidate_rule(rir, candidate_rule_id, candidate_relation, min_relation)?;
        }

        let candidate = rir.relations()[candidate_relation as usize];
        pairs.push(WeightedPair {
            min_relation,
            candidate_relation,
            min_rule,
            aggregate_literal: aggregate_id,
            candidate_rules,
            min_span: Span {
                start: aggregate.start,
                end: aggregate.end,
            },
            candidate_span: Span {
                start: candidate.start,
                end: candidate.end,
            },
        });
    }

    if pairs.len() == 2 {
        let [a, b] = pairs.as_slice() else {
            unreachable!()
        };
        if a.min_relation == b.min_relation
            || a.min_relation == b.candidate_relation
            || a.candidate_relation == b.min_relation
            || a.candidate_relation == b.candidate_relation
        {
            return Err(refuse(rir.literals()[b.aggregate_literal as usize]));
        }
        let reads = |pair: &WeightedPair, relation: u32| {
            pair.candidate_rules.iter().any(|&rule_id| {
                let rule = rir.rules()[rule_id as usize];
                (rule.first..rule.last).any(|literal_id| {
                    let literal = rir.literals()[literal_id as usize];
                    literal.sign == SIGN_POSITIVE && literal.relation == relation
                })
            })
        };
        let a_reads_b = reads(a, b.min_relation);
        let b_reads_a = reads(b, a.min_relation);
        // Exactly one direction is admitted, and its candidate must name the
        // upstream min directly. Reject aliases through derived Boolean rules
        // as well as a transitive path back to the downstream min.
        if a_reads_b == b_reads_a {
            return Err(refuse(rir.literals()[b.aggregate_literal as usize]));
        }
        let (upstream, downstream) = if a_reads_b { (b, a) } else { (a, b) };
        if has_indirect_read(rir, downstream, upstream.min_relation)
            || has_any_read_path(rir, upstream, downstream.min_relation)
        {
            return Err(refuse(
                rir.literals()[downstream.aggregate_literal as usize],
            ));
        }
        if a_reads_b {
            pairs.swap(0, 1);
        }
    }
    Ok(pairs)
}

fn has_indirect_read(rir: &Rir, pair: &WeightedPair, target: u32) -> bool {
    pair.candidate_rules.iter().any(|&rule_id| {
        let rule = rir.rules()[rule_id as usize];
        (rule.first..rule.last).any(|literal_id| {
            let literal = rir.literals()[literal_id as usize];
            literal.relation != NONE
                && literal.relation != target
                && literal.relation != pair.min_relation
                && has_relation_path(rir, literal.relation, target)
        })
    })
}

fn has_any_read_path(rir: &Rir, pair: &WeightedPair, target: u32) -> bool {
    pair.candidate_rules.iter().any(|&rule_id| {
        let rule = rir.rules()[rule_id as usize];
        (rule.first..rule.last).any(|literal_id| {
            let literal = rir.literals()[literal_id as usize];
            literal.relation != NONE
                && literal.relation != pair.min_relation
                && has_relation_path(rir, literal.relation, target)
        })
    })
}

fn has_relation_path(rir: &Rir, start: u32, target: u32) -> bool {
    let mut seen = vec![false; rir.relations().len()];
    let mut pending = vec![start];
    while let Some(relation) = pending.pop() {
        if relation == target {
            return true;
        }
        let slot = relation as usize;
        if seen[slot] {
            continue;
        }
        seen[slot] = true;
        for rule in rir.rules() {
            if rir.literals()[rule.head as usize].relation != relation {
                continue;
            }
            for literal_id in rule.first..rule.last {
                let literal = rir.literals()[literal_id as usize];
                if literal.relation != NONE {
                    pending.push(literal.relation);
                }
            }
        }
    }
    false
}

fn rules_for_head(rir: &Rir, relation: u32) -> Vec<u32> {
    rir.rules()
        .iter()
        .enumerate()
        .filter_map(|(index, rule)| {
            (rir.literals()[rule.head as usize].relation == relation).then_some(index as u32)
        })
        .collect()
}

fn validate_candidate_rule(
    rir: &Rir,
    rule_id: u32,
    candidate_relation: u32,
    min_relation: u32,
) -> Result<(), LowerFailure> {
    let rule = rir.rules()[rule_id as usize];
    let head_id = rule.head;
    let head = rir.literals()[head_id as usize];
    let head_terms = rir.literal_terms(head_id);
    if head.relation != candidate_relation || head_terms.is_empty() {
        return Err(refuse(head));
    }
    let cost = head_terms[head_terms.len() - 1];
    if cost.kind != TERM_VARIABLE || cost.var >= 16 {
        return Err(refuse(head));
    }
    if head_terms[..head_terms.len() - 1]
        .iter()
        .any(|term| term.kind == TERM_VARIABLE && term.var == cost.var)
    {
        return Err(refuse(head));
    }

    let mut cost_definitions = 0u32;
    let mut direct_fields = 0u32;
    let mut dynamic_variables = 1u16 << cost.var;
    let mut min_cost_variables = 0u16;
    for literal_id in rule.first..rule.last {
        let literal = rir.literals()[literal_id as usize];
        if literal.sign == SIGN_COST_DEFINITION {
            cost_definitions += 1;
            let terms = rir.literal_terms(literal_id);
            if terms.is_empty() || terms[0].kind != TERM_VARIABLE || terms[0].var != cost.var {
                return Err(refuse(literal));
            }
            for term in &terms[1..] {
                if term.kind == TERM_VARIABLE {
                    if term.var >= 16 {
                        return Err(refuse(literal));
                    }
                    dynamic_variables |= 1u16 << term.var;
                }
            }
        } else if literal.sign == SIGN_POSITIVE {
            let terms = rir.literal_terms(literal_id);
            if literal.relation == min_relation {
                if let Some(last) = terms.last() {
                    if last.kind == TERM_VARIABLE {
                        if last.var >= 16 {
                            return Err(refuse(literal));
                        }
                        dynamic_variables |= 1u16 << last.var;
                        min_cost_variables |= 1u16 << last.var;
                    }
                }
            }
            for (column, term) in terms.iter().enumerate() {
                if term.kind == TERM_VARIABLE && term.var == cost.var {
                    let relation = rir.relations()[literal.relation as usize];
                    let kind = rir.column_types(literal.relation)[column];
                    if relation.kind != REL_INPUT || kind != TYPE_INT {
                        return Err(refuse(literal));
                    }
                    direct_fields += 1;
                }
            }
        }
    }
    if !((cost_definitions == 1 && direct_fields == 0)
        || (cost_definitions == 0 && direct_fields == 1))
    {
        return Err(refuse(head));
    }

    // Comparisons, negation, and aggregates may filter static inputs, but may
    // not inspect a cost that can change as the min relation relaxes; nor may
    // another positive relation filter on a recursive min relation's cost column.
    for literal_id in rule.first..rule.last {
        let literal = rir.literals()[literal_id as usize];
        if literal.sign == SIGN_COMPARISON
            || literal.sign == SIGN_NEGATIVE
            || literal.sign == SIGN_AGGREGATE
        {
            for term in rir.literal_terms(literal_id) {
                if term.kind == TERM_VARIABLE
                    && (term.var >= 16 || dynamic_variables & (1u16 << term.var) != 0)
                {
                    return Err(refuse(literal));
                }
            }
        } else if literal.sign == SIGN_POSITIVE && literal.relation != min_relation {
            for term in rir.literal_terms(literal_id) {
                if term.kind == TERM_VARIABLE
                    && term.var < 16
                    && min_cost_variables & (1u16 << term.var) != 0
                {
                    return Err(refuse(literal));
                }
            }
        }
    }
    Ok(())
}

fn same_term(left: Term, right: Term) -> bool {
    left.kind == right.kind
        && match left.kind {
            TERM_CONSTANT => left.value == right.value,
            TERM_VARIABLE => left.var == right.var,
            _ => false,
        }
}

/// Create a `REL0507` refusal at the source range of an unsupported cost literal.
pub fn refuse(literal: Literal) -> LowerFailure {
    LowerFailure::at(
        ErrorCode::CostExpression,
        literal.start,
        literal.end,
        u32::MAX,
    )
}

/// Create a `REL0507` refusal at a projected cost-expression source range.
pub fn refuse_span(span: Span) -> LowerFailure {
    LowerFailure::at(ErrorCode::CostExpression, span.start, span.end, u32::MAX)
}
