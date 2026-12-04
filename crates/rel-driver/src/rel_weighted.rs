//! Read-only recognition of the Rel candidate/min pair used by weighted
//! lowering. This pass runs on normalized RIR before ordinary stratification;
//! it does not mutate the Boolean representation.

use ergodis_contract::datalog::{self, Slot};
use ergodis_contract::weighted::{
    self, Addend, AdmittedWeighted, PreparedWeightedAtom, PreparedWeightedFacts,
    PreparedWeightedRule, PreparedWeightedSource, RelationKind, TypedValue, WeightedRelation,
};

pub use ergodis_rel_frontend::lower::{recognize, WeightedPair};
use ergodis_rel_frontend::lower::{
    refuse, refuse_span, Literal, Rir, Term, MAX_ARITY, SIGN_COST_DEFINITION, SIGN_POSITIVE,
    TERM_CONSTANT, TERM_VARIABLE, TYPE_INT, VALUE_INT,
};
use ergodis_rel_frontend::{ErrorCode, LowerFailure};

const MAX_WEIGHTED_VARIABLES: usize = 8;
/// Resource bound for the typed-value table in the weighted projection. This
/// is independent of Datalog's `u32` domain-field and packed-key ceilings.
const MAX_WEIGHTED_DOMAIN: u32 = 65_536;

/// The admitted weighted contract plus the source relation behind each
/// contract relation. Index zero is the min head; the virtual candidate is
/// intentionally omitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeightedProjection {
    pub source: AdmittedWeighted,
    pub rir_relations: Vec<u32>,
    pub pair: WeightedPair,
}

#[derive(Clone, Copy)]
struct AtomShape {
    relation: u32,
    first: u32,
    last: u32,
}

struct RuleShape {
    head: u32,
    body_first: u32,
    body_last: u32,
    variables: u8,
    addends_first: u32,
    addends_last: u32,
}

/// Project one recognized Rel candidate/min pair into the weighted prepared
/// contract. Derived structural predecessors are evaluated cold without
/// certificates; use [`project_checked`] when source-bound checking is wanted.
pub fn project(rir: &Rir, source_text: &[u8]) -> Result<WeightedProjection, LowerFailure> {
    project_inner(
        rir,
        source_text,
        recognize(rir)?
            .ok_or_else(|| LowerFailure::at(ErrorCode::CostExpression, 0, 0, u32::MAX))?,
        false,
        false,
        None,
    )
}

/// Project a caller-selected pair without requiring singleton pair recognition.
/// The pair must still be one of the exact shapes recognized in this RIR.
pub fn project_pair(
    rir: &Rir,
    source_text: &[u8],
    pair: &WeightedPair,
) -> Result<WeightedProjection, LowerFailure> {
    project_inner(
        rir,
        source_text,
        checked_pair(rir, pair)?,
        false,
        false,
        None,
    )
}

/// Project a caller-selected pair for a pipeline that will seed its min result
/// before evaluating downstream Boolean consumers.
pub fn project_pair_for_pipeline(
    rir: &Rir,
    source_text: &[u8],
    pair: &WeightedPair,
) -> Result<WeightedProjection, LowerFailure> {
    project_inner(
        rir,
        source_text,
        checked_pair(rir, pair)?,
        false,
        true,
        None,
    )
}

/// Checked caller-selected pipeline projection.
pub fn project_pair_checked_for_pipeline(
    rir: &Rir,
    source_text: &[u8],
    pair: &WeightedPair,
) -> Result<WeightedProjection, LowerFailure> {
    project_inner(rir, source_text, checked_pair(rir, pair)?, true, true, None)
}

/// Project stage B with stage A's minimum frozen as a structural input.
/// Its appended cost IDs follow the same first-seen interning order as seeded
/// Boolean evaluation.
pub fn project_second_stage(
    rir: &Rir,
    source_text: &[u8],
    pair: &WeightedPair,
    prior_min_relation: u32,
    prior_result: &ergodis_contract::weighted::WeightedResult,
) -> Result<WeightedProjection, LowerFailure> {
    project_second_stage_inner(
        rir,
        source_text,
        pair,
        prior_min_relation,
        prior_result,
        false,
    )
}

/// Checked stage-B projection, including replay verification of the seeded
/// Boolean predecessor closure.
pub fn project_second_stage_checked(
    rir: &Rir,
    source_text: &[u8],
    pair: &WeightedPair,
    prior_min_relation: u32,
    prior_result: &ergodis_contract::weighted::WeightedResult,
) -> Result<WeightedProjection, LowerFailure> {
    project_second_stage_inner(
        rir,
        source_text,
        pair,
        prior_min_relation,
        prior_result,
        true,
    )
}

fn project_second_stage_inner(
    rir: &Rir,
    source_text: &[u8],
    pair: &WeightedPair,
    prior_min_relation: u32,
    prior_result: &ergodis_contract::weighted::WeightedResult,
    checked: bool,
) -> Result<WeightedProjection, LowerFailure> {
    let pair = checked_pair(rir, pair)?;
    let prior_pair = ergodis_rel_frontend::lower::recognize_pairs(rir)?;
    let Some(prior) = prior_pair
        .iter()
        .find(|candidate| candidate.min_relation == prior_min_relation)
    else {
        return Err(refuse_span(pair.min_span));
    };
    if prior.candidate_relation == pair.candidate_relation
        || prior.min_relation == pair.min_relation
        || prior.candidate_relation == pair.min_relation
        || prior.min_relation == pair.candidate_relation
        || !pair_depends_on(rir, &pair, prior.min_relation)
        || pair_depends_on(rir, prior, pair.min_relation)
    {
        return Err(refuse_span(pair.min_span));
    }

    let upstream = project_inner(rir, source_text, prior.clone(), false, true, None)?;
    ergodis_contract::weighted::encode_weighted_result_for_source(prior_result, &upstream.source)
        .map_err(|_| refuse_span(pair.min_span))?;
    project_inner(
        rir,
        source_text,
        pair,
        checked,
        true,
        Some((prior, prior_result)),
    )
}

/// Project the weighted pair for a caller that will execute Boolean rules
/// downstream after seeding the min relation with the weighted result.
pub(crate) fn project_for_pipeline(
    rir: &Rir,
    source_text: &[u8],
) -> Result<WeightedProjection, LowerFailure> {
    project_inner(
        rir,
        source_text,
        recognize(rir)?
            .ok_or_else(|| LowerFailure::at(ErrorCode::CostExpression, 0, 0, u32::MAX))?,
        false,
        true,
        None,
    )
}

/// Pipeline projection with independent checking of Boolean predecessors.
pub(crate) fn project_checked_for_pipeline(
    rir: &Rir,
    source_text: &[u8],
) -> Result<WeightedProjection, LowerFailure> {
    project_inner(
        rir,
        source_text,
        recognize(rir)?
            .ok_or_else(|| LowerFailure::at(ErrorCode::CostExpression, 0, 0, u32::MAX))?,
        true,
        true,
        None,
    )
}

/// Clone the RIR used by the Boolean stage after weighted evaluation. The
/// caller seeds the min relation separately; candidate and min definitions
/// and facts are omitted while all other relation IDs and dictionary entries
/// remain available unchanged.
pub(crate) fn filtered_downstream_rir(rir: &Rir, pair: &WeightedPair) -> Rir {
    let keep_rules = rir
        .rules()
        .iter()
        .map(|rule| {
            let head = rir.literals()[rule.head as usize];
            head.relation != pair.candidate_relation && head.relation != pair.min_relation
        })
        .collect::<Vec<_>>();
    let keep_facts = rir
        .facts()
        .iter()
        .map(|fact| fact.relation != pair.candidate_relation && fact.relation != pair.min_relation)
        .collect::<Vec<_>>();
    rir.clone_filtered(&keep_rules, &keep_facts)
}

/// Project and independently check Boolean predecessor closures. Source replay
/// uses this cold path before binding a claim to prepared weighted bytes.
pub(crate) fn project_checked(
    rir: &Rir,
    source_text: &[u8],
) -> Result<WeightedProjection, LowerFailure> {
    project_inner(
        rir,
        source_text,
        recognize(rir)?
            .ok_or_else(|| LowerFailure::at(ErrorCode::CostExpression, 0, 0, u32::MAX))?,
        true,
        false,
        None,
    )
}

fn project_inner(
    rir: &Rir,
    source_text: &[u8],
    pair: WeightedPair,
    check_predecessors: bool,
    allow_downstream: bool,
    prior: Option<(&WeightedPair, &ergodis_contract::weighted::WeightedResult)>,
) -> Result<WeightedProjection, LowerFailure> {
    let min = rir.relations()[pair.min_relation as usize];
    let candidate = rir.relations()[pair.candidate_relation as usize];
    let arity = usize::from(min.arity);
    if arity < 2 || usize::from(candidate.arity) != arity {
        return Err(refuse_span(pair.min_span));
    }
    if rir
        .facts()
        .iter()
        .any(|fact| fact.relation == pair.min_relation)
    {
        return Err(refuse_span(pair.min_span));
    }

    // Collect the frozen positive input relations used by candidate rules.
    let mut structural_used = vec![false; rir.relations().len()];
    for &rule_id in &pair.candidate_rules {
        let rule = rir.rules()[rule_id as usize];
        for literal_id in rule.first..rule.last {
            let literal = rir.literals()[literal_id as usize];
            if literal.sign == SIGN_COST_DEFINITION {
                continue;
            }
            if literal.sign != SIGN_POSITIVE {
                return Err(refuse(literal));
            }
            if literal.relation == pair.min_relation {
                continue;
            }
            structural_used[literal.relation as usize] = true;
        }
    }
    let frozen_closure = predecessor_closure(
        rir,
        &pair,
        &structural_used,
        source_text,
        check_predecessors,
        allow_downstream,
        prior,
    )?;
    let mut rir_relations = Vec::with_capacity(1 + structural_used.iter().filter(|&&x| x).count());
    rir_relations.push(pair.min_relation);
    for (relation, &used) in structural_used.iter().enumerate() {
        if used {
            rir_relations.push(relation as u32);
        }
    }
    let mut relation_map = vec![u32::MAX; rir.relations().len()];
    for (weighted_relation, &rir_relation) in rir_relations.iter().enumerate() {
        relation_map[rir_relation as usize] = weighted_relation as u32;
    }

    let mut relation_names = Vec::with_capacity(rir_relations.len());
    let mut relation_shapes = Vec::with_capacity(rir_relations.len());
    for (index, &rir_relation) in rir_relations.iter().enumerate() {
        let record = rir.relations()[rir_relation as usize];
        let name = std::str::from_utf8(rir.name(rir_relation))
            .map_err(|_| refuse_span(pair.min_span))?
            .to_owned();
        relation_names.push(name);
        relation_shapes.push((
            (if index == 0 {
                arity - 1
            } else {
                usize::from(record.arity)
            }) as u8,
            if index == 0 {
                RelationKind::Weighted
            } else {
                RelationKind::Structural
            },
            index != 0,
        ));
    }
    if relation_shapes
        .iter()
        .any(|shape| usize::from(shape.0) > usize::from(MAX_ARITY))
    {
        return Err(refuse_span(pair.min_span));
    }
    let relations: Vec<_> = relation_shapes
        .iter()
        .enumerate()
        .map(|(index, &(key_arity, kind, input))| WeightedRelation {
            name: relation_names[index].as_str(),
            key_arity,
            kind,
            input,
        })
        .collect();

    let mut value_table = Vec::with_capacity(rir.domain() as usize);
    for value in rir.values() {
        value_table.push(if value.kind == VALUE_INT {
            TypedValue::Integer(value.int)
        } else {
            TypedValue::Other
        });
    }
    while value_table.len() < rir.domain() as usize {
        value_table.push(TypedValue::Other);
    }
    if value_table.len() != rir.domain() as usize {
        return Err(refuse_span(pair.min_span));
    }
    if let Some((_, result)) = prior {
        let mut additions = Vec::new();
        for &cost in &result.costs {
            let integer = i64::from(cost);
            if !value_table.contains(&TypedValue::Integer(integer)) && !additions.contains(&integer)
            {
                additions.push(integer);
            }
        }
        let new_domain = (value_table.len() as u64)
            .checked_add(additions.len() as u64)
            .filter(|&domain| domain <= u64::from(MAX_WEIGHTED_DOMAIN))
            .ok_or_else(|| refuse_span(pair.min_span))?;
        for integer in additions {
            value_table.push(TypedValue::Integer(integer));
        }
        debug_assert_eq!(value_table.len() as u64, new_domain);
    }

    let mut tuple_storage = vec![Vec::<u32>::new(); rir_relations.len()];
    let mut cost_storage = vec![None::<Vec<u32>>; rir_relations.len()];
    cost_storage[0] = Some(Vec::new());
    let key_arity = arity - 1;
    for fact in rir.facts() {
        if fact.relation == pair.min_relation {
            return Err(LowerFailure::at(
                ErrorCode::CostExpression,
                fact.start,
                fact.start.saturating_add(1),
                u32::MAX,
            ));
        }
        if fact.relation == pair.candidate_relation {
            let row = &rir.fact_values()[fact.first as usize..fact.last as usize];
            if row.len() != arity {
                return Err(LowerFailure::at(
                    ErrorCode::CostExpression,
                    fact.start,
                    fact.start.saturating_add(1),
                    u32::MAX,
                ));
            }
            let cost_id = row[key_arity] as usize;
            let cost = value_table.get(cost_id).copied();
            let TypedValue::Integer(cost) = cost.ok_or_else(|| {
                LowerFailure::at(
                    ErrorCode::CostExpression,
                    fact.start,
                    fact.start.saturating_add(1),
                    u32::MAX,
                )
            })?
            else {
                return Err(LowerFailure::at(
                    ErrorCode::CostExpression,
                    fact.start,
                    fact.start.saturating_add(1),
                    u32::MAX,
                ));
            };
            if cost < 0 || cost >= i64::from(u32::MAX) {
                return Err(LowerFailure::at(
                    ErrorCode::CostExpression,
                    fact.start,
                    fact.start.saturating_add(1),
                    u32::MAX,
                ));
            }
            tuple_storage[0].extend_from_slice(&row[..key_arity]);
            cost_storage[0]
                .as_mut()
                .expect("weighted costs")
                .push(cost as u32);
            continue;
        }
    }
    for (weighted_relation, &rir_relation) in rir_relations.iter().enumerate().skip(1) {
        tuple_storage[weighted_relation].clone_from(&frozen_closure[rir_relation as usize]);
    }

    let mut slot_pool = Vec::<Slot>::new();
    let mut atom_shapes = Vec::<AtomShape>::new();
    let mut rule_shapes = Vec::<RuleShape>::with_capacity(pair.candidate_rules.len());
    let mut addend_pool = Vec::<Addend>::new();
    for &rule_id in &pair.candidate_rules {
        let rule = rir.rules()[rule_id as usize];
        let head = rir.literals()[rule.head as usize];
        let head_terms = rir.literal_terms(rule.head);
        if head_terms.len() != arity || head_terms.last().is_none() {
            return Err(refuse(head));
        }
        let head_cost = head_terms[arity - 1];
        if head_cost.kind != TERM_VARIABLE
            || head_terms[..key_arity]
                .iter()
                .any(|term| term.kind == TERM_VARIABLE && term.var == head_cost.var)
        {
            return Err(refuse(head));
        }

        let body_first = atom_shapes.len() as u32;
        let mut weighted_costs = Vec::<u16>::new();
        let mut weighted_keys = Vec::<u16>::new();
        let mut structural_fields = Vec::<(u16, u8, u8, u8)>::new();
        let mut var_map = [u8::MAX; 16];
        let mut variables = 0u8;
        for literal_id in rule.first..rule.last {
            let literal = rir.literals()[literal_id as usize];
            if literal.sign == SIGN_COST_DEFINITION {
                continue;
            }
            if literal.sign != SIGN_POSITIVE {
                return Err(refuse(literal));
            }
            let weighted = literal.relation == pair.min_relation;
            let terms = rir.literal_terms(literal_id);
            if weighted {
                if terms.len() != arity {
                    return Err(refuse(literal));
                }
                let cost = terms[arity - 1];
                if cost.kind != TERM_VARIABLE {
                    return Err(refuse(literal));
                }
                if terms[..key_arity]
                    .iter()
                    .any(|term| term.kind == TERM_VARIABLE && term.var == cost.var)
                {
                    return Err(refuse(literal));
                }
                weighted_costs.push(cost.var);
                weighted_keys.extend(
                    terms[..key_arity]
                        .iter()
                        .filter(|term| term.kind == TERM_VARIABLE)
                        .map(|term| term.var),
                );
            }
            let relation = if weighted {
                0
            } else {
                let mapped = relation_map[literal.relation as usize];
                if mapped == u32::MAX || mapped == 0 {
                    return Err(refuse(literal));
                }
                mapped
            };
            let projected_arity = if weighted { key_arity } else { terms.len() };
            if projected_arity == 0 || projected_arity > usize::from(MAX_ARITY) {
                return Err(refuse(literal));
            }
            let first = slot_pool.len() as u32;
            for (column, term) in terms[..projected_arity].iter().copied().enumerate() {
                let slot = project_term(term, &mut var_map, &mut variables, rir.domain(), literal)?;
                slot_pool.push(slot);
                if !weighted && term.kind == TERM_VARIABLE {
                    structural_fields.push((
                        term.var,
                        (atom_shapes.len() as u32 - body_first) as u8,
                        column as u8,
                        frozen_column_type(rir, &frozen_closure, literal.relation, column),
                    ));
                }
            }
            let last = slot_pool.len() as u32;
            atom_shapes.push(AtomShape {
                relation,
                first,
                last,
            });
        }
        let body_last = atom_shapes.len() as u32;
        if body_last - body_first == 0 || body_last - body_first > datalog::MAX_BODY as u32 {
            return Err(refuse(head));
        }
        if weighted_costs
            .iter()
            .any(|var| structural_fields.iter().any(|field| field.0 == *var))
            || weighted_costs
                .iter()
                .any(|var| weighted_keys.iter().any(|key| key == var))
            || weighted_costs
                .iter()
                .enumerate()
                .any(|(index, var)| weighted_costs[..index].contains(var))
            || weighted_keys.contains(&head_cost.var)
            || weighted_costs.contains(&head_cost.var)
        {
            return Err(refuse(head));
        }

        let mut cost_definition = None;
        for literal_id in rule.first..rule.last {
            let literal = rir.literals()[literal_id as usize];
            if literal.sign == SIGN_COST_DEFINITION && cost_definition.replace(literal_id).is_some()
            {
                return Err(refuse(literal));
            }
        }
        if let Some(cost_literal_id) = cost_definition {
            let cost_literal = rir.literals()[cost_literal_id as usize];
            let terms = rir.literal_terms(cost_literal_id);
            if terms.is_empty() || terms[0].kind != TERM_VARIABLE || terms[0].var != head_cost.var {
                return Err(refuse(cost_literal));
            }
            let mut consumed = vec![false; weighted_costs.len()];
            let addends_first = addend_pool.len() as u32;
            for term in &terms[1..] {
                if term.kind == TERM_CONSTANT {
                    let Some(value) = rir.values().get(term.value as usize) else {
                        return Err(refuse(cost_literal));
                    };
                    if value.kind != VALUE_INT || value.int < 0 || value.int >= i64::from(u32::MAX)
                    {
                        return Err(refuse(cost_literal));
                    }
                    addend_pool.push(Addend::Literal(value.int as u32));
                } else if term.kind == TERM_VARIABLE {
                    if let Some(index) =
                        weighted_costs
                            .iter()
                            .enumerate()
                            .find_map(|(index, variable)| {
                                (*variable == term.var && !consumed[index]).then_some(index)
                            })
                    {
                        consumed[index] = true;
                    } else {
                        let mut matching =
                            structural_fields.iter().filter(|field| field.0 == term.var);
                        let Some(field) = matching.next() else {
                            return Err(refuse(cost_literal));
                        };
                        if matching.next().is_some() || field.3 != TYPE_INT {
                            return Err(refuse(cost_literal));
                        }
                        addend_pool.push(Addend::BodyField {
                            body_atom: field.1,
                            column: field.2,
                        });
                    }
                } else {
                    return Err(refuse(cost_literal));
                }
            }
            if consumed.iter().any(|seen| !seen) {
                return Err(refuse(cost_literal));
            }
            let addends_last = addend_pool.len() as u32;
            let head_shape = project_atom(
                0,
                &head_terms[..key_arity],
                &mut slot_pool,
                &mut var_map,
                &mut variables,
                rir.domain(),
                head,
            )?;
            let head_index = atom_shapes.len() as u32;
            atom_shapes.push(head_shape);
            if usize::from(variables) > MAX_WEIGHTED_VARIABLES {
                return Err(refuse(head));
            }
            rule_shapes.push(RuleShape {
                head: head_index,
                body_first,
                body_last,
                variables,
                addends_first,
                addends_last,
            });
        } else {
            if !weighted_costs.is_empty() {
                return Err(refuse(head));
            }
            let mut matching = structural_fields
                .iter()
                .filter(|field| field.0 == head_cost.var);
            let Some(field) = matching.next() else {
                return Err(refuse(head));
            };
            if matching.next().is_some() || field.3 != TYPE_INT {
                return Err(refuse(head));
            }
            let addends_first = addend_pool.len() as u32;
            addend_pool.push(Addend::BodyField {
                body_atom: field.1,
                column: field.2,
            });
            let addends_last = addend_pool.len() as u32;
            let head_shape = project_atom(
                0,
                &head_terms[..key_arity],
                &mut slot_pool,
                &mut var_map,
                &mut variables,
                rir.domain(),
                head,
            )?;
            let head_index = atom_shapes.len() as u32;
            atom_shapes.push(head_shape);
            if usize::from(variables) > MAX_WEIGHTED_VARIABLES {
                return Err(refuse(head));
            }
            rule_shapes.push(RuleShape {
                head: head_index,
                body_first,
                body_last,
                variables,
                addends_first,
                addends_last,
            });
        }
    }

    // Candidate facts are min seeds. Collapse duplicate keys before contract
    // admission so the seed table already has min-plus semantics.
    if let Some(costs) = cost_storage[0].as_ref() {
        let mut seeds = std::collections::BTreeMap::<Vec<u32>, u32>::new();
        for (key, &cost) in tuple_storage[0].chunks_exact(key_arity).zip(costs.iter()) {
            seeds
                .entry(key.to_vec())
                .and_modify(|best| *best = (*best).min(cost))
                .or_insert(cost);
        }
        tuple_storage[0].clear();
        cost_storage[0].as_mut().expect("weighted costs").clear();
        for (key, cost) in seeds {
            tuple_storage[0].extend_from_slice(&key);
            cost_storage[0].as_mut().expect("weighted costs").push(cost);
        }
    }

    let prepared_atoms: Vec<_> = atom_shapes
        .iter()
        .map(|atom| PreparedWeightedAtom {
            relation: atom.relation,
            slots: &slot_pool[atom.first as usize..atom.last as usize],
        })
        .collect();
    let prepared_rules: Vec<_> = rule_shapes
        .iter()
        .map(|rule| PreparedWeightedRule {
            head: prepared_atoms[rule.head as usize],
            body: &prepared_atoms[rule.body_first as usize..rule.body_last as usize],
            variables: rule.variables,
            addends: &addend_pool[rule.addends_first as usize..rule.addends_last as usize],
        })
        .collect();
    let prepared_facts: Vec<_> = tuple_storage
        .iter()
        .zip(&cost_storage)
        .map(|(tuples, costs)| PreparedWeightedFacts {
            tuples,
            costs: costs.as_deref(),
        })
        .collect();
    let prepared = PreparedWeightedSource {
        domain: value_table.len() as u32,
        values: &value_table,
        relations: &relations,
        rules: &prepared_rules,
        facts: &prepared_facts,
    };
    let source =
        weighted::admit_weighted_prepared(&prepared).map_err(|_| refuse_span(pair.min_span))?;
    Ok(WeightedProjection {
        source,
        rir_relations,
        pair,
    })
}

fn checked_pair(rir: &Rir, pair: &WeightedPair) -> Result<WeightedPair, LowerFailure> {
    ergodis_rel_frontend::lower::recognize_pairs(rir)?
        .into_iter()
        .find(|recognized| recognized == pair)
        .ok_or_else(|| refuse_span(pair.min_span))
}

fn pair_depends_on(rir: &Rir, pair: &WeightedPair, target_min: u32) -> bool {
    let mut seen = vec![false; rir.relations().len()];
    let mut pending = Vec::new();
    for &rule_id in &pair.candidate_rules {
        let rule = rir.rules()[rule_id as usize];
        for literal_id in rule.first..rule.last {
            let relation = rir.literals()[literal_id as usize].relation;
            if relation != u32::MAX {
                pending.push(relation);
            }
        }
    }
    while let Some(relation) = pending.pop() {
        if relation == target_min {
            return true;
        }
        if relation == pair.min_relation || relation as usize >= seen.len() {
            continue;
        }
        if std::mem::replace(&mut seen[relation as usize], true) {
            continue;
        }
        for rule in rir.rules() {
            if rir.literals()[rule.head as usize].relation != relation {
                continue;
            }
            for literal_id in rule.first..rule.last {
                let body_relation = rir.literals()[literal_id as usize].relation;
                if body_relation != u32::MAX {
                    pending.push(body_relation);
                }
            }
        }
    }
    false
}

/// Close the structural relations used by candidate rules over their Boolean
/// defining rules, then freeze the checked predecessor closure.
fn predecessor_closure(
    rir: &Rir,
    pair: &WeightedPair,
    direct_relations: &[bool],
    source_text: &[u8],
    checked: bool,
    allow_downstream: bool,
    prior: Option<(&WeightedPair, &ergodis_contract::weighted::WeightedResult)>,
) -> Result<Vec<Vec<u32>>, LowerFailure> {
    let relation_count = rir.relations().len();
    if direct_relations.len() != relation_count {
        return Err(refuse_span(pair.min_span));
    }

    // Candidate consumers are outside the recognized pair. Min consumers are
    // admitted only for the pipeline caller, which runs them after weighting.
    for (rule_id, rule) in rir.rules().iter().enumerate() {
        let head_relation = rir.literals()[rule.head as usize].relation;
        if pair.candidate_rules.contains(&(rule_id as u32)) || head_relation == pair.min_relation {
            continue;
        }
        for literal_id in rule.first..rule.last {
            let literal = rir.literals()[literal_id as usize];
            if literal.relation == pair.candidate_relation
                || (literal.relation == pair.min_relation && !allow_downstream)
            {
                return Err(refuse(literal));
            }
        }
    }

    let mut relation_mask = direct_relations.to_vec();
    let mut rule_mask = vec![false; rir.rules().len()];
    let mut pending = direct_relations
        .iter()
        .enumerate()
        .filter_map(|(relation, &used)| used.then_some(relation as u32))
        .collect::<Vec<_>>();

    while let Some(relation_id) = pending.pop() {
        if relation_id == pair.min_relation || relation_id == pair.candidate_relation {
            let relation = rir.relations()[relation_id as usize];
            return Err(LowerFailure::at(
                ErrorCode::CostExpression,
                relation.start,
                relation.end,
                u32::MAX,
            ));
        }
        if let Some((prior_pair, _)) = prior {
            if relation_id == prior_pair.min_relation {
                continue;
            }
        }
        let definitions = rules_with_head(rir, relation_id);
        if definitions.is_empty() {
            if rir.relations()[relation_id as usize].kind != ergodis_rel_frontend::lower::REL_INPUT
            {
                let relation = rir.relations()[relation_id as usize];
                return Err(LowerFailure::at(
                    ErrorCode::CostExpression,
                    relation.start,
                    relation.end,
                    u32::MAX,
                ));
            }
            continue;
        }
        for rule_id in definitions {
            if std::mem::replace(&mut rule_mask[rule_id as usize], true) {
                continue;
            }
            let rule = rir.rules()[rule_id as usize];
            for literal_id in rule.first..rule.last {
                let literal = rir.literals()[literal_id as usize];
                if let Some((prior_pair, _)) = prior {
                    if literal.relation == prior_pair.min_relation {
                        return Err(refuse(literal));
                    }
                }
                if literal.sign == SIGN_COST_DEFINITION {
                    return Err(refuse(literal));
                }
                if literal.relation == u32::MAX {
                    continue;
                }
                if literal.relation == pair.min_relation
                    || literal.relation == pair.candidate_relation
                {
                    return Err(refuse(literal));
                }
                let body_relation = literal.relation as usize;
                if !relation_mask[body_relation] {
                    relation_mask[body_relation] = true;
                    pending.push(literal.relation);
                }
            }
        }
    }

    if !rule_mask.iter().any(|&selected| selected) && prior.is_none() {
        let mut frozen = vec![Vec::new(); relation_count];
        for fact in rir.facts() {
            let relation = fact.relation as usize;
            if relation_mask[relation] {
                frozen[relation]
                    .extend_from_slice(&rir.fact_values()[fact.first as usize..fact.last as usize]);
            }
        }
        sort_frozen_rows(rir, &relation_mask, &mut frozen, pair.min_span)?;
        return Ok(frozen);
    }

    let keep_facts = rir
        .facts()
        .iter()
        .map(|fact| {
            relation_mask[fact.relation as usize]
                && prior.is_none_or(|(prior_pair, _)| fact.relation != prior_pair.min_relation)
        })
        .collect::<Vec<_>>();
    let mut filtered_rules = rule_mask;
    if let Some((prior_pair, _)) = prior {
        for (rule_id, rule) in rir.rules().iter().enumerate() {
            if rir.literals()[rule.head as usize].relation == prior_pair.min_relation {
                filtered_rules[rule_id] = false;
            }
        }
    }
    let filtered = rir.clone_filtered(&filtered_rules, &keep_facts);
    let closure = if let Some((prior_pair, result)) = prior {
        if checked {
            crate::rel_stratified::evaluate_seeded(
                &filtered,
                source_text,
                &[],
                crate::rel_stratified::EvaluateOptions::default(),
                prior_pair.min_relation,
                result,
            )
        } else {
            crate::rel_stratified::evaluate_seeded_closure_only(
                &filtered,
                source_text,
                &[],
                crate::rel_stratified::EvaluateOptions::default(),
                prior_pair.min_relation,
                result,
            )
        }
    } else if checked {
        crate::rel_stratified::evaluate(
            &filtered,
            source_text,
            &[],
            crate::rel_stratified::EvaluateOptions::default(),
        )
    } else {
        crate::rel_stratified::evaluate_closure_only(
            &filtered,
            source_text,
            &[],
            crate::rel_stratified::EvaluateOptions::default(),
        )
    }
    .map_err(|_| refuse_span(pair.min_span))?;
    if checked {
        crate::rel_stratified::verify_records(&closure).map_err(|_| refuse_span(pair.min_span))?;
    }

    let mut frozen = vec![Vec::new(); relation_count];
    for (relation_id, &used) in relation_mask.iter().enumerate() {
        if !used {
            continue;
        }
        frozen[relation_id].clone_from(&closure.closure()[relation_id]);
    }
    sort_frozen_rows(rir, &relation_mask, &mut frozen, pair.min_span)?;
    Ok(frozen)
}

fn sort_frozen_rows(
    rir: &Rir,
    relation_mask: &[bool],
    frozen: &mut [Vec<u32>],
    span: ergodis_rel_frontend::lower::Span,
) -> Result<(), LowerFailure> {
    for (relation_id, &used) in relation_mask.iter().enumerate() {
        if !used {
            continue;
        }
        let width = usize::from(rir.relations()[relation_id].arity).max(1);
        let rows = &frozen[relation_id];
        if !rows.len().is_multiple_of(width) {
            return Err(refuse_span(span));
        }
        let mut sorted = rows.chunks_exact(width).collect::<Vec<_>>();
        sorted.sort_unstable();
        sorted.dedup();
        frozen[relation_id] = sorted.into_iter().flatten().copied().collect();
    }
    Ok(())
}

fn rules_with_head(rir: &Rir, relation: u32) -> Vec<u32> {
    rir.rules()
        .iter()
        .enumerate()
        .filter_map(|(index, rule)| {
            (rir.literals()[rule.head as usize].relation == relation).then_some(index as u32)
        })
        .collect()
}

fn frozen_column_type(rir: &Rir, frozen: &[Vec<u32>], relation: u32, column: usize) -> u8 {
    let declared = rir.column_types(relation)[column];
    if declared != ergodis_rel_frontend::lower::TYPE_UNKNOWN {
        return declared;
    }
    let relation_record = rir.relations()[relation as usize];
    let width = usize::from(relation_record.arity);
    if width == 0 {
        return declared;
    }
    let Some(rows) = frozen.get(relation as usize) else {
        return declared;
    };
    if rows.is_empty()
        || !rows.len().is_multiple_of(width)
        || rows.chunks_exact(width).any(|row| {
            let id = row[column];
            id < rir.domain()
                && rir
                    .values()
                    .get(id as usize)
                    .is_none_or(|value| value.kind != VALUE_INT)
        })
    {
        return declared;
    }
    TYPE_INT
}

fn project_term(
    term: Term,
    variables: &mut [u8],
    count: &mut u8,
    domain: u32,
    literal: Literal,
) -> Result<Slot, LowerFailure> {
    match term.kind {
        TERM_CONSTANT if term.value < domain => Ok(Slot::Constant(term.value)),
        TERM_VARIABLE => {
            let index = usize::from(term.var);
            let Some(slot) = variables.get_mut(index) else {
                return Err(refuse(literal));
            };
            if *slot == u8::MAX {
                if usize::from(*count) >= MAX_WEIGHTED_VARIABLES {
                    return Err(refuse(literal));
                }
                *slot = *count;
                *count += 1;
            }
            Ok(Slot::Variable(*slot))
        }
        _ => Err(refuse(literal)),
    }
}

fn project_atom(
    relation: u32,
    terms: &[Term],
    slots: &mut Vec<Slot>,
    variables: &mut [u8],
    count: &mut u8,
    domain: u32,
    literal: Literal,
) -> Result<AtomShape, LowerFailure> {
    if terms.is_empty() || terms.len() > usize::from(MAX_ARITY) {
        return Err(refuse(literal));
    }
    let first = slots.len() as u32;
    for term in terms.iter().copied() {
        slots.push(project_term(term, variables, count, domain, literal)?);
    }
    Ok(AtomShape {
        relation,
        first,
        last: slots.len() as u32,
    })
}

#[cfg(test)]
mod pipeline_projection_tests;
