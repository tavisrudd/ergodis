//! Default mode emits a replayable certificate; a SAT assignment is checked
//! against every original clause. `--comparison` instead emits
//! an unchecked candidate without replay or JSON; its caller must independently
//! check SAT assignments and label UNSAT as uncertified. The clock starts with CNF bytes
//! in memory and stops at the dense in-memory result; replay and serialization
//! occur after it stops. `--no-clock` uses the counted diagnostic entry point;
//! timed runs use the production entry point without work instrumentation.
//! `--include-input-loading` starts the clock before the CNF file read.

use ergodis::sat::xor::{
    certify_parity, certify_parity_counted, verify_parity, ParityCertificate, ParityLimits,
};
use ergodis::sat::StructuredSatError;
use ergodis_sat::cnf::Cnf;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let path = arguments.first().ok_or_else(|| {
        anyhow::anyhow!(
            "usage: xor_certificate INSTANCE.cnf [--check CERTIFICATE.json] [--no-clock | --include-input-loading] | INSTANCE.cnf --comparison"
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
        let input = Cnf::parse(&input, ParityLimits::default().input_bytes)
            .map_err(StructuredSatError::from)?;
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
            .map_err(StructuredSatError::from)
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
        clock_enabled,
        include_input_loading,
    } = Options::parse(&arguments[1..])?;
    let before_input = include_input_loading.then(Instant::now);
    let input = std::fs::read(path)?;
    let start = before_input.or_else(|| clock_enabled.then(Instant::now));
    let input = Cnf::parse(&input, ParityLimits::default().input_bytes)
        .map_err(StructuredSatError::from)?;
    let (certificate, work) = if clock_enabled {
        (certify_parity(&input, ParityLimits::default())?, None)
    } else {
        let (certificate, work) = certify_parity_counted(&input, ParityLimits::default())?;
        (certificate, Some(work))
    };
    let elapsed_ns = start.map(|start| start.elapsed().as_nanos());
    // The complete result is in memory before either replay or JSON output.
    if let Some(certificate) = &certificate {
        verify_parity(&input, certificate, ParityLimits::default())?;
    }
    eprintln!(
        "{}",
        serde_json::json!({
            "clock": "in-memory-certificate", "elapsed_ns": elapsed_ns, "work": work,
            "clock_start": clock_start(include_input_loading),
            "replay": certificate.is_some(),
        })
    );
    serde_json::to_writer(std::io::stdout().lock(), &certificate)?;
    println!();
    Ok(())
}

/// The timed-run options after the instance path.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    clock_enabled: bool,
    include_input_loading: bool,
}

impl Options {
    fn parse(options: &[String]) -> anyhow::Result<Self> {
        const OPTIONS: [&str; 2] = ["--no-clock", "--include-input-loading"];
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
            clock_enabled: !given("--no-clock"),
            include_input_loading: given("--include-input-loading"),
        };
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
