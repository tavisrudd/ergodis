use ergodis::sat::coloring::{self, CliqueProof, Limits};
use ergodis::sat::StructuredSatError;
use ergodis_certificate_codec::{DenseReader, Registry};
use ergodis_sat::cnf::Cnf;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args();
    let path = arguments.nth(1).ok_or_else(|| {
        anyhow::anyhow!("usage: vlsat_clique_certificate INSTANCE.cnf [--include-input-loading|--comparison|--check FILE|--decode FILE]")
    })?;
    let option = arguments.next();
    if matches!(option.as_deref(), Some("--check" | "--decode")) {
        let artifact = arguments
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing certificate"))?;
        anyhow::ensure!(arguments.next().is_none(), "unknown or duplicate option");
        let mut inputs = [Vec::new(), Vec::new()];
        for (slot, name) in inputs.iter_mut().zip([&path, &artifact]) {
            anyhow::ensure!(
                std::fs::metadata(name)?.len() <= coloring::MAX_BYTES as u64,
                "input byte limit"
            );
            *slot = std::fs::read(name)?;
            anyhow::ensure!(slot.len() <= coloring::MAX_BYTES, "input byte limit");
        }
        let [source, bytes] = inputs;
        if option.as_deref() == Some("--check") {
            let cnf = parse(&source, coloring::MAX_BYTES)?;
            coloring::dense::check(&cnf, &bytes, Limits::default())?;
            serde_json::to_writer(
                std::io::stdout().lock(),
                &json!({"verdict":"UNSAT","source_sha256":format!("{:x}",Sha256::digest(&source)),"artifact_sha256":format!("{:x}",Sha256::digest(&bytes))}),
            )?;
        } else {
            DenseReader::new(bytes.as_slice()).decode_json(
                &Registry::new(&[coloring::dense::REGISTRATION])?,
                coloring::dense::decode_limits(),
                Some(&Sha256::digest(&source).into()),
                &mut std::io::stdout().lock(),
            )?;
        }
        return Ok(());
    }
    let include_input_loading = option.as_deref() == Some("--include-input-loading");
    let comparison = match option.as_deref() {
        None => false,
        Some("--include-input-loading") if arguments.next().is_none() => false,
        Some("--comparison") if arguments.next().is_none() => true,
        _ => anyhow::bail!("unknown or duplicate option"),
    };
    if comparison {
        let bytes = std::fs::read(&path)?;
        let start = Instant::now();
        let result = parse(&bytes, ergodis_sat::cnf::SOURCE_CAP)
            .and_then(|source| coloring::certify(&source, Limits::default()));
        let elapsed = start.elapsed().as_nanos();
        let candidate = match result {
            Ok(Some(_)) => ergodis::sat::candidate::Candidate::Unsat,
            Ok(None) => ergodis::sat::candidate::Candidate::Miss,
            Err(error) => ergodis::sat::candidate::Candidate::from_refusal(error)?,
        };
        candidate.write(std::io::stdout().lock(), elapsed)?;
        return Ok(());
    }
    let before_input = include_input_loading.then(Instant::now);
    let bytes = std::fs::read(path)?;
    let start = before_input.unwrap_or_else(Instant::now);
    let input = parse(&bytes, ergodis_sat::cnf::SOURCE_CAP)?;
    let proof = coloring::certify(&input, Limits::default())?
        .ok_or_else(|| anyhow::anyhow!("no coloring-clique obstruction found"))?;
    let certificate = match proof {
        CliqueProof::Numbered(c) => c,
        CliqueProof::Mapped {
            certificate,
            source_identity,
        } => {
            ergodis_certificate_codec::write_dense(
                &mut std::io::stdout().lock(),
                &coloring::dense::Payload {
                    source: source_identity,
                    certificate: &certificate,
                },
            )?;
            return Ok(());
        }
    };
    let elapsed_ns = start.elapsed().as_nanos();
    serde_json::to_writer(
        std::io::stdout().lock(),
        &json!({
            "status": "unsat",
            "theorem": "a clique requires pairwise-distinct colors",
            "variables": certificate.variables,
            "clauses": certificate.clauses,
            "vertices": certificate.vertices,
            "colors": certificate.colors,
            "clique_vertices": certificate.clique_vertices,
            "elapsed_ns": elapsed_ns,
        }),
    )?;
    println!();
    Ok(())
}

/// Parse with the recognizer's error texts, which name a limit in words.
fn parse(source: &[u8], input_bytes: usize) -> Result<Cnf<'_>, StructuredSatError> {
    Ok(Cnf::parse(source, input_bytes)?)
}

#[cfg(test)]
#[path = "vlsat_clique_certificate/tests.rs"]
mod tests;
