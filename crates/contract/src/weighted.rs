//! Canonical contract for finite relational min-plus sources.
//!
//! Admission and encoding live here; evaluation and verification do not.
//! Source bytes contain the typed value table, relation metadata, rules,
//! relation-major tuples, and weighted costs. Result bytes contain per-relation
//! row counts, relation-major tuple digits, then parallel costs. The tiny
//! envelope binds source and result digests; correctness still requires the
//! separate support-and-closure checker.
use crate::datalog::{self, Slot};
use crate::rule_contract::{self, Error};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const WEIGHTED_SCHEMA: &str = "finite-weighted-prepared-rules.v1";
pub const MAX_WEIGHTED_BYTES: usize = 1 << 30;
pub const MAX_ADDENDS: usize = 16;
pub const MAX_WEIGHTED_RESULT_BYTES: usize = 1 << 30;
/// Weighted sources carry one value per domain element, so keep their dense
/// resource limit separate from Datalog's packed-key representability bound.
pub const MAX_WEIGHTED_DOMAIN: u32 = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypedValue {
    Other,
    Integer(i64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationKind {
    Structural,
    Weighted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightedRelation<'a> {
    pub name: &'a str,
    pub key_arity: u8,
    pub kind: RelationKind,
    pub input: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedWeightedAtom<'a> {
    pub relation: u32,
    pub slots: &'a [Slot],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Addend {
    Literal(u32),
    BodyField { body_atom: u8, column: u8 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedWeightedRule<'a> {
    pub head: PreparedWeightedAtom<'a>,
    pub body: &'a [PreparedWeightedAtom<'a>],
    pub variables: u8,
    pub addends: &'a [Addend],
}
#[derive(Clone, Copy, Debug)]
pub struct PreparedWeightedFacts<'a> {
    pub tuples: &'a [u32],
    pub costs: Option<&'a [u32]>,
}
#[derive(Clone, Copy, Debug)]
pub struct PreparedWeightedSource<'a> {
    pub domain: u32,
    pub values: &'a [TypedValue],
    pub relations: &'a [WeightedRelation<'a>],
    pub rules: &'a [PreparedWeightedRule<'a>],
    pub facts: &'a [PreparedWeightedFacts<'a>],
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedWeightedRule {
    pub head: datalog::AtomRef,
    pub body: Vec<datalog::AtomRef>,
    pub variables: u8,
    pub addends: Vec<Addend>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedWeighted {
    pub domain: u32,
    pub values: Vec<TypedValue>,
    pub relations: Vec<WeightedRelationOwned>,
    pub rules: Vec<AdmittedWeightedRule>,
    pub tuples: Vec<Vec<u32>>,
    pub costs: Vec<Option<Vec<u32>>>,
    pub source_id: [u8; 32],
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeightedRelationOwned {
    pub name: String,
    pub key_arity: u8,
    pub kind: RelationKind,
    pub input: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct WeightedResult {
    pub relation_counts: Vec<u32>,
    pub tuples: Vec<u32>,
    pub costs: Vec<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightedEnvelope {
    pub source_id: [u8; 32],
    pub result_id: [u8; 32],
}
pub const WEIGHTED_RESULT_SCHEMA: &str = "finite-weighted-result.v1";
pub const WEIGHTED_ENVELOPE_SCHEMA: &str = "finite-weighted-envelope.v1";

/// Compute an offset for a concrete match, rejecting non-integer, negative, and sentinel values.
pub fn matched_addend(
    rule: &AdmittedWeightedRule,
    values: &[TypedValue],
    body_tuples: &[&[u32]],
) -> Result<u32, Error> {
    let mut sum = 0u64;
    for a in &rule.addends {
        let n = match *a {
            Addend::Literal(x) => u64::from(x),
            Addend::BodyField { body_atom, column } => {
                let tuple = *body_tuples.get(body_atom as usize).ok_or(Error::Source)?;
                let id = *tuple.get(column as usize).ok_or(Error::Source)? as usize;
                match values.get(id) {
                    Some(TypedValue::Integer(x)) if *x >= 0 && *x < i64::from(u32::MAX) => {
                        *x as u64
                    }
                    _ => return Err(Error::Source),
                }
            }
        };
        sum = sum.checked_add(n).ok_or(Error::Source)?;
        if sum >= u64::from(u32::MAX) {
            return Err(Error::Source);
        }
    }
    Ok(sum as u32)
}

/// Encode and hash a sorted finite result claim.
pub fn encode_weighted_result(
    result: &WeightedResult,
    domain: u32,
    arities: &[u8],
) -> Result<Vec<u8>, Error> {
    validate_result(result, domain, arities)?;
    let rows = result.costs.len();
    let digits = result.tuples.len();
    let count_bytes = result
        .relation_counts
        .len()
        .checked_mul(4)
        .ok_or(Error::Budget)?;
    let value_bytes = digits
        .checked_add(rows)
        .and_then(|words| words.checked_mul(4))
        .ok_or(Error::Budget)?;
    let encoded_len = 4usize
        .checked_add(count_bytes)
        .and_then(|n| n.checked_add(value_bytes))
        .ok_or(Error::Budget)?;
    if encoded_len > MAX_WEIGHTED_RESULT_BYTES {
        return Err(Error::Budget);
    }
    let mut b = Vec::new();
    b.try_reserve_exact(encoded_len)
        .map_err(|_| Error::Budget)?;
    put32(&mut b, result.relation_counts.len() as u32);
    for &n in &result.relation_counts {
        put32(&mut b, n);
    }
    let mut off = 0usize;
    for (i, &n) in result.relation_counts.iter().enumerate() {
        let len = (n as usize) * arities[i] as usize;
        for &x in &result.tuples[off..off + len] {
            put32(&mut b, x);
        }
        off += len;
    }
    for &x in &result.costs {
        put32(&mut b, x);
    }
    Ok(b)
}
pub fn weighted_result_identity(bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(WEIGHTED_RESULT_SCHEMA.as_bytes());
    h.update([0]);
    h.update(bytes);
    h.finalize().into()
}
pub fn encode_weighted_result_for_source(
    result: &WeightedResult,
    source: &AdmittedWeighted,
) -> Result<Vec<u8>, Error> {
    if result.relation_counts.len() != source.relations.len()
        || result
            .relation_counts
            .iter()
            .zip(&source.relations)
            .any(|(&n, r)| r.kind == RelationKind::Structural && n != 0)
    {
        return Err(Error::Source);
    }
    let arities: Vec<u8> = source.relations.iter().map(|r| r.key_arity).collect();
    encode_weighted_result(result, source.domain, &arities)
}

pub fn decode_weighted_result_for_source(
    bytes: &[u8],
    source: &AdmittedWeighted,
) -> Result<WeightedResult, Error> {
    let arities: Vec<u8> = source.relations.iter().map(|r| r.key_arity).collect();
    let result = decode_weighted_result(bytes, source.domain, &arities)?;
    if result
        .relation_counts
        .iter()
        .zip(&source.relations)
        .any(|(&n, r)| r.kind == RelationKind::Structural && n != 0)
    {
        return Err(Error::Source);
    }
    Ok(result)
}
pub fn decode_weighted_result(
    bytes: &[u8],
    domain: u32,
    arities: &[u8],
) -> Result<WeightedResult, Error> {
    if bytes.len() > MAX_WEIGHTED_RESULT_BYTES {
        return Err(Error::Budget);
    }
    let mut r = Reader { b: bytes, p: 0 };
    let nr = r.u32()? as usize;
    if nr != arities.len() || nr > datalog::MAX_RELATIONS {
        return Err(Error::Source);
    }
    let mut relation_counts = Vec::with_capacity(nr);
    for _ in 0..nr {
        relation_counts.push(r.u32()?);
    }
    let total = relation_counts
        .iter()
        .try_fold(0usize, |a, &x| a.checked_add(x as usize))
        .ok_or(Error::Budget)?;
    let digits = relation_counts
        .iter()
        .zip(arities)
        .try_fold(0usize, |a, (&n, &ar)| {
            a.checked_add((n as usize).checked_mul(ar as usize)?)
        })
        .ok_or(Error::Budget)?;
    if digits.checked_add(total).and_then(|x| x.checked_mul(4)) != Some(r.remaining()) {
        return Err(Error::Encoding);
    }
    let mut tuples = Vec::with_capacity(digits);
    for _ in 0..digits {
        tuples.push(r.u32()?);
    }
    let mut costs = Vec::with_capacity(total);
    for _ in 0..total {
        costs.push(r.u32()?);
    }
    if r.remaining() != 0 {
        return Err(Error::Encoding);
    }
    let out = WeightedResult {
        relation_counts,
        tuples,
        costs,
    };
    validate_result(&out, domain, arities)?;
    if encode_weighted_result(&out, domain, arities)? != bytes {
        return Err(Error::Encoding);
    }
    Ok(out)
}
fn validate_result(result: &WeightedResult, domain: u32, arities: &[u8]) -> Result<(), Error> {
    if result.relation_counts.len() != arities.len()
        || result.relation_counts.len() > datalog::MAX_RELATIONS
    {
        return Err(Error::Source);
    }
    let total = result
        .relation_counts
        .iter()
        .try_fold(0usize, |a, &x| a.checked_add(x as usize))
        .ok_or(Error::Budget)?;
    let digits = result
        .relation_counts
        .iter()
        .zip(arities)
        .try_fold(0usize, |a, (&n, &ar)| {
            a.checked_add((n as usize).checked_mul(ar as usize)?)
        })
        .ok_or(Error::Budget)?;
    if result.tuples.len() != digits
        || result.costs.len() != total
        || result.tuples.iter().any(|&x| x >= domain)
        || result.costs.contains(&u32::MAX)
    {
        return Err(Error::Source);
    }
    let mut to = 0usize;
    for (i, &n) in result.relation_counts.iter().enumerate() {
        let ar = arities[i] as usize;
        for j in 1..n as usize {
            let a = &result.tuples[to + (j - 1) * ar..to + j * ar];
            let b = &result.tuples[to + j * ar..to + (j + 1) * ar];
            if a >= b {
                return Err(Error::Encoding);
            }
        }
        to += n as usize * ar;
    }
    Ok(())
}
pub fn encode_weighted_envelope(e: WeightedEnvelope) -> Vec<u8> {
    let mut b = Vec::with_capacity(64);
    b.extend(WEIGHTED_ENVELOPE_SCHEMA.as_bytes());
    b.push(0);
    b.extend(1u32.to_le_bytes());
    b.extend(e.source_id);
    b.extend(e.result_id);
    b
}
pub fn decode_weighted_envelope(b: &[u8]) -> Result<WeightedEnvelope, Error> {
    let prefix = [
        WEIGHTED_ENVELOPE_SCHEMA.as_bytes(),
        &[0],
        &1u32.to_le_bytes(),
    ]
    .concat();
    if b.len() != prefix.len() + 64 || !b.starts_with(&prefix) {
        return Err(Error::Encoding);
    }
    let mut source_id = [0; 32];
    source_id.copy_from_slice(&b[prefix.len()..prefix.len() + 32]);
    let mut result_id = [0; 32];
    result_id.copy_from_slice(&b[prefix.len() + 32..]);
    Ok(WeightedEnvelope {
        source_id,
        result_id,
    })
}

/// Admit and canonicalize a resolved source. Weighted fact duplicates combine by minimum.
pub fn admit_weighted_prepared(s: &PreparedWeightedSource<'_>) -> Result<AdmittedWeighted, Error> {
    if s.domain == 0 || s.domain > MAX_WEIGHTED_DOMAIN || s.values.len() != s.domain as usize {
        return Err(Error::Budget);
    }
    let nr = s.relations.len();
    if nr == 0
        || nr > datalog::MAX_RELATIONS
        || s.facts.len() != nr
        || s.rules.len() > datalog::MAX_RULES
    {
        return Err(Error::Budget);
    }
    let mut names = BTreeSet::new();
    let mut rels = Vec::with_capacity(nr);
    for r in s.relations {
        let arity = match r.kind {
            RelationKind::Structural => r.key_arity,
            RelationKind::Weighted => r.key_arity,
        };
        if !rule_contract::is_identifier(r.name)
            || arity == 0
            || usize::from(arity) > datalog::MAX_ARITY
            || !names.insert(r.name)
        {
            return Err(Error::Source);
        }
        if r.kind == RelationKind::Structural && !r.input {
            return Err(Error::Source);
        }
        rels.push(WeightedRelationOwned {
            name: r.name.to_owned(),
            key_arity: arity,
            kind: r.kind,
            input: r.input,
        });
    }
    let mut tuples = Vec::with_capacity(nr);
    let mut costs = Vec::with_capacity(nr);
    let mut keys: Vec<(u64, u32)> = Vec::new();
    for (i, f) in s.facts.iter().enumerate() {
        let r = s.relations[i];
        let stride = usize::from(r.key_arity);
        if f.tuples.len() % stride != 0 || (r.kind == RelationKind::Weighted) != (f.costs.is_some())
        {
            return Err(Error::Source);
        }
        let n = f.tuples.len() / stride;
        if n > u32::MAX as usize {
            return Err(Error::Budget);
        }
        if f.costs
            .is_some_and(|c| c.len() != n || c.contains(&u32::MAX))
        {
            return Err(Error::Source);
        }
        keys.clear();
        keys.try_reserve_exact(n).map_err(|_| Error::Budget)?;
        for (j, row) in f.tuples.chunks_exact(stride).enumerate() {
            let mut key = 0u64;
            for &value in row {
                if value >= s.domain {
                    return Err(Error::Source);
                }
                key = key * u64::from(s.domain) + u64::from(value);
            }
            keys.push((key, j as u32));
        }
        keys.sort_unstable();
        let mut ts = Vec::with_capacity(n * stride);
        let mut cs = (r.kind == RelationKind::Weighted).then(|| Vec::with_capacity(n));
        let mut at = 0;
        while at < keys.len() {
            let key = keys[at].0;
            let first_row = keys[at].1 as usize;
            at += 1;
            let mut min_cost = f.costs.map_or(0, |all| all[first_row]);
            while at < keys.len() && keys[at].0 == key {
                let row = keys[at].1 as usize;
                if let Some(all) = f.costs {
                    min_cost = min_cost.min(all[row]);
                }
                at += 1;
            }
            ts.extend_from_slice(&f.tuples[first_row * stride..(first_row + 1) * stride]);
            if let Some(out) = &mut cs {
                out.push(min_cost);
            }
        }
        tuples.push(ts);
        costs.push(cs);
    }
    let mut rules = Vec::with_capacity(s.rules.len());
    for rule in s.rules {
        if rule.body.is_empty()
            || rule.body.len() > datalog::MAX_BODY
            || rule.variables as usize > datalog::MAX_VARIABLES
        {
            return Err(Error::Source);
        }
        let convert = |a: PreparedWeightedAtom<'_>| -> Result<datalog::AtomRef, Error> {
            let r = s.relations.get(a.relation as usize).ok_or(Error::Source)?;
            if a.slots.len() != r.key_arity as usize {
                return Err(Error::Source);
            }
            for slot in a.slots {
                if let Slot::Constant(v) = slot {
                    if *v >= s.domain {
                        return Err(Error::Source);
                    }
                } else if let Slot::Variable(v) = slot {
                    if *v >= rule.variables {
                        return Err(Error::Source);
                    }
                }
            }
            Ok(datalog::AtomRef {
                relation: a.relation,
                slots: a.slots.to_vec(),
            })
        };
        let head = convert(rule.head)?;
        if s.relations[head.relation as usize].kind != RelationKind::Weighted
            || s.relations[head.relation as usize].input
        {
            return Err(Error::Source);
        }
        let body = rule
            .body
            .iter()
            .copied()
            .map(convert)
            .collect::<Result<Vec<_>, _>>()?;
        let mut first = 0u8;
        for atom in &body {
            for sl in &atom.slots {
                if let Slot::Variable(v) = sl {
                    if *v > first {
                        return Err(Error::Source);
                    }
                    if *v == first {
                        first = first.checked_add(1).ok_or(Error::Source)?;
                    }
                }
            }
        }
        for sl in &head.slots {
            if let Slot::Variable(v) = sl {
                if *v >= first {
                    return Err(Error::Source);
                }
            }
        }
        if first != rule.variables || rule.addends.len() > MAX_ADDENDS {
            return Err(Error::Source);
        }
        for a in rule.addends {
            if let Addend::BodyField { body_atom, column } = a {
                let b = rule.body.get(*body_atom as usize).ok_or(Error::Source)?;
                if usize::from(*column) >= b.slots.len() {
                    return Err(Error::Source);
                }
            }
            if let Addend::Literal(x) = a {
                if *x == u32::MAX {
                    return Err(Error::Source);
                }
            }
        }
        rules.push(AdmittedWeightedRule {
            head,
            body,
            variables: rule.variables,
            addends: rule.addends.to_vec(),
        });
    }
    let mut out = AdmittedWeighted {
        domain: s.domain,
        values: s.values.to_vec(),
        relations: rels,
        rules,
        tuples,
        costs,
        source_id: [0; 32],
    };
    out.source_id = hash_admitted(&out)?;
    Ok(out)
}

pub fn encode_weighted_prepared(s: &PreparedWeightedSource<'_>) -> Result<Vec<u8>, Error> {
    encode_admitted(&admit_weighted_prepared(s)?)
}

/// Re-encode an admitted weighted source only while its stored identity still
/// binds the canonical bytes. Callers that mutate admitted rows must re-admit
/// the resulting prepared source to obtain a new identity.
pub fn encode_weighted_admitted(source: &AdmittedWeighted) -> Result<Vec<u8>, Error> {
    let bytes = encode_admitted(source)?;
    if weighted_identity(&bytes) != source.source_id {
        return Err(Error::Binding);
    }
    Ok(bytes)
}

pub fn weighted_identity(bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(WEIGHTED_SCHEMA.as_bytes());
    h.update([0]);
    h.update(bytes);
    h.finalize().into()
}
fn put32(v: &mut Vec<u8>, x: u32) {
    v.extend(x.to_le_bytes());
}

fn validate_admitted_shape(a: &AdmittedWeighted) -> Result<(), Error> {
    if a.relations.len() != a.tuples.len() || a.relations.len() != a.costs.len() {
        return Err(Error::Source);
    }
    for ((relation, tuples), costs) in a.relations.iter().zip(&a.tuples).zip(&a.costs) {
        let arity = usize::from(relation.key_arity);
        if arity == 0 || !tuples.len().is_multiple_of(arity) {
            return Err(Error::Source);
        }
        match (relation.kind, costs) {
            (RelationKind::Structural, None) => {}
            (RelationKind::Weighted, Some(costs)) if costs.len() == tuples.len() / arity => {}
            _ => return Err(Error::Source),
        }
    }
    Ok(())
}

fn encode_admitted(a: &AdmittedWeighted) -> Result<Vec<u8>, Error> {
    validate_admitted_shape(a)?;
    let mut v = Vec::new();
    put32(&mut v, a.domain);
    put32(&mut v, a.values.len() as u32);
    for x in &a.values {
        match x {
            TypedValue::Other => v.push(0),
            TypedValue::Integer(i) => {
                v.push(1);
                v.extend(i.to_le_bytes());
            }
        }
    }
    put32(&mut v, a.relations.len() as u32);
    for r in &a.relations {
        put32(&mut v, r.name.len() as u32);
        v.extend(r.name.as_bytes());
        v.push(r.key_arity);
        v.push(match r.kind {
            RelationKind::Structural => 0,
            RelationKind::Weighted => 1,
        });
        v.push(r.input as u8);
    }
    put32(&mut v, a.rules.len() as u32);
    for r in &a.rules {
        v.push(r.variables);
        v.push(r.body.len() as u8);
        for atom in std::iter::once(&r.head).chain(&r.body) {
            put32(&mut v, atom.relation);
            v.push(atom.slots.len() as u8);
            for x in &atom.slots {
                match x {
                    Slot::Constant(x) => {
                        v.push(0);
                        put32(&mut v, *x)
                    }
                    Slot::Variable(x) => {
                        v.push(1);
                        v.push(*x)
                    }
                }
            }
        }
        put32(&mut v, r.addends.len() as u32);
        for x in &r.addends {
            match x {
                Addend::Literal(x) => {
                    v.push(0);
                    put32(&mut v, *x)
                }
                Addend::BodyField { body_atom, column } => {
                    v.push(1);
                    v.push(*body_atom);
                    v.push(*column)
                }
            }
        }
    }
    for (i, ts) in a.tuples.iter().enumerate() {
        put32(
            &mut v,
            (ts.len() / a.relations[i].key_arity as usize) as u32,
        );
        for x in ts {
            put32(&mut v, *x)
        }
        if let Some(cs) = &a.costs[i] {
            for x in cs {
                put32(&mut v, *x)
            }
        }
    }
    if v.len() > MAX_WEIGHTED_BYTES {
        return Err(Error::Budget);
    }
    Ok(v)
}

fn hash_admitted(a: &AdmittedWeighted) -> Result<[u8; 32], Error> {
    validate_admitted_shape(a)?;
    let mut h = Sha256::new();
    h.update(WEIGHTED_SCHEMA.as_bytes());
    h.update([0]);
    let mut len = 0usize;
    macro_rules! byte {
        ($x:expr) => {{
            h.update([$x]);
            len += 1;
        }};
    }
    macro_rules! word {
        ($x:expr) => {{
            h.update(($x).to_le_bytes());
            len += 4;
        }};
    }
    macro_rules! bytes {
        ($x:expr) => {{
            h.update($x);
            len += ($x).len();
        }};
    }
    word!(a.domain);
    word!(a.values.len() as u32);
    for value in &a.values {
        match value {
            TypedValue::Other => byte!(0),
            TypedValue::Integer(x) => {
                byte!(1);
                bytes!(x.to_le_bytes());
            }
        }
    }
    word!(a.relations.len() as u32);
    for relation in &a.relations {
        word!(relation.name.len() as u32);
        bytes!(relation.name.as_bytes());
        byte!(relation.key_arity);
        byte!(match relation.kind {
            RelationKind::Structural => 0,
            RelationKind::Weighted => 1,
        });
        byte!(relation.input as u8);
    }
    word!(a.rules.len() as u32);
    for rule in &a.rules {
        byte!(rule.variables);
        byte!(rule.body.len() as u8);
        for atom in std::iter::once(&rule.head).chain(&rule.body) {
            word!(atom.relation);
            byte!(atom.slots.len() as u8);
            for slot in &atom.slots {
                match slot {
                    Slot::Constant(x) => {
                        byte!(0);
                        word!(*x);
                    }
                    Slot::Variable(x) => {
                        byte!(1);
                        byte!(*x);
                    }
                }
            }
        }
        word!(rule.addends.len() as u32);
        for addend in &rule.addends {
            match addend {
                Addend::Literal(x) => {
                    byte!(0);
                    word!(*x);
                }
                Addend::BodyField { body_atom, column } => {
                    byte!(1);
                    byte!(*body_atom);
                    byte!(*column);
                }
            }
        }
    }
    for (i, tuples) in a.tuples.iter().enumerate() {
        word!((tuples.len() / a.relations[i].key_arity as usize) as u32);
        for &value in tuples {
            word!(value);
        }
        if let Some(costs) = &a.costs[i] {
            for &cost in costs {
                word!(cost);
            }
        }
    }
    if len > MAX_WEIGHTED_BYTES {
        return Err(Error::Budget);
    }
    Ok(h.finalize().into())
}
/// Decode only canonical bytes; admission followed by re-encoding enforces one representation.
pub fn decode_weighted_prepared(bytes: &[u8]) -> Result<AdmittedWeighted, Error> {
    if bytes.len() > MAX_WEIGHTED_BYTES {
        return Err(Error::Budget);
    }
    let mut r = Reader { b: bytes, p: 0 };
    let domain = r.u32()?;
    let nv = r.u32()? as usize;
    if domain == 0 || domain > MAX_WEIGHTED_DOMAIN || nv != domain as usize {
        return Err(Error::Source);
    }
    let mut values = Vec::with_capacity(nv);
    for _ in 0..nv {
        values.push(match r.u8()? {
            0 => TypedValue::Other,
            1 => TypedValue::Integer(r.i64()?),
            _ => return Err(Error::Encoding),
        })
    }
    let nr = r.u32()? as usize;
    if nr == 0 || nr > datalog::MAX_RELATIONS {
        return Err(Error::Budget);
    }
    let mut rels = Vec::with_capacity(nr);
    for _ in 0..nr {
        let n = r.u32()? as usize;
        let name = std::str::from_utf8(r.take(n)?)
            .map_err(|_| Error::Encoding)?
            .to_owned();
        let key_arity = r.u8()?;
        let kind = match r.u8()? {
            0 => RelationKind::Structural,
            1 => RelationKind::Weighted,
            _ => return Err(Error::Encoding),
        };
        let input = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Encoding),
        };
        rels.push(WeightedRelationOwned {
            name,
            key_arity,
            kind,
            input,
        });
    }
    let nrule = r.u32()? as usize;
    if nrule > datalog::MAX_RULES {
        return Err(Error::Budget);
    }
    let mut rules = Vec::with_capacity(nrule);
    for _ in 0..nrule {
        let variables = r.u8()?;
        let nb = r.u8()? as usize;
        let mut atoms = Vec::with_capacity(nb + 1);
        for _ in 0..=nb {
            let relation = r.u32()?;
            let n = r.u8()? as usize;
            let mut slots = Vec::with_capacity(n);
            for _ in 0..n {
                slots.push(match r.u8()? {
                    0 => Slot::Constant(r.u32()?),
                    1 => Slot::Variable(r.u8()?),
                    _ => return Err(Error::Encoding),
                });
            }
            atoms.push(datalog::AtomRef { relation, slots });
        }
        let na = r.u32()? as usize;
        if na > MAX_ADDENDS {
            return Err(Error::Budget);
        }
        let mut addends = Vec::with_capacity(na);
        for _ in 0..na {
            addends.push(match r.u8()? {
                0 => Addend::Literal(r.u32()?),
                1 => Addend::BodyField {
                    body_atom: r.u8()?,
                    column: r.u8()?,
                },
                _ => return Err(Error::Encoding),
            });
        }
        rules.push(AdmittedWeightedRule {
            head: atoms.remove(0),
            body: atoms,
            variables,
            addends,
        });
    }
    let mut ts = Vec::with_capacity(nr);
    let mut cs = Vec::with_capacity(nr);
    for rel in &rels {
        let n = r.u32()? as usize;
        let ar = rel.key_arity as usize;
        let digits = n.checked_mul(ar).ok_or(Error::Budget)?;
        let words = digits
            .checked_add(usize::from(rel.kind == RelationKind::Weighted) * n)
            .ok_or(Error::Budget)?;
        let bytes_needed = words.checked_mul(4).ok_or(Error::Budget)?;
        if bytes_needed > r.remaining() {
            return Err(Error::Encoding);
        }
        let mut t = Vec::with_capacity(digits);
        for _ in 0..digits {
            t.push(r.u32()?)
        }
        let c = if rel.kind == RelationKind::Weighted {
            let mut x = Vec::with_capacity(n);
            for _ in 0..n {
                x.push(r.u32()?)
            }
            Some(x)
        } else {
            None
        };
        ts.push(t);
        cs.push(c);
    }
    if r.p != bytes.len() {
        return Err(Error::Encoding);
    }
    let borrowed_rels: Vec<_> = rels
        .iter()
        .map(|x| WeightedRelation {
            name: &x.name,
            key_arity: x.key_arity,
            kind: x.kind,
            input: x.input,
        })
        .collect();
    let borrowed_rules: Vec<_> = rules
        .iter()
        .map(|x| {
            let body: Vec<_> = x
                .body
                .iter()
                .map(|a| PreparedWeightedAtom {
                    relation: a.relation,
                    slots: &a.slots,
                })
                .collect();
            (
                PreparedWeightedRule {
                    head: PreparedWeightedAtom {
                        relation: x.head.relation,
                        slots: &x.head.slots,
                    },
                    body: &[],
                    variables: x.variables,
                    addends: &x.addends,
                },
                body,
            )
        })
        .collect();
    let bodies: Vec<Vec<PreparedWeightedAtom<'_>>> =
        borrowed_rules.iter().map(|(_, b)| b.clone()).collect();
    let prep_rules: Vec<_> = borrowed_rules
        .iter()
        .enumerate()
        .map(|(i, (x, _))| PreparedWeightedRule {
            body: &bodies[i],
            ..*x
        })
        .collect();
    let fact_refs: Vec<_> = ts
        .iter()
        .zip(&cs)
        .map(|(t, c)| PreparedWeightedFacts {
            tuples: t,
            costs: c.as_deref(),
        })
        .collect();
    let admitted = admit_weighted_prepared(&PreparedWeightedSource {
        domain,
        values: &values,
        relations: &borrowed_rels,
        rules: &prep_rules,
        facts: &fact_refs,
    })?;
    if encode_admitted(&admitted)? != bytes {
        return Err(Error::Encoding);
    }
    Ok(admitted)
}
struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let e = self.p.checked_add(n).ok_or(Error::Encoding)?;
        let x = self.b.get(self.p..e).ok_or(Error::Encoding)?;
        self.p = e;
        Ok(x)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| Error::Encoding)?,
        ))
    }
    fn i64(&mut self) -> Result<i64, Error> {
        Ok(i64::from_le_bytes(
            self.take(8)?.try_into().map_err(|_| Error::Encoding)?,
        ))
    }
    fn remaining(&self) -> usize {
        self.b.len() - self.p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admitted_hash_and_encoder_refuse_malformed_parallel_metadata() {
        let admitted = AdmittedWeighted {
            domain: 1,
            values: vec![TypedValue::Other],
            relations: vec![WeightedRelationOwned {
                name: "rows".into(),
                key_arity: 2,
                kind: RelationKind::Weighted,
                input: true,
            }],
            rules: vec![],
            tuples: vec![vec![0, 0]],
            costs: vec![Some(vec![7])],
            source_id: [0; 32],
        };
        assert_eq!(
            hash_admitted(&admitted).unwrap(),
            weighted_identity(&encode_admitted(&admitted).unwrap())
        );
        let mutations: &[fn(&mut AdmittedWeighted)] = &[
            |a| a.relations[0].key_arity = 0,
            |a| a.relations.clear(),
            |a| a.tuples.clear(),
            |a| a.costs.clear(),
            |a| a.tuples[0].push(0),
            |a| a.costs[0].as_mut().unwrap().clear(),
            |a| a.costs[0] = None,
            |a| a.relations[0].kind = RelationKind::Structural,
        ];
        for mutate in mutations {
            let mut malformed = admitted.clone();
            mutate(&mut malformed);
            assert_eq!(hash_admitted(&malformed), Err(Error::Source));
            assert_eq!(encode_admitted(&malformed), Err(Error::Source));
        }
        let mut structural = admitted;
        structural.relations[0].kind = RelationKind::Structural;
        structural.costs[0] = None;
        assert_eq!(
            hash_admitted(&structural).unwrap(),
            weighted_identity(&encode_admitted(&structural).unwrap())
        );
    }

    #[test]
    fn prepared_source_roundtrips_and_normalizes_weighted_duplicates() {
        let values = [TypedValue::Other, TypedValue::Other, TypedValue::Integer(5)];
        let relations = [
            WeightedRelation {
                name: "edge",
                key_arity: 3,
                kind: RelationKind::Structural,
                input: true,
            },
            WeightedRelation {
                name: "dist",
                key_arity: 1,
                kind: RelationKind::Weighted,
                input: false,
            },
        ];
        let body = [
            PreparedWeightedAtom {
                relation: 1,
                slots: &[Slot::Variable(0)],
            },
            PreparedWeightedAtom {
                relation: 0,
                slots: &[Slot::Variable(0), Slot::Variable(1), Slot::Constant(2)],
            },
        ];
        let rules = [PreparedWeightedRule {
            head: PreparedWeightedAtom {
                relation: 1,
                slots: &[Slot::Variable(1)],
            },
            body: &body,
            variables: 2,
            addends: &[Addend::BodyField {
                body_atom: 1,
                column: 2,
            }],
        }];
        let facts = [
            PreparedWeightedFacts {
                tuples: &[0, 1, 2],
                costs: None,
            },
            PreparedWeightedFacts {
                tuples: &[0, 2, 0],
                costs: Some(&[9, 8, 4]),
            },
        ];
        let source = PreparedWeightedSource {
            domain: 3,
            values: &values,
            relations: &relations,
            rules: &rules,
            facts: &facts,
        };
        let bytes = encode_weighted_prepared(&source).unwrap();
        let decoded = decode_weighted_prepared(&bytes).unwrap();
        assert_eq!(decoded.tuples[1], [0, 2]);
        assert_eq!(decoded.costs[1].as_deref(), Some(&[4, 8][..]));
        assert_eq!(encode_admitted(&decoded).unwrap(), bytes);
        assert_eq!(decoded.source_id, weighted_identity(&bytes));
        assert_eq!(
            matched_addend(&decoded.rules[0], &values, &[&[0], &[0, 1, 2]]).unwrap(),
            5
        );
        assert!(matched_addend(&decoded.rules[0], &values, &[&[0], &[0, 1, 3]]).is_err());

        let reversed_facts = [
            facts[0],
            PreparedWeightedFacts {
                tuples: &[0, 2, 0],
                costs: Some(&[4, 8, 9]),
            },
        ];
        let reordered = encode_weighted_prepared(&PreparedWeightedSource {
            facts: &reversed_facts,
            ..source
        })
        .unwrap();
        assert_eq!(weighted_identity(&bytes), weighted_identity(&reordered));

        let changed_values = [TypedValue::Other, TypedValue::Other, TypedValue::Integer(6)];
        let changed = encode_weighted_prepared(&PreparedWeightedSource {
            values: &changed_values,
            ..source
        })
        .unwrap();
        assert_ne!(weighted_identity(&bytes), weighted_identity(&changed));

        assert!(decode_weighted_prepared(&bytes[..bytes.len() - 1]).is_err());
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode_weighted_prepared(&extra).is_err());
        let mut noncanonical = bytes.clone();
        let tuple_start = noncanonical.len() - 16;
        noncanonical[tuple_start..tuple_start + 4].copy_from_slice(&2u32.to_le_bytes());
        noncanonical[tuple_start + 4..tuple_start + 8].copy_from_slice(&0u32.to_le_bytes());
        assert!(decode_weighted_prepared(&noncanonical).is_err());
    }

    #[test]
    fn admitted_encoder_rejects_stale_source_identity() {
        let values = [TypedValue::Other];
        let relations = [WeightedRelation {
            name: "value",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        }];
        let facts = [PreparedWeightedFacts {
            tuples: &[],
            costs: Some(&[]),
        }];
        let prepared = PreparedWeightedSource {
            domain: 1,
            values: &values,
            relations: &relations,
            rules: &[],
            facts: &facts,
        };
        let bytes = encode_weighted_prepared(&prepared).unwrap();
        let admitted = decode_weighted_prepared(&bytes).unwrap();
        assert_eq!(encode_weighted_admitted(&admitted).unwrap(), bytes);

        let mut changed_source = admitted.clone();
        changed_source.values[0] = TypedValue::Integer(7);
        assert_eq!(
            encode_weighted_admitted(&changed_source),
            Err(Error::Binding)
        );

        let mut changed_identity = admitted;
        changed_identity.source_id[0] ^= 1;
        assert_eq!(
            encode_weighted_admitted(&changed_identity),
            Err(Error::Binding)
        );
    }

    #[test]
    fn result_and_envelope_encodings_are_strict() {
        let result = WeightedResult {
            relation_counts: vec![2],
            tuples: vec![0, 2],
            costs: vec![1, 7],
        };
        let bytes = encode_weighted_result(&result, 3, &[1]).unwrap();
        assert_eq!(decode_weighted_result(&bytes, 3, &[1]).unwrap(), result);
        let mut unsorted = result.clone();
        unsorted.tuples.swap(0, 1);
        assert!(encode_weighted_result(&unsorted, 3, &[1]).is_err());
        let structural = WeightedResult {
            relation_counts: vec![1, 2],
            tuples: vec![0, 1, 2, 0, 2],
            costs: vec![0, 1, 7],
        };
        let source = AdmittedWeighted {
            domain: 3,
            values: vec![TypedValue::Other; 3],
            relations: vec![
                WeightedRelationOwned {
                    name: "edge".into(),
                    key_arity: 3,
                    kind: RelationKind::Structural,
                    input: true,
                },
                WeightedRelationOwned {
                    name: "dist".into(),
                    key_arity: 1,
                    kind: RelationKind::Weighted,
                    input: false,
                },
            ],
            rules: vec![],
            tuples: vec![],
            costs: vec![],
            source_id: [0; 32],
        };
        assert!(encode_weighted_result_for_source(&structural, &source).is_err());
        let envelope = WeightedEnvelope {
            source_id: [3; 32],
            result_id: weighted_result_identity(&bytes),
        };
        assert_eq!(
            decode_weighted_envelope(&encode_weighted_envelope(envelope)).unwrap(),
            envelope
        );
        let mut malformed = bytes;
        malformed.push(0);
        assert!(decode_weighted_result(&malformed, 3, &[1]).is_err());
    }

    #[test]
    fn weighted_dense_value_table_keeps_its_resource_ceiling() {
        let values = vec![TypedValue::Other; MAX_WEIGHTED_DOMAIN as usize + 1];
        let relations = [WeightedRelation {
            name: "value",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        }];
        let facts = [PreparedWeightedFacts {
            tuples: &[],
            costs: Some(&[]),
        }];
        let source = PreparedWeightedSource {
            domain: MAX_WEIGHTED_DOMAIN + 1,
            values: &values,
            relations: &relations,
            rules: &[],
            facts: &facts,
        };
        assert_eq!(admit_weighted_prepared(&source).err(), Some(Error::Budget));
    }
}
