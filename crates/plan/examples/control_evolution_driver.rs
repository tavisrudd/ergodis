//! Seeded server-side evolution workload. Arguments: scratch-directory [rows] [generations].
#[path = "../../../examples/driver_support/rng.rs"]
mod rng;
#[path = "../../../examples/driver_support/rss.rs"]
mod rss;

use ergodis_plan::control::{send_request, Campaign, PLAN_SCHEMA};
use serde_json::{json, Value};
use std::io::{BufWriter, Write};
use std::{fs::File, thread, time::Duration};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scratch = args.first().expect("scratch directory is required");
    let rows: usize = args.get(1).map(|v| v.parse().unwrap()).unwrap_or(65_536);
    let generations: usize = args.get(2).map(|v| v.parse().unwrap()).unwrap_or(8);
    let temp = tempfile::tempdir_in(scratch).unwrap();
    let data = temp.path().join("data.jsonl");
    let mut output = BufWriter::new(File::create(&data).unwrap());
    writeln!(
        output,
        "{}",
        json!({
            "schema": "ergodis-campaign-data-v0", "presentation": "seeded-evolution",
            "problem": "generic-binary-classification", "fields": ["x", "y", "z"], "rows": rows
        })
    )
    .unwrap();
    let mut state = 7;
    for id in 0..rows {
        let values: [i64; 3] =
            std::array::from_fn(|_| i64::from(rng::next_u32(&mut state) % 257) - 128);
        writeln!(
            output,
            "{}",
            json!({"id": id, "values": values,
            "expected": ((values[0] > 0) & (values[1] > 0)) | (values[2] < 0)})
        )
        .unwrap();
    }
    output.flush().unwrap();
    drop(output);
    let run_dir = temp.path().join("run");
    let campaign = Campaign::create(
        &data,
        &run_dir,
        Some(temp.path().join("control.sock")),
        16 << 20,
        1 << 20,
        64 << 20,
    )
    .unwrap();
    let manifest = campaign.manifest().clone();
    let server = thread::spawn(move || campaign.serve().unwrap());
    // Readiness is bounded and outside the evolution workload.
    for _ in 0..1000 {
        if manifest.socket.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let request = |op: &str, args: Value| {
        let response = send_request(&manifest, op, args, 1 << 20).unwrap();
        assert!(response.ok, "{response:?}");
        response.result
    };
    let seed = json!({"schema": PLAN_SCHEMA, "name": "threshold", "role": "diagnostic",
    "output": "predicate", "program": [
        {"op":"field", "name":"x"}, {"op":"const", "value":0}, {"op":"gt"}
    ]});
    request(
        "evolve-start",
        json!({"seeds": [seed], "evidence_name": "seeded",
        "generations": generations, "beam": 32, "max_candidates": 4096,
        "max_evidence_bytes": 64 << 20}),
    );
    let completed = loop {
        thread::sleep(Duration::from_secs(1));
        let status = request("evolve-status", json!({}));
        if status["state"] != "running" {
            break status;
        }
    };
    assert_eq!(completed["state"], "complete", "{completed}");
    request("shutdown", json!({}));
    server.join().unwrap();
    let archive = std::fs::read(run_dir.join(completed["path"].as_str().unwrap())).unwrap();
    println!(
        "{}",
        json!({"variant": "evolution", "rows": rows, "generations": generations,
        "work": completed["summary"]["rows_evaluated"], "tested": completed["summary"]["tested"],
        "checksum": blake3::hash(&archive).to_hex().to_string(), "summary": completed["summary"],
        "peak_rss_kib": rss::peak_rss_kib()})
    );
}
