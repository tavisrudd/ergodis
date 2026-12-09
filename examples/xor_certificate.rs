//! Default mode emits a replayable certificate. `--proof-free` reports UNSAT
//! as `UncertifiedUnsat`, without a refutation. SAT assignments remain checked
//! against every original clause in these modes. `--comparison` instead emits
//! an unchecked candidate without replay or JSON; its caller must independently
//! check SAT assignments and label UNSAT as uncertified. The clock starts with CNF bytes
//! in memory and stops at the dense in-memory result; replay and serialization
//! occur after it stops. `--no-clock` uses the counted diagnostic entry point;
//! timed runs use the production entry point without work instrumentation.
//! `--include-input-loading` starts the clock before the CNF file read.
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
            "usage: xor_certificate INSTANCE.cnf [--check CERTIFICATE.json | --proof-free] [--no-clock | --algebra] [--include-input-loading] | INSTANCE.cnf --comparison"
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
    let Options {
        proof_free,
        clock_enabled,
        algebra,
        include_input_loading,
    } = Options::parse(&arguments[1..])?;
    let mode = if proof_free {
        ParityProofMode::ProofFree
    } else {
        ParityProofMode::Certified
    };
    let before_input = include_input_loading.then(Instant::now);
    let input = std::fs::read(path)?;
    let start = before_input.or_else(|| clock_enabled.then(Instant::now));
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
            "clock_start": clock_start(include_input_loading),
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

/// The timed-run options after the instance path.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    proof_free: bool,
    clock_enabled: bool,
    algebra: bool,
    include_input_loading: bool,
}

impl Options {
    fn parse(options: &[String]) -> anyhow::Result<Self> {
        const OPTIONS: [&str; 4] = [
            "--proof-free",
            "--no-clock",
            "--algebra",
            "--include-input-loading",
        ];
        let count = |name: &&str| options.iter().filter(|option| option == name).count();
        anyhow::ensure!(
            options
                .iter()
                .all(|option| OPTIONS.contains(&option.as_str()))
                && OPTIONS.iter().all(|name| count(name) <= 1),
            "unknown or duplicate option"
        );
        let given = |name: &str| options.iter().any(|option| option == name);
        let parsed = Self {
            proof_free: given("--proof-free"),
            clock_enabled: !given("--no-clock"),
            algebra: given("--algebra"),
            include_input_loading: given("--include-input-loading"),
        };
        anyhow::ensure!(
            !parsed.algebra || parsed.clock_enabled,
            "algebra diagnostic requires the clock"
        );
        anyhow::ensure!(
            !parsed.include_input_loading || parsed.clock_enabled,
            "input loading is timed only with the clock"
        );
        Ok(parsed)
    }
}

/// Where the reported interval starts.
fn clock_start(include_input_loading: bool) -> &'static str {
    if include_input_loading {
        "before CNF file read"
    } else {
        "CNF bytes in memory"
    }
}

#[cfg(test)]
#[path = "xor_certificate/tests.rs"]
mod tests;
