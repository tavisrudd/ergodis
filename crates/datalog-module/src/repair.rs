//! Checked deletion-only repair of a bounded Boolean model. Required and
//! forbidden heads are immutable caller obligations, outside the fact universe.
use ergodis_contract::{
    datalog,
    derivation::DerivationCertificate,
    family::{Certificate, Error},
};
use ergodis_residual_hitting::{verify_residual_hitting_refutation, ResidualHittingWorkspace};
use ergodis_rules::{family::Workspace, Demand};
use ergodis_verify::{
    datalog_record::Source,
    derivation::{self, Matches},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub relation: u32,
    pub forbidden: Vec<[u32; 2]>,
    pub required: Vec<[u32; 2]>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repair {
    pub source_id: [u8; 32],
    pub policy: Policy,
    pub original: DerivationCertificate,
    pub families: Certificate,
    pub candidates: Vec<u32>,
    pub clauses: Vec<u64>,
    pub deletions: Vec<u32>,
    pub lower_bounds: Vec<Vec<u8>>,
    pub repaired: DerivationCertificate,
}

fn model(bytes: &[u8], max_rows: u32) -> Result<DerivationCertificate, Error> {
    let plan = Demand::encoded_builder(bytes)
        .max_rows(max_rows)
        .build()
        .map_err(|_| Error::Bound)?;
    if plan.workspace_bytes() > 64 * 1024 * 1024 {
        return Err(Error::Bound);
    }
    let mut workspace = plan.workspace().map_err(|_| Error::Bound)?;
    plan.evaluate_into(&mut workspace)
        .map_err(|_| Error::Bound)?;
    plan.certificate(&workspace).map_err(|_| Error::Proof)
}

/// Construct the reduced hitting instance only after independently checking
/// complete families. Facts outside violating supports can always be restored.
/// A fact shared by every support of any required head cannot be deleted.
fn reduction(
    bytes: &[u8],
    model: &DerivationCertificate,
    families: &Certificate,
    policy: &Policy,
) -> Result<(Vec<u32>, Vec<u64>), Error> {
    let checked = ergodis_verify::family::check(Source::Prepared(bytes), model, families)?;
    let admitted = datalog::decode_prepared(bytes).map_err(|_| Error::Binding)?;
    let relation = admitted
        .relations()
        .get(policy.relation as usize)
        .ok_or(Error::Binding)?;
    if relation.arity != 2
        || policy
            .required
            .iter()
            .chain(&policy.forbidden)
            .flatten()
            .any(|&value| value >= admitted.domain())
    {
        return Err(Error::Binding);
    }
    let matches = Matches::new(&admitted, &checked.relations).map_err(|_| Error::Proof)?;
    let mut violating = vec![false; admitted.fact_count() as usize + 1];
    let mut mandatory = vec![false; violating.len()];
    let mut required = Vec::with_capacity(policy.required.len());
    for tuple in &policy.required {
        let row = matches
            .locate(policy.relation, tuple)
            .ok_or(Error::Incomplete)?;
        let first = checked.supports(row).next().ok_or(Error::Incomplete)?;
        for &id in first {
            if checked.supports(row).all(|support| support.contains(&id)) {
                mandatory[id as usize] = true;
            }
        }
        required.push(row);
    }
    let mut forbidden = Vec::with_capacity(policy.forbidden.len());
    for tuple in &policy.forbidden {
        if let Some(row) = matches.locate(policy.relation, tuple) {
            for support in checked.supports(row) {
                for &id in support {
                    violating[id as usize] = true;
                }
            }
            forbidden.push(row);
        }
    }
    let candidates: Vec<u32> = (1..violating.len())
        .filter(|&id| violating[id] && !mandatory[id])
        .map(|id| id as u32)
        .collect();
    if candidates.len() > 64 {
        return Err(Error::Bound);
    }
    // This finite reduction is admitted only when deleting all candidates
    // jointly preserves at least one support of every required head.
    for row in required {
        if !checked.supports(row).any(|support| {
            !support
                .iter()
                .any(|id| candidates.binary_search(id).is_ok())
        }) {
            return Err(Error::Incomplete);
        }
    }
    let mut clauses = Vec::new();
    for row in forbidden {
        for support in checked.supports(row) {
            let mut mask = 0u64;
            for &id in support {
                if let Ok(bit) = candidates.binary_search(&id) {
                    mask |= 1u64 << bit;
                }
            }
            if mask == 0 {
                return Err(Error::Incomplete);
            }
            clauses.push(mask);
        }
    }
    clauses.sort_unstable();
    clauses.dedup();
    Ok((candidates, clauses))
}

fn deleted_source(bytes: &[u8], deletions: &[u32]) -> Result<Vec<u8>, Error> {
    use datalog::{PreparedAtom, PreparedRelation, PreparedRule, PreparedSource};
    let admitted = datalog::decode_prepared(bytes).map_err(|_| Error::Binding)?;
    if deletions.windows(2).any(|w| w[0] >= w[1])
        || deletions
            .iter()
            .any(|&id| id == 0 || id > admitted.fact_count())
    {
        return Err(Error::Proof);
    }
    let relations: Vec<_> = admitted
        .relations()
        .iter()
        .map(|r| PreparedRelation {
            name: &r.name,
            arity: r.arity,
            input: r.input,
        })
        .collect();
    fn atom(a: &datalog::AtomRef) -> PreparedAtom<'_> {
        PreparedAtom {
            relation: a.relation,
            slots: a.slots.as_slice(),
        }
    }
    let bodies: Vec<Vec<_>> = admitted
        .rules()
        .iter()
        .map(|r| r.body.iter().map(&atom).collect())
        .collect();
    let rules: Vec<_> = admitted
        .rules()
        .iter()
        .zip(&bodies)
        .map(|(r, b)| PreparedRule {
            head: atom(&r.head),
            body: b,
            variables: r.variables,
        })
        .collect();
    let mut facts = vec![Vec::new(); relations.len()];
    for fact in admitted.facts() {
        if deletions.binary_search(&(fact.index + 1)).is_err() {
            facts[fact.relation as usize].extend_from_slice(admitted.tuple(fact));
        }
    }
    let facts: Vec<_> = facts.iter().map(Vec::as_slice).collect();
    let source = PreparedSource {
        domain: admitted.domain(),
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };
    let admitted = datalog::admit_prepared(&source).map_err(|_| Error::Binding)?;
    datalog::encode_prepared(&admitted).map_err(|_| Error::Binding)
}

/// Produce one bounded proof. There are at most nine hitting-kernel calls for
/// the admitted four-candidate, cost-at-most-two case.
pub fn produce(bytes: &[u8], max_rows: u32, policy: &Policy) -> Result<Repair, Error> {
    let admitted = datalog::decode_prepared(bytes).map_err(|_| Error::Binding)?;
    let original = model(bytes, max_rows)?;
    let relations =
        derivation::check(Source::Prepared(bytes), &original).map_err(|_| Error::Proof)?;
    let matches = Matches::new(&admitted, &relations).map_err(|_| Error::Proof)?;
    let mut workspace = Workspace::new(matches.count())?;
    workspace.derive(&admitted, &matches)?;
    let families = workspace.certificate(admitted.source_id());
    drop(workspace);
    drop(matches);
    drop(relations);
    let (candidates, clauses) = reduction(bytes, &original, &families, policy)?;
    // This entry point supports exactly four reduced candidates and two clauses
    // and refuses other shapes.
    if candidates.len() != 4 || clauses.len() != 2 {
        return Err(Error::Bound);
    }
    let mut kernel = ResidualHittingWorkspace::new(2);
    let universe = 15u64;
    let mut optimum = None;
    let mut lower_bounds = Vec::with_capacity(2);
    for budget in 0..=2 {
        if kernel
            .is_hittable(&clauses, universe, budget)
            .map_err(|_| Error::Proof)?
        {
            optimum = Some(budget);
            break;
        }
        let mut stream = Vec::with_capacity(48);
        kernel
            .write_refutation(&clauses, universe, budget, 4, &mut stream)
            .map_err(|_| Error::Proof)?
            .ok_or(Error::Proof)?;
        lower_bounds.push(stream);
    }
    let optimum = optimum.ok_or(Error::Bound)?;
    let mut available = universe;
    for bit in [1, 2, 0, 3] {
        let trial = available & !(1 << bit);
        let residual = [clauses[0] & trial, clauses[1] & trial];
        if kernel
            .is_hittable(&residual, trial, optimum)
            .map_err(|_| Error::Proof)?
        {
            available = trial;
        }
    }
    let deletions = candidates
        .iter()
        .enumerate()
        .filter(|(bit, _)| available & (1 << bit) != 0)
        .map(|(_, &id)| id)
        .collect::<Vec<_>>();
    if deletions.len() != optimum as usize {
        return Err(Error::Proof);
    }
    let repaired = model(&deleted_source(bytes, &deletions)?, max_rows)?;
    Ok(Repair {
        source_id: admitted.source_id(),
        policy: policy.clone(),
        original,
        families,
        candidates,
        clauses,
        deletions,
        lower_bounds,
        repaired,
    })
}

/// The caller supplies the expected original source and immutable policy.
/// Neither identity nor obligations are read from a producer's claimed score.
pub fn check(bytes: &[u8], policy: &Policy, repair: &Repair) -> Result<(), Error> {
    ergodis_verify::family::model_bounds(&repair.repaired)?;
    let admitted = datalog::decode_prepared(bytes).map_err(|_| Error::Binding)?;
    if repair.source_id != admitted.source_id() || repair.policy != *policy {
        return Err(Error::Binding);
    }
    let (candidates, clauses) = reduction(bytes, &repair.original, &repair.families, policy)?;
    if candidates != repair.candidates
        || clauses != repair.clauses
        || candidates.len() != 4
        || clauses.len() != 2
        || repair.deletions.len() > 2
        || repair.lower_bounds.len() != repair.deletions.len()
    {
        return Err(Error::Proof);
    }
    let mut selected = 0u64;
    for &id in &repair.deletions {
        let bit = candidates.binary_search(&id).map_err(|_| Error::Proof)?;
        selected |= 1 << bit;
    }
    if selected.count_ones() as usize != repair.deletions.len()
        || clauses.iter().any(|clause| clause & selected == 0)
    {
        return Err(Error::Proof);
    }
    for (budget, stream) in repair.lower_bounds.iter().enumerate() {
        verify_residual_hitting_refutation(&clauses, 15, budget as u32, &mut stream.as_slice())
            .map_err(|_| Error::Proof)?;
    }
    let repaired_source = deleted_source(bytes, &repair.deletions)?;
    let rows = derivation::check(Source::Prepared(&repaired_source), &repair.repaired)
        .map_err(|_| Error::Proof)?;
    let arity = admitted
        .relations()
        .get(policy.relation as usize)
        .ok_or(Error::Binding)?
        .arity;
    if arity != 2 {
        return Err(Error::Binding);
    }
    let repaired_admitted =
        datalog::decode_prepared(&repaired_source).map_err(|_| Error::Binding)?;
    let matches = Matches::new(&repaired_admitted, &rows).map_err(|_| Error::Proof)?;
    for tuple in &policy.required {
        if matches.locate(policy.relation, tuple).is_none() {
            return Err(Error::Incomplete);
        }
    }
    for tuple in &policy.forbidden {
        if matches.locate(policy.relation, tuple).is_some() {
            return Err(Error::Incomplete);
        }
    }
    Ok(())
}
