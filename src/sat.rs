//! Exact theorem certificates for structured CNF instances.
//!
//! - [`xor`] solves parity formulas and checks their certificates.
//! - [`pigeonhole`] refutes pigeonhole and clique formulas in any numbering.
//! - [`coloring`] refutes graph colourings whose every clause belongs to the
//!   encoding, and so does [`certify_coloring_clique_unsat`], which also
//!   needs the variables numbered vertex by vertex.
//! - [`proof`] writes certificates as proofs for a checker outside Ergodis.
//! - [`binary_phase`] and [`candidate`] hold shared parts of SAT methods.

use ergodis_sat::cnf::Cnf;
use ergodis_sat::outcome::{Dimensions, Refusal, Resource, Shape};
use thiserror::Error;

pub mod binary_phase;
pub mod candidate;
pub mod coloring;
pub mod pigeonhole;
pub mod proof;
pub mod xor;

/// Group range-bounded integer keys in place without allocating.
///
/// The end and cursor arrays must have equal lengths; every key must be smaller
/// than that length and the number of values must fit in u32. On return,
/// ends contains exclusive bucket ends. Order within a bucket is unspecified.
/// Each partition iteration places one record and advances one bucket cursor,
/// so partitioning is linear in the number of records plus buckets.
///
/// # Panics
///
/// Panics if a key is at least the bucket count. In debug builds, also panics
/// if the end and cursor arrays have different lengths.
pub fn bucket_by_key<T>(
    values: &mut [T],
    ends: &mut [u32],
    cursors: &mut [u32],
    key: impl Fn(&T) -> usize,
) {
    debug_assert_eq!(ends.len(), cursors.len());
    ends.fill(0);
    for value in values.iter() {
        ends[key(value)] += 1;
    }
    let mut start = 0;
    for (end, cursor) in ends.iter_mut().zip(cursors.iter_mut()) {
        *cursor = start;
        start += *end;
        *end = start;
    }
    for bucket in 0..ends.len() {
        while cursors[bucket] < ends[bucket] {
            let index = cursors[bucket] as usize;
            let target = key(&values[index]);
            values.swap(index, cursors[target] as usize);
            cursors[target] += 1;
        }
    }
}

#[derive(Debug, Error)]
pub enum StructuredSatError {
    #[error("malformed DIMACS CNF")]
    Format,
    /// A width refusal prints the fixed-width text; every other refusal the
    /// workspace text.
    #[error("{}", refusal_text(.0))]
    Refused(Refusal),
    #[error("the CNF is not a direct block-structured coloring encoding")]
    Encoding,
    #[error("the certificate failed independent replay")]
    Certificate,
}

impl From<ergodis_sat::outcome::ParseError> for StructuredSatError {
    fn from(error: ergodis_sat::outcome::ParseError) -> Self {
        use ergodis_sat::outcome::ParseError;
        match error {
            ParseError::Malformed { .. } => Self::Format,
            ParseError::Refused { refusal, .. } => Self::Refused(refusal),
        }
    }
}
fn refusal_text(refusal: &Refusal) -> &'static str {
    if *refusal == Refusal::NotApplicable(Shape::Width) {
        "the structured recognizer exceeded a fixed-width limit"
    } else {
        "the structured recognizer exceeded its workspace capacity"
    }
}
/// Refuse `size` above `limit` as that resource's capacity.
pub(crate) fn within(resource: Resource, size: u128, limit: u64) -> Result<(), StructuredSatError> {
    if size > u128::from(limit) {
        return Err(Refusal::capacity(resource, limit).into());
    }
    Ok(())
}
impl From<Refusal> for StructuredSatError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColoringCliqueCertificate {
    pub variables: u32,
    pub clauses: u32,
    pub vertices: u32,
    pub colors: u32,
    pub clique_vertices: Box<[u32]>,
}

struct DirectColoringGraph {
    variables: u32,
    clauses: u32,
    vertices: usize,
    colors: usize,
    words: usize,
    adjacency: Box<[u64]>,
}

/// Recognize a direct graph-coloring encoding and return any explicit clique
/// whose cardinality exceeds the available color count. The clique alone is a
/// replayable pigeonhole UNSAT certificate; the graph need not be multipartite.
pub fn certify_coloring_clique_unsat(
    input: &Cnf<'_>,
) -> Result<Option<ColoringCliqueCertificate>, StructuredSatError> {
    let graph = parse_direct_coloring(input)?;
    find_coloring_clique(&graph)
}

fn find_coloring_clique(
    graph: &DirectColoringGraph,
) -> Result<Option<ColoringCliqueCertificate>, StructuredSatError> {
    if graph.vertices <= graph.colors {
        return Ok(None);
    }

    let mut degrees = vec![0_u32; graph.vertices];
    for (vertex, degree) in degrees.iter_mut().enumerate() {
        let row = &graph.adjacency[vertex * graph.words..(vertex + 1) * graph.words];
        *degree = row.iter().map(|word| word.count_ones()).sum();
    }
    let mut order = (0..graph.vertices as u32).collect::<Vec<_>>();
    order.sort_unstable_by_key(|&vertex| (std::cmp::Reverse(degrees[vertex as usize]), vertex));

    let mut candidates = vec![0_u64; graph.words];
    let mut clique = Vec::with_capacity(graph.colors + 1);
    for &start in &order {
        clique.clear();
        clique.push(start);
        let start = start as usize;
        candidates
            .copy_from_slice(&graph.adjacency[start * graph.words..(start + 1) * graph.words]);
        for &vertex in &order {
            let vertex = vertex as usize;
            if candidates[vertex / 64] & (1_u64 << (vertex % 64)) == 0 {
                continue;
            }
            clique.push(vertex as u32);
            if clique.len() > graph.colors {
                return Ok(Some(ColoringCliqueCertificate {
                    variables: graph.variables,
                    clauses: graph.clauses,
                    vertices: graph.vertices as u32,
                    colors: graph.colors as u32,
                    clique_vertices: clique.into_boxed_slice(),
                }));
            }
            let row = &graph.adjacency[vertex * graph.words..(vertex + 1) * graph.words];
            for (candidate, adjacent) in candidates.iter_mut().zip(row) {
                *candidate &= adjacent;
            }
        }
    }
    Ok(None)
}

fn parse_direct_coloring(input: &Cnf<'_>) -> Result<DirectColoringGraph, StructuredSatError> {
    const MAX_EDGE_TABLE_BYTES: u64 = 64 << 20;
    let mut maximum_positive_clause = 0_usize;
    let Dimensions { variables, clauses } = visit_coloring_clauses(input, |clause| {
        if clause.is_empty() {
            return Err(StructuredSatError::Encoding);
        }
        if clause.iter().all(|&literal| literal > 0) {
            maximum_positive_clause = maximum_positive_clause.max(clause.len());
        } else if clause.len() != 2 || clause.iter().any(|&literal| literal >= 0) {
            return Err(StructuredSatError::Encoding);
        }
        Ok(())
    })?;
    if maximum_positive_clause == 0
        || variables == 0
        || !(variables as usize).is_multiple_of(maximum_positive_clause)
    {
        return Err(StructuredSatError::Encoding);
    }
    let colors = maximum_positive_clause;
    let vertices = variables as usize / colors;
    let words = vertices.div_ceil(64);
    let color_words = colors.div_ceil(64);
    let maximum_edges = vertices.saturating_mul(vertices.saturating_sub(1)) / 2;
    let table = Refusal::capacity(Resource::WorkspaceBytes, MAX_EDGE_TABLE_BYTES);
    let edge_color_words = maximum_edges.checked_mul(color_words).ok_or(table)?;
    if edge_color_words.saturating_mul(size_of::<u64>()) as u64 > MAX_EDGE_TABLE_BYTES {
        return Err(table.into());
    }
    let mut edge_colors = vec![0_u64; edge_color_words];
    let mut domains = vec![0_u64; vertices.saturating_mul(color_words)];
    let mut domain_seen = vec![0_u64; words];
    if color_words == 1 {
        populate_single_word_coloring(
            input,
            colors,
            vertices,
            &mut edge_colors,
            &mut domains,
            &mut domain_seen,
        )?;
    } else {
        populate_multiword_coloring(
            input,
            colors,
            vertices,
            color_words,
            &mut edge_colors,
            &mut domains,
            &mut domain_seen,
        )?;
    }
    let complete_words = vertices / 64;
    if domain_seen[..complete_words]
        .iter()
        .any(|&word| word != u64::MAX)
        || !vertices.is_multiple_of(64)
            && domain_seen[complete_words] != (1_u64 << (vertices % 64)) - 1
        || domains
            .chunks_exact(color_words)
            .any(|domain| domain.iter().all(|&word| word == 0))
    {
        return Err(StructuredSatError::Encoding);
    }

    let mut adjacency = vec![0_u64; vertices * words];
    if color_words == 1 {
        for low in 0..vertices {
            for high in low + 1..vertices {
                let seen = edge_colors[triangular_pair_index(vertices, low, high)];
                let shared_domain = domains[low] & domains[high];
                if seen & shared_domain != shared_domain {
                    continue;
                }
                adjacency[low * words + high / 64] |= 1_u64 << (high % 64);
                adjacency[high * words + low / 64] |= 1_u64 << (low % 64);
            }
        }
    } else {
        for low in 0..vertices {
            for high in low + 1..vertices {
                let edge_base = triangular_pair_index(vertices, low, high) * color_words;
                let low_domain = &domains[low * color_words..(low + 1) * color_words];
                let high_domain = &domains[high * color_words..(high + 1) * color_words];
                let mut complete = true;
                for color_word in 0..color_words {
                    let shared_domain = low_domain[color_word] & high_domain[color_word];
                    if edge_colors[edge_base + color_word] & shared_domain != shared_domain {
                        complete = false;
                        break;
                    }
                }
                if !complete {
                    continue;
                }
                adjacency[low * words + high / 64] |= 1_u64 << (high % 64);
                adjacency[high * words + low / 64] |= 1_u64 << (low % 64);
            }
        }
    }
    Ok(DirectColoringGraph {
        variables,
        clauses,
        vertices,
        colors,
        words,
        adjacency: adjacency.into_boxed_slice(),
    })
}

#[inline(always)]
fn populate_single_word_coloring(
    input: &Cnf<'_>,
    colors: usize,
    vertices: usize,
    edge_colors: &mut [u64],
    domains: &mut [u64],
    domain_seen: &mut [u64],
) -> Result<(), StructuredSatError> {
    visit_coloring_clauses(input, |clause| {
        if clause.is_empty() {
            return Err(StructuredSatError::Encoding);
        }
        if clause.iter().all(|&literal| literal > 0) {
            let first = (clause[0] as usize - 1) / colors;
            if first >= vertices || domain_seen[first / 64] & (1_u64 << (first % 64)) != 0 {
                return Err(StructuredSatError::Encoding);
            }
            for &literal in clause.iter() {
                let variable = literal as usize - 1;
                if variable / colors != first {
                    return Err(StructuredSatError::Encoding);
                }
                let bit = 1_u64 << (variable % colors);
                if domains[first] & bit != 0 {
                    return Err(StructuredSatError::Encoding);
                }
                domains[first] |= bit;
            }
            domain_seen[first / 64] |= 1_u64 << (first % 64);
            return Ok(());
        }
        let left = (-clause[0] - 1) as usize;
        let right = (-clause[1] - 1) as usize;
        let (left_vertex, left_color) = (left / colors, left % colors);
        let (right_vertex, right_color) = (right / colors, right % colors);
        if left_vertex >= vertices
            || right_vertex >= vertices
            || left_vertex == right_vertex
            || left_color != right_color
        {
            return Err(StructuredSatError::Encoding);
        }
        let (low, high) = if left_vertex < right_vertex {
            (left_vertex, right_vertex)
        } else {
            (right_vertex, left_vertex)
        };
        let colors_seen = &mut edge_colors[triangular_pair_index(vertices, low, high)];
        let bit = 1_u64 << left_color;
        if *colors_seen & bit != 0 {
            return Err(StructuredSatError::Encoding);
        }
        *colors_seen |= bit;
        Ok(())
    })?;
    Ok(())
}

#[inline(never)]
fn populate_multiword_coloring(
    input: &Cnf<'_>,
    colors: usize,
    vertices: usize,
    color_words: usize,
    edge_colors: &mut [u64],
    domains: &mut [u64],
    domain_seen: &mut [u64],
) -> Result<(), StructuredSatError> {
    visit_coloring_clauses(input, |clause| {
        if clause.is_empty() {
            return Err(StructuredSatError::Encoding);
        }
        if clause.iter().all(|&literal| literal > 0) {
            let first = (clause[0] as usize - 1) / colors;
            if first >= vertices || domain_seen[first / 64] & (1_u64 << (first % 64)) != 0 {
                return Err(StructuredSatError::Encoding);
            }
            for &literal in clause.iter() {
                let variable = literal as usize - 1;
                if variable / colors != first {
                    return Err(StructuredSatError::Encoding);
                }
                let color = variable % colors;
                let domain_word = &mut domains[first * color_words + color / 64];
                let bit = 1_u64 << (color % 64);
                if *domain_word & bit != 0 {
                    return Err(StructuredSatError::Encoding);
                }
                *domain_word |= bit;
            }
            domain_seen[first / 64] |= 1_u64 << (first % 64);
            return Ok(());
        }
        let left = (-clause[0] - 1) as usize;
        let right = (-clause[1] - 1) as usize;
        let (left_vertex, left_color) = (left / colors, left % colors);
        let (right_vertex, right_color) = (right / colors, right % colors);
        if left_vertex >= vertices
            || right_vertex >= vertices
            || left_vertex == right_vertex
            || left_color != right_color
        {
            return Err(StructuredSatError::Encoding);
        }
        let (low, high) = if left_vertex < right_vertex {
            (left_vertex, right_vertex)
        } else {
            (right_vertex, left_vertex)
        };
        let colors_seen = &mut edge_colors
            [triangular_pair_index(vertices, low, high) * color_words + left_color / 64];
        let bit = 1_u64 << (left_color % 64);
        if *colors_seen & bit != 0 {
            return Err(StructuredSatError::Encoding);
        }
        *colors_seen |= bit;
        Ok(())
    })?;
    Ok(())
}

#[inline(always)]
fn triangular_pair_index(vertices: usize, low: usize, high: usize) -> usize {
    debug_assert!(low < high && high < vertices);
    low * (2 * vertices - low - 1) / 2 + high - low - 1
}

fn visit_coloring_clauses(
    input: &Cnf<'_>,
    mut consume: impl FnMut(&[i32]) -> Result<(), StructuredSatError>,
) -> Result<Dimensions, StructuredSatError> {
    if input.stats().shortened != 0 {
        return Err(StructuredSatError::Encoding);
    }
    for clause in input.view().clauses() {
        match clause {
            Some(literals) if !literals.is_empty() => consume(literals)?,
            _ => return Err(StructuredSatError::Encoding),
        }
    }
    Ok(input.dimensions())
}

#[cfg(test)]
mod tests;
