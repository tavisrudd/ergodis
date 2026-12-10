//! Signed source maps and bounded clique recovery beyond numbered encodings.
use super::{within, ColoringCliqueCertificate, DirectColoringGraph, StructuredSatError};
use ergodis_sat::cnf::{ClauseView, Cnf};
use ergodis_sat::outcome::{Dimensions, Refusal, Resource, Shape};

pub mod dense;
mod layout;
mod recovery;
mod search;

pub const FORMAT: &str = "coloring-clique-map.le.v1";
pub const MAX_BYTES: usize = 64 << 20;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub source_bytes: usize,
    pub workspace_bytes: usize,
    pub work: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: MAX_BYTES,
            workspace_bytes: 128 << 20,
            work: 1 << 27,
        }
    }
}
impl Limits {
    /// Refuse a stage needing `work` and `bytes` after `spent` work and bytes:
    /// the caller's limits bind the total, the default ceilings each stage.
    fn admit(self, work: u128, bytes: u128, spent: [u64; 2]) -> Result<(), StructuredSatError> {
        let total = work.saturating_add(spent[0].into());
        within(Resource::Work, total, self.work)?;
        within(Resource::Work, work, 1 << 27)?;
        let total = bytes.saturating_add(spent[1].into());
        within(Resource::WorkspaceBytes, total, self.workspace_bytes as u64)?;
        within(Resource::WorkspaceBytes, bytes, 128 << 20)
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Atom {
    pub selected_literal: i32,
    pub vertex: u32,
    pub color: u32,
}
const _: () = assert!(size_of::<Atom>() == 12 && align_of::<Atom>() == 4);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub variables: u32,
    pub clauses: u32,
    pub colors: u32,
    pub domains: Vec<u32>,
    pub atoms: Vec<Atom>,
    pub clique: Vec<u32>,
}
#[derive(Debug)]
pub enum CliqueProof {
    Numbered(ColoringCliqueCertificate),
    Mapped {
        certificate: Certificate,
        source_identity: [u8; 32],
    },
}

/// Preserve numbered hits; complete selector misses or recover a signed source map.
pub fn certify(input: &Cnf<'_>, limits: Limits) -> Result<Option<CliqueProof>, StructuredSatError> {
    match super::parse_direct_coloring(input) {
        Ok(graph) => {
            if let Some(c) = super::find_coloring_clique(&graph)? {
                return Ok(Some(CliqueProof::Numbered(c)));
            }
            let spent = [0, graph.adjacency.len() as u64 * 8];
            let mut search = search::Exact::new(&graph, limits, spent)?;
            return Ok(search.run(&graph).then(|| {
                CliqueProof::Numbered(ColoringCliqueCertificate {
                    variables: graph.variables,
                    clauses: graph.clauses,
                    vertices: graph.vertices as u32,
                    colors: graph.colors as u32,
                    clique_vertices: search.clique().into(),
                })
            }));
        }
        Err(StructuredSatError::Encoding) => {}
        Err(error) => return Err(error),
    }
    recover(input, limits).map(|proof| {
        proof.map(|certificate| CliqueProof::Mapped {
            certificate,
            source_identity: *input.source().identity(),
        })
    })
}

/// Recover a fresh signed map; all source clauses must belong to the admitted layout.
pub fn recover(input: &Cnf<'_>, limits: Limits) -> Result<Option<Certificate>, StructuredSatError> {
    let source = Source::read(input, limits)?;
    let mut phases = recovery::Phases::new(&source);
    phases.run(&source)?;
    let mut certificate = phases.certificate(&source)?;
    drop(phases);
    let mut layout = layout::Layout::new(&source, &certificate, limits)?;
    layout.run::<false>(&source, &certificate)?;
    for atom in &mut certificate.atoms {
        atom.color = layout.colors[atom.selected_literal.unsigned_abs() as usize];
    }
    if let Some(c) = super::find_coloring_clique(&layout.graph)? {
        certificate.clique = c.clique_vertices.into();
    } else {
        let spent = [layout.work, layout.workspace as u64];
        let mut search = search::Exact::new(&layout.graph, limits, spent)?;
        if !search.run(&layout.graph) {
            return Ok(None);
        }
        certificate.clique = search.clique().into();
    }
    Ok(Some(certificate))
}

/// Check a supplied map directly against its original source, without role discovery.
pub fn verify(
    input: &Cnf<'_>,
    certificate: &Certificate,
    limits: Limits,
) -> Result<(), StructuredSatError> {
    let source = Source::read(input, limits)?;
    let mut layout = layout::Layout::new(&source, certificate, limits)?;
    layout.run::<true>(&source, certificate)?;
    let clique = &certificate.clique;
    if clique.len() <= layout.graph.colors || clique.len() > layout.graph.vertices {
        return Err(StructuredSatError::Certificate);
    }
    for (i, &left) in clique.iter().enumerate() {
        if left as usize >= layout.graph.vertices {
            return Err(StructuredSatError::Certificate);
        }
        for &right in &clique[..i] {
            if right == left
                || layout.graph.adjacency[left as usize * layout.graph.words + right as usize / 64]
                    >> (right % 64)
                    & 1
                    == 0
            {
                return Err(StructuredSatError::Certificate);
            }
        }
    }
    Ok(())
}

struct Source<'a> {
    cnf: &'a Cnf<'a>,
    rows: ClauseView<'a>,
    variables: u32,
    clauses: u32,
    binary: usize,
    work: u64,
}
impl<'a> Source<'a> {
    fn read(input: &'a Cnf<'a>, limits: Limits) -> Result<Self, StructuredSatError> {
        let input_len = input.source().bytes().len();
        let source_bytes = limits.source_bytes.min(MAX_BYTES) as u64;
        within(Resource::InputBytes, input_len as u128, source_bytes)?;
        let Dimensions { variables, clauses } = input.dimensions();
        let stats = input.stats();
        let n = variables as u64 + 1;
        let literals = stats.raw_literals;
        let binary = stats.raw_widths[2] as usize;
        let work = (input_len as u64)
            .saturating_mul(4)
            .saturating_add(stats.raw_width_square_sum.saturating_mul(4))
            .saturating_add(literals.saturating_mul(128))
            .saturating_add((clauses as u64).saturating_mul(32))
            .saturating_add(n.saturating_mul(128))
            .saturating_add(
                (binary as u64).saturating_mul(8 * (usize::BITS - binary.leading_zeros()) as u64),
            );
        let bytes = n
            .saturating_mul(96)
            .saturating_add(literals.saturating_mul(24))
            .saturating_add((clauses as u64 + 1).saturating_mul(24));
        // Every clause that is not binary is a domain, and domains own disjoint
        // variables, so their literals cannot outnumber the variables. Shape
        // refusals precede the capacity checks, which depend on input size.
        if stats.tautologies != 0
            || stats.shortened != 0
            || stats.normalized_widths[0] != 0
            || literals.saturating_sub(2 * binary as u64) > variables as u64
        {
            return Err(StructuredSatError::Encoding);
        }
        // No caller limit applies; a refusal rather than Encoding keeps the
        // classification the unit capacity error had.
        if variables == 0 {
            return Err(Refusal::NotApplicable(Shape::Encoding).into());
        }
        // More than i32::MAX variables or u32::MAX literals exceed both ceilings.
        limits.admit(work.into(), bytes.into(), [0; 2])?;
        Ok(Self {
            cnf: input,
            rows: input.view(),
            variables,
            clauses,
            binary,
            work,
        })
    }
    #[inline(always)]
    fn row(&self, ordinal: usize) -> &'a [i32] {
        self.rows.clause(ordinal)
    }
    fn n(&self) -> usize {
        self.variables as usize + 1
    }
}

#[cfg(test)]
mod tests;
