//! Reader and lowering harness. Loads SMT-LIB 2 files into memory, then
//! times `ROUNDS` passes over them; file loading and setup are outside the
//! clock.
//!
//! - `read`: one presized [`Reader`] reads each file; prints bytes, nodes and
//!   symbols.
//! - `lower`: a fresh `SmtSession` runs each script with its `check-sat`
//!   commands removed, so the clock covers reading and lowering only; scripts
//!   that lowering refuses are counted in `failed` and not timed.
//!
//! - `solve`: run each script once with every search limit at its maximum
//!   and print the answers; `ROUNDS` is ignored.
//!
//! Usage: `smtlib_read read|lower|solve ROUNDS FILE...`

use ergodis_ufidl::smtlib::reader::Reader;
use ergodis_ufidl::{SmtOptions, SmtSession, SolveLimits};
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().expect("first argument is read or lower");
    let rounds: usize = args
        .next()
        .and_then(|r| r.parse().ok())
        .expect("second argument is the round count");
    let inputs: Vec<String> = args
        .map(|p| std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}")))
        .collect();
    let (mut bytes, mut nodes, mut symbols, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let start;
    match mode.as_str() {
        "read" => {
            let max = inputs.iter().map(String::len).max().unwrap_or(0);
            let mut rd = Reader::with_capacity(max);
            start = Instant::now();
            for _ in 0..rounds {
                for src in &inputs {
                    match rd.read(src.as_bytes()) {
                        Ok(()) => {
                            bytes += src.len();
                            nodes += rd.node_count();
                            symbols += rd.symbol_count();
                        }
                        Err(_) => failed += 1,
                    }
                }
            }
        }
        "lower" => {
            // Scripts that lowering refuses are counted once and left out of
            // the timed passes.
            let scripts: Vec<String> = inputs
                .iter()
                .map(|s| s.replace("(check-sat)", ""))
                .filter(|s| {
                    let ok = SmtSession::default().run_script(s).is_ok();
                    failed += usize::from(!ok);
                    ok
                })
                .collect();
            let mut rd = Reader::with_capacity(scripts.iter().map(String::len).max().unwrap_or(0));
            for s in &scripts {
                if rd.read(s.as_bytes()).is_ok() {
                    nodes += rd.node_count() * rounds;
                }
            }
            start = Instant::now();
            for _ in 0..rounds {
                for s in &scripts {
                    if SmtSession::default().run_script(s).is_ok() {
                        bytes += s.len();
                    }
                }
            }
        }
        "solve" => {
            // Each script once with every search limit at its maximum; the
            // caller bounds wall time. Prints each answer line.
            let unbounded = SolveLimits {
                max_branches: u32::MAX,
                max_idl_runs: u32::MAX,
                max_simplex_pivots: u32::MAX,
                ..SolveLimits::default()
            };
            start = Instant::now();
            for s in &inputs {
                match SmtSession::new(SmtOptions::new(unbounded)).run_script(s) {
                    Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
                    Err(e) => {
                        failed += 1;
                        println!("(error \"{e}\")");
                    }
                }
            }
        }
        other => panic!("unknown mode {other}"),
    }
    let ns = start.elapsed().as_nanos();
    println!(
        "mode={mode} files={} rounds={rounds} bytes={bytes} nodes={nodes} symbols={symbols} failed={failed} ns={ns} ns_per_node={:.3}",
        inputs.len(),
        ns as f64 / nodes.max(1) as f64
    );
}
