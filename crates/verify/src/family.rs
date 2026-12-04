//! Independent proof-DAG, antichain and unpruned closure checking.
use crate::{
    datalog_record::Source,
    derivation::{self, Matches, Relations},
};
use ergodis_contract::{
    datalog::{self, Admitted},
    derivation::DerivationCertificate,
    family::{self, Certificate, Error, Set},
};

/// A family that this checker has checked against a freshly admitted source
/// and an independently checked complete least model.
pub struct Checked<'a> {
    certificate: &'a Certificate,
    starts: Vec<usize>,
    pub relations: Relations,
}
impl Checked<'_> {
    pub fn supports(&self, tuple: u32) -> impl Iterator<Item = &[u32]> {
        let from = self.starts[tuple as usize];
        let to = self.starts[tuple as usize + 1];
        self.certificate.members[from..to]
            .iter()
            .map(|&r| self.certificate.support(r).unwrap())
    }
    pub fn tuples(&self) -> usize {
        self.starts.len() - 1
    }
}

#[inline(always)]
fn certificate_bounds(certificate: &Certificate) -> Result<(), Error> {
    if certificate.nodes.len() > family::MAX_NODES
        || certificate.ids.len() > family::MAX_IDS
        || certificate.members.len() > certificate.nodes.len()
    {
        Err(Error::Bound)
    } else {
        Ok(())
    }
}

/// Refuse oversized model components before a checker reserves tuple stores.
pub fn model_bounds(model: &DerivationCertificate) -> Result<(), Error> {
    if u64::from(model.fact_count) + model.rules.len() as u64 > family::MAX_NODES as u64
        || model.tuples.len() > family::MAX_NODES * datalog::MAX_ARITY
        || model.premises.len() > family::MAX_NODES * datalog::MAX_BODY
    {
        return Err(Error::Bound);
    }
    Ok(())
}

pub fn check<'a>(
    source: Source<'_>,
    model: &DerivationCertificate,
    certificate: &'a Certificate,
) -> Result<Checked<'a>, Error> {
    // Refuse untrusted lengths before source admission or model-store reservation.
    certificate_bounds(certificate)?;
    model_bounds(model)?;
    let admitted = source.admit()?;
    let relations = derivation::check_admitted(&admitted, model).map_err(|_| Error::Proof)?;
    let matches = Matches::new(&admitted, &relations).map_err(|_| Error::Proof)?;
    let mut starts = vec![0; matches.count() + 1];
    check_into(&admitted, &matches, certificate, &mut starts)?;
    Ok(Checked {
        certificate,
        starts,
        relations,
    })
}

/// Check only the family obligations over caller-provided model indexes. This
/// issues no verified capability; `check` independently admits and checks the
/// complete model first. The caller reserves one counter per tuple plus one.
pub fn check_into(
    admitted: &Admitted,
    matches: &Matches<'_>,
    certificate: &Certificate,
    starts: &mut [usize],
) -> Result<(), Error> {
    if certificate.schema != family::SCHEMA
        || certificate.source_id != admitted.source_id()
        || admitted.fact_count() as usize != admitted.facts().len()
    {
        return Err(Error::Binding);
    }
    certificate_bounds(certificate)?;
    if matches.count() > family::MAX_NODES {
        return Err(Error::Bound);
    }
    if starts.len() != matches.count() + 1 {
        return Err(Error::Bound);
    }
    starts.fill(0);
    let mut cursor = 0usize;
    for (index, node) in certificate.nodes.iter().enumerate() {
        let reference = index as u32 + 1;
        let support = certificate.support(reference)?;
        if node.start as usize != cursor
            || support.windows(2).any(|w| w[0] >= w[1])
            || support
                .iter()
                .any(|&id| id == 0 || id > admitted.fact_count())
        {
            return Err(Error::Proof);
        }
        cursor += support.len();
        let (relation, tuple) = matches.tuple(node.head).ok_or(Error::Proof)?;
        if node.rule == family::BASE {
            let fact = admitted
                .facts()
                .get(node.premises[0].checked_sub(1).ok_or(Error::Proof)? as usize)
                .ok_or(Error::Proof)?;
            if fact.index + 1 != node.premises[0]
                || node.premises[1..] != [0, 0, 0]
                || relation != fact.relation
                || matches.locate(fact.relation, admitted.tuple(fact)) != Some(node.head)
                || support != [fact.index + 1]
            {
                return Err(Error::Proof);
            }
        } else {
            let rule = admitted
                .rules()
                .get(node.rule as usize)
                .ok_or(Error::Proof)?;
            let mut bindings = [u32::MAX; datalog::MAX_VARIABLES];
            let mut union = Set::default();
            for (i, atom) in rule.body.iter().enumerate() {
                let r = node.premises[i];
                if r == 0 || r >= reference {
                    return Err(Error::Proof);
                }
                let premise = &certificate.nodes[(r - 1) as usize];
                let (pr, pt) = matches.tuple(premise.head).ok_or(Error::Proof)?;
                if pr != atom.relation || !derivation::unify(&atom.slots, pt, &mut bindings) {
                    return Err(Error::Proof);
                }
                union.extend(certificate.support(r)?)?;
            }
            if node.premises[rule.body.len()..].iter().any(|&r| r != 0)
                || relation != rule.head.relation
                || !derivation::head_matches(&rule.head.slots, &bindings, tuple)
                || support.len() != union.as_slice().len()
                || !family::subset(support, union.as_slice())
            {
                return Err(Error::Proof);
            }
        }
    }
    if cursor != certificate.ids.len() {
        return Err(Error::Proof);
    }
    let mut previous = None;
    for &r in &certificate.members {
        let support = certificate.support(r)?;
        let head = certificate.nodes[(r - 1) as usize].head;
        if let Some((old_head, old_r)) = previous {
            if old_head > head
                || (old_head == head && !datalog::precedes(certificate.support(old_r)?, support))
            {
                return Err(Error::Antichain);
            }
        }
        starts[head as usize + 1] += 1;
        if starts[head as usize + 1] > family::MAX_FAMILY {
            return Err(Error::Bound);
        }
        previous = Some((head, r));
    }
    for i in 1..starts.len() {
        starts[i] += starts[i - 1];
    }
    for head in 0..matches.count() {
        let members = &certificate.members[starts[head]..starts[head + 1]];
        for (i, &a) in members.iter().enumerate() {
            for &b in &members[i + 1..] {
                if family::subset(certificate.support(a)?, certificate.support(b)?)
                    || family::subset(certificate.support(b)?, certificate.support(a)?)
                {
                    return Err(Error::Antichain);
                }
            }
        }
    }
    let covered = |head: u32, set: &[u32]| {
        certificate.members[starts[head as usize]..starts[head as usize + 1]]
            .iter()
            .any(|&r| family::subset(certificate.support(r).unwrap(), set))
    };
    for fact in admitted.facts() {
        let head = matches
            .locate(fact.relation, admitted.tuple(fact))
            .ok_or(Error::Incomplete)?;
        if !covered(head, &[fact.index + 1]) {
            return Err(Error::Incomplete);
        }
    }
    let mut products = 0u64;
    let mut failure = None;
    matches
        .visit(|rule, head, premises| {
            let result = (|| {
                let body = admitted.rules()[rule as usize].body.len();
                let mut positions = [0usize; 4];
                let mut ends = [0usize; 4];
                for i in 0..body {
                    positions[i] = starts[premises[i] as usize];
                    ends[i] = starts[premises[i] as usize + 1];
                    if positions[i] == ends[i] {
                        return Ok(());
                    }
                }
                loop {
                    products += 1;
                    if products > family::MAX_PRODUCTS {
                        return Err(Error::Bound);
                    }
                    let mut union = Set::default();
                    for &at in &positions[..body] {
                        union.extend(certificate.support(certificate.members[at])?)?;
                    }
                    if !covered(head, union.as_slice()) {
                        return Err(Error::Incomplete);
                    }
                    let mut i = body;
                    loop {
                        if i == 0 {
                            return Ok(());
                        }
                        i -= 1;
                        positions[i] += 1;
                        if positions[i] < ends[i] {
                            break;
                        }
                        positions[i] = starts[premises[i] as usize];
                    }
                }
            })();
            if let Err(error) = result {
                failure = Some(error);
                true
            } else {
                false
            }
        })
        .map_err(|_| Error::Incomplete)?;
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(())
}
