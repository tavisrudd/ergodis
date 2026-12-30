//! `ergodis sat`: read a formula in DIMACS CNF, solve it when it is a parity formula or has a
//! pigeonhole or clique contradiction, and write a proof of the answer.

use super::{complain, read_reported, standard_output, stop, unwritten, ErrorFormat};
use anyhow::{Context, Result};
use ergodis::sat::proof::{write_clique, write_parity};
use ergodis::sat::xor::{
    certify_parity, verify_parity, ParityCertificate, ParityLimits, ParityWitness,
};
use ergodis::sat::{coloring, pigeonhole, StructuredSatError};
use ergodis_report::{Diagnostic, Kind, Report};
use ergodis_sat::cnf::{Cnf, MAX_CLAUSE_WIDTH};
use ergodis_sat::outcome::{Dimensions, ParseError, Refusal, Resource, Shape};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// The longest `v` line, in characters.
const LINE_WIDTH: usize = 78;

const UNREADABLE_BY_CHECKER: &str = "warning: the checker CakePB cannot read this formula, because it needs each clause on a line of its own; https://github.com/tavisrudd/ergodis/blob/main/docs/sat-proofs.md shows how to rewrite it";

/// The first bytes of a compressed file, and the program that made it.
const COMPRESSED: [(&[u8], &str); 2] = [(b"\x1f\x8b", "gzip"), (b"\xfd7zXZ\x00", "xz")];

/// What is known about a well-formed formula.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    /// One literal for each variable, in order.
    Satisfiable(Vec<i32>),
    Unsatisfiable,
    /// Not decided, for this reason.
    Unknown(String),
}

/// Why an answer is right.
enum Certificate {
    Parity(ParityCertificate),
    Clique(pigeonhole::Certificate),
}

impl Certificate {
    fn verify(&self, formula: &Cnf<'_>, limits: ParityLimits) -> Result<(), StructuredSatError> {
        match self {
            Self::Parity(certificate) => verify_parity(formula, certificate, limits),
            Self::Clique(certificate) => pigeonhole::verify(formula, certificate),
        }
    }

    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Parity(certificate) => write_parity(certificate, out),
            Self::Clique(certificate) => write_clique(certificate, out),
        }
    }
}

/// What proposes an answer, or says why there is none; only [`Certificate::verify`] decides whether
/// it is printed.
type Producer =
    fn(&Cnf<'_>, ParityLimits) -> Result<Result<Certificate, String>, StructuredSatError>;

/// Try the parity method, and then the search for a pigeonhole or clique contradiction, which has
/// limits of its own.
fn certify(
    formula: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<Result<Certificate, String>, StructuredSatError> {
    let parity = match attempt(certify_parity(formula, limits))? {
        Ok(certificate) => return Ok(Ok(Certificate::Parity(certificate))),
        Err(refusal) => refusal,
    };
    let limits = coloring::Limits {
        source_bytes: limits.input_bytes,
        workspace_bytes: limits.workspace_bytes,
        ..Default::default()
    };
    let search = attempt(pigeonhole::certify(formula, limits))?;
    Ok(search.map(Certificate::Clique).map_err(|search| {
        let (parity, search) = (parity_reason(parity), search_reason(search));
        format!("{parity}, and {search}")
    }))
}

/// A method's certificate, or the limit that stopped it, if one did.
fn attempt<T>(
    result: Result<Option<T>, StructuredSatError>,
) -> Result<Result<T, Option<Refusal>>, StructuredSatError> {
    match result {
        Ok(certificate) => Ok(certificate.ok_or(None)),
        Err(StructuredSatError::Refused(refusal)) => Ok(Err(Some(refusal))),
        Err(error) => Err(error),
    }
}

/// Answer the formula at `path`, or on standard input for `-`, and write a proof of the answer to
/// the new file `proof`.
pub(crate) fn run(path: &Path, proof: Option<&Path>, format: ErrorFormat) -> Result<()> {
    run_with(certify, path, proof, format)
}

fn run_with(
    produce: Producer,
    path: &Path,
    proof: Option<&Path>,
    format: ErrorFormat,
) -> Result<()> {
    let name = match path == Path::new("-") {
        true => "standard input".to_owned(),
        false => path.display().to_string(),
    };
    let answer = proof
        .map_or(Ok(()), check_proof_path)
        .and_then(|()| read_reported(path))
        .and_then(|input| solve(produce, &input, &name, proof));
    let answer = match answer {
        Ok(answer) => answer,
        Err(report) => return stop(report, &[], format),
    };
    let mut out = standard_output::buffered();
    let written = answer.write(&mut out).and_then(|()| out.flush());
    if let Err(error) = written.context("failed to write the output") {
        return stop(unwritten(&error), &[], format);
    }
    if let Answer::Unknown(reason) = answer {
        let no_proof = proof.map_or("", |_| "; no proof was written");
        complain(&format!(
            "unknown: {reason}; use a general SAT solver such as Kissat or CaDiCaL{no_proof}"
        ));
    }
    // The exit status is 0 for all three answers; the `s` line tells them apart.
    Ok(())
}

/// Refuse a proof file that would lose something: one that exists, such as the formula itself, or
/// standard output, which carries the answer.
fn check_proof_path(path: &Path) -> Result<(), Report> {
    let refuse = |message| Diagnostic::new(Kind::Input, "unwritable-output", message);
    if path == Path::new("-") {
        let message =
            "--proof needs the name of a file, because standard output carries the answer";
        return Err(refuse(message.to_owned()).into());
    }
    if path.symlink_metadata().is_ok() {
        let message = format!("the proof file {} exists already", path.display());
        let help = "give the proof another name, or remove the file if you do not need it";
        return Err(refuse(message).help(help).into());
    }
    Ok(())
}

/// Write a checked certificate to the new file `path`, or leave no file.
fn write_proof(certificate: &Certificate, path: &Path) -> Result<(), Report> {
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|file| {
            let mut out = BufWriter::with_capacity(1 << 16, file);
            let written = certificate.write(&mut out).and_then(|()| out.flush());
            // Close the file without another attempt to write the rest.
            drop(out.into_parts());
            written.inspect_err(|_| {
                let _ = std::fs::remove_file(path);
            })
        });
    written
        .with_context(|| format!("failed to write the proof {}", path.display()))
        .map_err(|error| unwritten(&error))
}

/// Whether CakePB can read a well-formed formula: each clause has a line of its own, and a comment
/// starts with the word `c`. A form feed is no space to CakePB.
fn checker_reads(input: &[u8]) -> bool {
    const FORM_FEED: u8 = 0x0c;
    input.split(|&byte| byte == b'\n').all(|line| {
        let words = line.split(|&byte| byte != FORM_FEED && byte.is_ascii_whitespace());
        let mut words = words.filter(|word| !word.is_empty()).peekable();
        let ends = |word: &[u8]| word.iter().all(|byte| b"+-0".contains(byte));
        match words.peek().copied() {
            None | Some(b"c") => true,
            _ if line.contains(&FORM_FEED) => false,
            Some(b"p") => true,
            _ => words.any(ends) && words.next().is_none(),
        }
    })
}

/// Solve the formula that `name` holds, check the answer against its clauses, and write its proof.
fn solve(
    produce: Producer,
    input: &[u8],
    name: &str,
    proof: Option<&Path>,
) -> Result<Answer, Report> {
    let limits = ParityLimits::default();
    // Before the size limit, which a compressed file can pass too.
    if let Some((_, program)) = COMPRESSED
        .iter()
        .find(|(start, _)| input.starts_with(start))
    {
        let help = format!("decompress it first, as in `{program} -dc FILE | ergodis sat`");
        let message = format!("{name} is compressed with {program}");
        return Err(not_dimacs(message).help(help).into());
    }
    let formula = match Cnf::parse(input, limits.input_bytes) {
        Ok(formula) => formula,
        Err(ParseError::Refused { refusal, .. }) => return Ok(Answer::Unknown(reason(refusal))),
        Err(ParseError::Malformed { dimensions }) => {
            let mistake = percent_line(input, name);
            return Err(mistake.unwrap_or_else(|| malformed(name, dimensions)));
        }
    };
    let certificate = match produce(&formula, limits).map_err(Report::rejected)? {
        Ok(certificate) => certificate,
        Err(reason) => return Ok(Answer::Unknown(reason)),
    };
    match certificate.verify(&formula, limits) {
        Ok(()) => {}
        Err(StructuredSatError::Refused(refusal)) => return Ok(Answer::Unknown(reason(refusal))),
        Err(error) => return Err(Report::rejected(error)),
    }
    if let Some(path) = proof {
        write_proof(&certificate, path)?;
        if !checker_reads(input) {
            complain(UNREADABLE_BY_CHECKER);
        }
    }
    let Certificate::Parity(ParityCertificate {
        variables,
        witness: ParityWitness::Sat { assignment },
        ..
    }) = certificate
    else {
        return Ok(Answer::Unsatisfiable);
    };
    let value = |id: i32| assignment[id as usize / 64] >> (id % 64) & 1 == 1;
    let literals = (0..variables as i32).map(|id| if value(id) { id + 1 } else { -id - 1 });
    Ok(Answer::Satisfiable(literals.collect()))
}

/// Why the parity method did not decide a formula.
fn parity_reason(refusal: Option<Refusal>) -> String {
    match refusal {
        Some(Refusal::Capacity { resource, limit }) => match resource {
            Resource::Variables => format!(
                "the formula has more than {limit} variables, the most for a parity formula"
            ),
            Resource::References => format!(
                "the formula has more than {limit} parity constraints, the most for a parity formula"
            ),
            Resource::WorkspaceBytes => format!(
                "solving the formula as a parity formula takes more than {limit} bytes of memory"
            ),
            _ => format!("the parity method passes a limit ({resource:?} {limit})"),
        },
        _ => "the formula has clauses that are not part of a parity constraint".to_owned(),
    }
}

/// Why the search for a pigeonhole or clique contradiction did not decide it.
fn search_reason(refusal: Option<Refusal>) -> String {
    let search = "the search for a pigeonhole or clique contradiction";
    match refusal {
        None => "`sat` found no pigeonhole or clique contradiction in it".to_owned(),
        Some(Refusal::Capacity {
            resource: Resource::WorkspaceBytes,
            limit,
        }) => format!("{search} takes more than {limit} bytes of memory"),
        Some(_) => format!("{search} reached its limit"),
    }
}

/// Why a formula was not read, or its answer not checked.
fn reason(refusal: Refusal) -> String {
    match refusal {
        Refusal::NotApplicable(Shape::Width) => {
            format!("a clause has more than {MAX_CLAUSE_WIDTH} literals, the most that `sat` reads")
        }
        Refusal::Capacity {
            resource: Resource::InputBytes,
            limit,
        } => format!("the formula takes more than {limit} bytes"),
        Refusal::Capacity {
            resource: Resource::WorkspaceBytes,
            limit,
        } => format!("solving the formula takes more than {limit} bytes of memory"),
        _ => format!("the formula passes a limit of `sat` ({refusal})"),
    }
}

fn not_dimacs(message: String) -> Diagnostic {
    Diagnostic::new(Kind::Input, "not-dimacs", message)
}

/// The report of a formula that would be well formed without a line `%` and what follows, with
/// which the files of the old SATLIB collection end.
fn percent_line(input: &[u8], name: &str) -> Option<Report> {
    let mut start = 0;
    let line = input
        .split_inclusive(|&byte| byte == b'\n')
        .position(|line| {
            let found = line.trim_ascii() == b"%";
            start += if found { 0 } else { line.len() };
            found
        })?;
    if matches!(
        Cnf::parse(&input[..start], start),
        Err(ParseError::Malformed { .. })
    ) {
        return None;
    }
    let line = line + 1;
    let message = format!("line {line} of {name} is `%`, which is not part of DIMACS CNF");
    let help = "the file can be used without that line and everything after it";
    Some(not_dimacs(message).help(help).into())
}

/// The report of a formula that is not DIMACS CNF; `dimensions` are its header's, when it has one.
fn malformed(name: &str, dimensions: Option<Dimensions>) -> Report {
    let Some(Dimensions { variables, clauses }) = dimensions else {
        return not_dimacs(format!("{name} is not a DIMACS CNF formula"))
            .expected("a line `p cnf VARIABLES CLAUSES` before the first clause")
            .into();
    };
    let clause = match variables {
        0 => "a single 0".to_owned(),
        _ => format!("a list of numbers from -{variables} to {variables} that ends in 0"),
    };
    not_dimacs(format!(
        "{name} has a mistake in its clauses, or their number differs from its header `p cnf {variables} {clauses}`"
    ))
    .expected(match clauses {
        0 => "no clauses".to_owned(),
        1 => format!("1 clause, {clause}"),
        _ => format!("{clauses} clauses, each {clause}"),
    })
    .into()
}

impl Answer {
    /// Write the `s` line and, for a satisfiable formula, the `v` lines.
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        let literals = match self {
            Self::Satisfiable(literals) => literals,
            Self::Unsatisfiable => return writeln!(out, "s UNSATISFIABLE"),
            Self::Unknown(_) => return writeln!(out, "s UNKNOWN"),
        };
        writeln!(out, "s SATISFIABLE")?;
        let mut line = "v".to_owned();
        for literal in literals.iter().chain(&[0]) {
            let literal = literal.to_string();
            if line.len() + 1 + literal.len() > LINE_WIDTH {
                writeln!(out, "{line}")?;
                line.truncate(1);
            }
            line.push(' ');
            line.push_str(&literal);
        }
        writeln!(out, "{line}")
    }
}

#[cfg(test)]
#[path = "sat_input/tests.rs"]
mod tests;
