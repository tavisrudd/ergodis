//! Optional cold adapter from graph-automorphism proposals to verified CSS actions.

use super::css_io::{blake3_file, dense_matrix, write_create_new};
use anyhow::{bail, Context, Result};
use ergodis::{
    compile_permutation_orbits, verify_css_anchor_transversal, ExplicitPermutationAction, Matrix,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROPOSAL_SCHEMA: &str = "ergodis-css-automorphism-proposal-v1";
const MAX_BACKEND_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PROPOSAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PROPOSAL_GENERATORS: usize = 4096;

#[derive(Debug, clap::Args)]
#[command(about = "Admit optional CSS automorphism proposals through exact Ergodis checks")]
pub(super) struct Args {
    #[arg(long)]
    input: PathBuf,
    /// Create an upgraded Ergodis input; existing files are never overwritten.
    #[arg(long)]
    output: PathBuf,
    /// Read a backend-neutral proposal instead of invoking nauty.
    #[arg(long)]
    proposal_in: Option<PathBuf>,
    /// Retain the bounded backend-neutral proposal before admission.
    #[arg(long)]
    proposal_out: Option<PathBuf>,
    /// Optional nauty `dreadnaut` executable used only when no proposal is supplied.
    #[arg(long, default_value = "dreadnaut")]
    nauty: PathBuf,
}

#[derive(Debug, Deserialize)]
struct SparseProblem {
    coordinate_count: u16,
    physical_checks: Vec<Vec<u16>>,
    logical_observations: Vec<Vec<u16>>,
    #[serde(default)]
    coordinate_generators: Vec<Vec<u16>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AutomorphismProposal {
    schema: String,
    backend: String,
    input_blake3: String,
    coordinate_count: u16,
    physical_vertices: usize,
    generators: Vec<Vec<u16>>,
}

#[derive(Debug, Serialize)]
struct AdmissionRecord {
    schema: &'static str,
    backend: String,
    proposed_generators: usize,
    admitted_new_generators: usize,
    retained_generators: usize,
    coordinate_orbits: usize,
    verifier: &'static str,
}

fn write_dreadnaut_problem(
    mut writer: impl Write,
    physical: &[Vec<u16>],
    coordinates: usize,
) -> Result<()> {
    let checks = physical.len();
    if checks == 0 || coordinates == 0 {
        bail!("nauty proposal requires nonempty check and coordinate partitions");
    }
    let vertices = checks
        .checked_add(coordinates)
        .context("Tanner graph vertex count overflow")?;
    writeln!(writer, "As n={vertices} g")?;
    for (check, row) in physical.iter().enumerate() {
        write!(writer, "{check}:")?;
        for &coordinate in row {
            let coordinate = usize::from(coordinate);
            if coordinate >= coordinates {
                bail!("physical coordinate {coordinate} is out of range");
            }
            write!(writer, " {}", checks + coordinate)?;
        }
        writeln!(writer, ";")?;
    }
    writeln!(writer, ".")?;
    writeln!(writer, "f=[0:{}|{}:{}]", checks - 1, checks, vertices - 1)?;
    writeln!(writer, "+a +p")?;
    writeln!(writer, "x")?;
    writeln!(writer, "q")?;
    writer.flush()?;
    Ok(())
}

fn parse_dreadnaut_generators(output: &[u8], vertices: usize) -> Result<Vec<Vec<usize>>> {
    let text = std::str::from_utf8(output).context("nauty output is not UTF-8")?;
    let mut generators = Vec::new();
    let mut current = Vec::with_capacity(vertices);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("level ") {
            if !current.is_empty() {
                bail!(
                    "nauty generator has {} images, expected {vertices}",
                    current.len()
                );
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        let parsed = trimmed
            .split_ascii_whitespace()
            .map(str::parse::<usize>)
            .collect::<std::result::Result<Vec<_>, _>>();
        if let Ok(images) = parsed {
            for image in images {
                current.push(image);
                if current.len() == vertices {
                    generators.push(std::mem::take(&mut current));
                    if generators.len() > MAX_PROPOSAL_GENERATORS {
                        bail!("nauty returned too many generators");
                    }
                    current.reserve(vertices);
                }
            }
        } else if !current.is_empty() {
            bail!("unexpected text inside a wrapped nauty generator");
        }
    }
    if !current.is_empty() {
        bail!("unterminated nauty generator");
    }
    Ok(generators)
}

fn coordinate_generators(
    full_generators: Vec<Vec<usize>>,
    checks: usize,
    coordinates: usize,
) -> Result<Vec<Vec<u16>>> {
    let vertices = checks + coordinates;
    let mut output = Vec::with_capacity(full_generators.len());
    for (generator_index, generator) in full_generators.into_iter().enumerate() {
        if generator.len() != vertices {
            bail!("generator {generator_index} has the wrong vertex count");
        }
        if generator[..checks].iter().any(|&image| image >= checks)
            || generator[checks..]
                .iter()
                .any(|&image| image < checks || image >= vertices)
        {
            bail!("generator {generator_index} crosses the Tanner colour partition");
        }
        let mut images = Vec::with_capacity(coordinates);
        for &image in &generator[checks..] {
            images.push(u16::try_from(image - checks).context("coordinate image exceeds u16")?);
        }
        output.push(images);
    }
    Ok(output)
}

fn propose_with_nauty(
    problem: &SparseProblem,
    input_blake3: &str,
    executable: &Path,
) -> Result<AutomorphismProposal> {
    let coordinates = usize::from(problem.coordinate_count);
    let checks = problem.physical_checks.len();
    let vertices = checks
        .checked_add(coordinates)
        .context("Tanner graph vertex count overflow")?;
    let mut child = Command::new(executable)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("launching optional backend {}", executable.display()))?;
    {
        let stdin = child.stdin.take().context("opening nauty stdin")?;
        write_dreadnaut_problem(BufWriter::new(stdin), &problem.physical_checks, coordinates)?;
    }
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("opening nauty stdout")?
        .take(MAX_BACKEND_OUTPUT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BACKEND_OUTPUT_BYTES {
        child.kill().ok();
        child.wait().ok();
        bail!("nauty output exceeds the byte limit");
    }
    let status = child.wait()?;
    if !status.success() {
        bail!("nauty exited with {status}");
    }
    let full = parse_dreadnaut_generators(&bytes, vertices)?;
    Ok(AutomorphismProposal {
        schema: PROPOSAL_SCHEMA.to_owned(),
        backend: "nauty-dreadnaut-full-tanner-v1".to_owned(),
        input_blake3: input_blake3.to_owned(),
        coordinate_count: problem.coordinate_count,
        physical_vertices: checks,
        generators: coordinate_generators(full, checks, coordinates)?,
    })
}

fn read_proposal(path: &Path) -> Result<AutomorphismProposal> {
    let file = File::open(path).with_context(|| format!("opening proposal {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_PROPOSAL_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PROPOSAL_BYTES {
        bail!("automorphism proposal exceeds the byte limit");
    }
    serde_json::from_slice(&bytes).context("parsing automorphism proposal")
}

fn flattened(generators: &[Vec<u16>], coordinates: usize) -> Result<Vec<u32>> {
    let total = generators
        .len()
        .checked_mul(coordinates)
        .context("generator image count overflow")?;
    if generators.len() > MAX_PROPOSAL_GENERATORS
        || total > MAX_PROPOSAL_GENERATORS.saturating_mul(u16::MAX as usize)
    {
        bail!("automorphism proposal exceeds the generator limit");
    }
    let mut images = Vec::with_capacity(total);
    for (index, generator) in generators.iter().enumerate() {
        if generator.len() != coordinates {
            bail!("coordinate generator {index} has the wrong length");
        }
        images.extend(generator.iter().map(|&image| u32::from(image)));
    }
    Ok(images)
}

fn anchors_for(generators: &[Vec<u16>], coordinates: usize) -> Result<Vec<u16>> {
    let action = ExplicitPermutationAction::new(coordinates, flattened(generators, coordinates)?)?;
    let partition = compile_permutation_orbits(&action)?;
    partition
        .representatives()
        .iter()
        .map(|&representative| u16::try_from(representative).context("anchor exceeds u16"))
        .collect()
}

fn admissible_generator(physical: &Matrix, logical: &Matrix, generator: &[u16]) -> Result<bool> {
    let singleton = vec![generator.to_vec()];
    let anchors = anchors_for(&singleton, physical.cols())?;
    Ok(verify_css_anchor_transversal(
        physical,
        logical,
        flattened(&singleton, physical.cols())?,
        &anchors,
    )
    .is_ok())
}

pub(super) fn run(args: Args) -> Result<()> {
    let input_blake3 = blake3_file(&args.input)?;
    let problem: SparseProblem = serde_json::from_reader(BufReader::new(
        File::open(&args.input).with_context(|| format!("opening {}", args.input.display()))?,
    ))
    .context("parsing sparse CSS problem")?;
    let mut document: Value = serde_json::from_reader(BufReader::new(File::open(&args.input)?))
        .context("parsing preserved CSS input")?;
    let coordinates = usize::from(problem.coordinate_count);
    let physical = dense_matrix(&problem.physical_checks, coordinates)?;
    let logical = dense_matrix(&problem.logical_observations, coordinates)?;

    let proposal = if let Some(path) = &args.proposal_in {
        read_proposal(path)?
    } else {
        propose_with_nauty(&problem, &input_blake3, &args.nauty)?
    };
    if proposal.schema != PROPOSAL_SCHEMA
        || proposal.input_blake3 != input_blake3
        || proposal.coordinate_count != problem.coordinate_count
        || proposal.physical_vertices != problem.physical_checks.len()
        || proposal.backend.len() > 256
    {
        bail!("automorphism proposal is incompatible with the CSS input");
    }
    if let Some(path) = &args.proposal_out {
        write_create_new(path, &proposal)?;
    }

    let mut retained = problem.coordinate_generators;
    let existing = retained.len();
    let mut anchors = anchors_for(&retained, coordinates)?;
    for generator in &proposal.generators {
        if retained.contains(generator) || !admissible_generator(&physical, &logical, generator)? {
            continue;
        }
        retained.push(generator.clone());
        let next_anchors = anchors_for(&retained, coordinates)?;
        if next_anchors.len() < anchors.len() {
            anchors = next_anchors;
        } else {
            retained.pop();
        }
    }
    verify_css_anchor_transversal(
        &physical,
        &logical,
        flattened(&retained, coordinates)?,
        &anchors,
    )
    .context("admitting combined automorphism proposal")?;

    let object = document
        .as_object_mut()
        .context("CSS input must be a JSON object")?;
    object.insert("anchors".to_owned(), serde_json::to_value(&anchors)?);
    object.insert(
        "coordinate_generators".to_owned(),
        serde_json::to_value(&retained)?,
    );
    object.insert(
        "automorphism_admission".to_owned(),
        serde_json::to_value(AdmissionRecord {
            schema: "ergodis-css-automorphism-admission-v1",
            backend: proposal.backend,
            proposed_generators: proposal.generators.len(),
            admitted_new_generators: retained.len() - existing,
            retained_generators: retained.len(),
            coordinate_orbits: anchors.len(),
            verifier: "exact-physical-and-observable-row-spaces",
        })?,
    );
    write_create_new(&args.output, &document)
}

#[cfg(test)]
#[path = "css_automorphism_adapter/tests.rs"]
mod tests;
