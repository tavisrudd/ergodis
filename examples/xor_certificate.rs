//! Default mode emits a replayable certificate. `--proof-free` reports UNSAT
//! as `UncertifiedUnsat`, without a refutation. SAT assignments remain checked
//! against every original clause in these modes. `--comparison` instead emits
//! an unchecked candidate without replay or JSON; its caller must independently
//! check SAT assignments and label UNSAT as uncertified. The clock starts with CNF bytes
//! in memory and stops at the dense in-memory result; replay and serialization
//! occur after it stops. `--no-clock` uses the counted diagnostic entry point;
//! timed runs use the production entry point without work instrumentation.
//! `--algebra` adds a diagnostic clock after recognition, including matrix
//! setup, elimination and back-substitution or proof recovery only.

use ergodis::sat::xor::{
    decide_parity, decide_parity_counted, decide_parity_profiled, verify_parity, ParityCertificate,
    ParityDecision, ParityLimits, ParityProofMode,
};
use ergodis_sat::cnf::Cnf;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let path = arguments.first().ok_or_else(|| {
        anyhow::anyhow!(
            "usage: xor_certificate INSTANCE.cnf [--check CERTIFICATE.json | --proof-free] [--no-clock | --algebra] | INSTANCE.cnf --comparison"
        )
    })?;
    if arguments
        .get(1)
        .is_some_and(|argument| argument == "--check")
    {
        let input = std::fs::read(path)?;
        let path = arguments
            .get(2)
            .ok_or_else(|| anyhow::anyhow!("missing certificate path"))?;
        let certificate: ParityCertificate = serde_json::from_slice(&std::fs::read(path)?)?;
        let input = Cnf::parse(&input, ParityLimits::default().input_bytes)?;
        verify_parity(&input, &certificate, ParityLimits::default())?;
        println!("verified");
        return Ok(());
    }
    if arguments
        .get(1)
        .is_some_and(|option| option == "--comparison")
    {
        anyhow::ensure!(arguments.len() == 2, "comparison accepts only an input");
        let input = std::fs::read(path)?;
        let start = Instant::now();
        let candidate = Cnf::parse(&input, ParityLimits::default().input_bytes)
            .map_err(|error| ParityLimits::default().classify_parse_error(error, input.len()))
            .and_then(|input| ergodis::sat::xor::parity_candidate(&input, ParityLimits::default()));
        let elapsed = start.elapsed().as_nanos();
        let result = match candidate {
            Ok(candidate) => candidate,
            Err(error) => ergodis::sat::candidate::Candidate::from_refusal(error)?,
        };
        result.write(std::io::stdout().lock(), elapsed)?;
        return Ok(());
    }
    let options = &arguments[1..];
    anyhow::ensure!(
        options
            .iter()
            .all(|option| matches!(option.as_str(), "--proof-free" | "--no-clock" | "--algebra"))
            && options
                .iter()
                .filter(|option| *option == "--proof-free")
                .count()
                <= 1
            && options
                .iter()
                .filter(|option| *option == "--no-clock")
                .count()
                <= 1
            && options
                .iter()
                .filter(|option| *option == "--algebra")
                .count()
                <= 1,
        "unknown or duplicate option"
    );
    let proof_free = options.iter().any(|option| option == "--proof-free");
    let mode = if proof_free {
        ParityProofMode::ProofFree
    } else {
        ParityProofMode::Certified
    };
    let clock_enabled = !options.iter().any(|option| option == "--no-clock");
    let algebra = options.iter().any(|option| option == "--algebra");
    anyhow::ensure!(
        !algebra || clock_enabled,
        "algebra diagnostic requires the clock"
    );
    let input = std::fs::read(path)?;
    let start = clock_enabled.then(Instant::now);
    let input = Cnf::parse(&input, ParityLimits::default().input_bytes)
        .map_err(|error| ParityLimits::default().classify_parse_error(error, input.len()))?;
    let (decision, work, algebra_ns) = if algebra {
        let (decision, elapsed) = decide_parity_profiled(&input, ParityLimits::default(), mode)?;
        (decision, None, elapsed.map(|elapsed| elapsed.as_nanos()))
    } else if clock_enabled {
        (
            decide_parity(&input, ParityLimits::default(), mode)?,
            None,
            None,
        )
    } else {
        let (decision, work) = decide_parity_counted(&input, ParityLimits::default(), mode)?;
        (decision, Some(work), None)
    };
    let elapsed_ns = start.map(|start| start.elapsed().as_nanos());
    // The complete result is in memory before either replay or JSON output.
    let certificate = match &decision {
        Some(ParityDecision::Certified(certificate)) => Some(certificate),
        _ => None,
    };
    if let Some(certificate) = certificate {
        verify_parity(&input, certificate, ParityLimits::default())?;
    }
    eprintln!(
        "{}",
        serde_json::json!({
            "clock": if proof_free { "in-memory-result" } else { "in-memory-certificate" },
            "proof_mode": mode, "elapsed_ns": elapsed_ns, "work": work,
            "algebra_ns": algebra_ns, "algebra_diagnostic": algebra,
            "clock_start": "CNF bytes in memory",
            "replay": certificate.is_some(),
        })
    );
    if let Some(certificate) = certificate {
        serde_json::to_writer(std::io::stdout().lock(), certificate)?;
    } else {
        // UncertifiedUnsat is explicitly tagged and contains no certificate.
        serde_json::to_writer(std::io::stdout().lock(), &decision)?;
    }
    println!();
    Ok(())
}
