#[cfg(unix)]
#[test]
fn command_finishing_before_the_deadline_keeps_its_output() {
    use ergodis_serve::{data, site};
    let directory = tempfile::tempdir().unwrap();
    let route = site::DataRoute {
        route: site::Route::parse("/near-deadline").unwrap(),
        source: site::DataSource::Command(vec![
            "sh".into(),
            "-c".into(),
            "sleep 0.1; printf ok".into(),
        ]),
        content_type: "text/plain".into(),
        // Leave 150 ms for process and reader scheduling on a shared host.
        timeout_ms: 250,
        max_bytes: 32,
        ttl_ms: 0,
        inputs: vec![],
    };
    let result = data::produce(&route, directory.path(), &[], &data::Cache::default(), &[]);
    assert!(
        result.is_ok(),
        "a completed command must not become a timeout"
    );
    assert_eq!(result.unwrap_or_default(), b"ok");
}

#[cfg(unix)]
#[test]
fn command_deadline_includes_reading_descendant_output_pipes() {
    use ergodis_serve::{data, site};
    use std::sync::mpsc;
    use std::time::Duration;

    for script in [
        "sleep 2 & wait",
        "sleep 2 2>/dev/null &",
        "sleep 2 >/dev/null &",
        "exec 1>&- 2>&-; sleep 2",
    ] {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("site.json"),
            serde_json::to_vec(&serde_json::json!({
                "schema": "ergodis-site-v1", "name": "fixture", "title": "Fixture",
                "data": [{"route": "/slow", "command": ["sh", "-c", script],
                          "timeout_ms": 20, "max_bytes": 32}]
            }))
            .unwrap(),
        )
        .unwrap();
        let site = site::Site::load(directory.path()).unwrap();
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result =
                data::produce(&site.data[0], &site.root, &[], &data::Cache::default(), &[]);
            sender
                .send(result.map(|_| 200).unwrap_or_else(|failure| failure.status))
                .unwrap();
        });
        let timely = receiver.recv_timeout(Duration::from_millis(500));
        worker.join().unwrap();
        assert_eq!(
            timely,
            Ok(504),
            "deadline must include inherited pipes: {script}"
        );
    }
}

#[test]
fn ledger_tail_starting_on_a_newline_keeps_the_next_line() {
    use ergodis_serve::runs::{self, LEDGER_TAIL_BYTES};
    let directory = tempfile::tempdir().unwrap();
    let mut bytes = b"{}  \n{}".to_vec();
    bytes.resize(4 + LEDGER_TAIL_BYTES as usize - 1, b' ');
    bytes.push(b'\n');
    std::fs::write(directory.path().join("ledger.jsonl"), &bytes).unwrap();
    let run = ledger_run(directory.path());
    let (lines, offset) = runs::ledger_lines(&run, 0, bytes.len() as u64);
    assert_eq!(offset, bytes.len() as u64);
    assert_eq!(lines, vec![serde_json::json!({})]);
}

fn ledger_run(directory: &std::path::Path) -> ergodis_serve::runs::Run {
    let manifest = serde_json::from_value(serde_json::json!({
        "schema": "ergodis-control-experimental-v0", "run_id": "r", "nonce": "n",
        "socket": directory.join("absent.sock"), "run_dir": directory,
        "pid": 1, "code_commit": "abc", "presentation_hash": "h", "problem": "p"
    }))
    .unwrap();
    ergodis_serve::runs::Run {
        id: "r".into(),
        dir: directory.into(),
        manifest,
    }
}

#[test]
fn an_aligned_ledger_tail_keeps_its_first_complete_line() {
    use ergodis_serve::runs::{self, LEDGER_TAIL_BYTES};
    let directory = tempfile::tempdir().unwrap();
    let mut bytes = b"{}\n{}".to_vec();
    bytes.resize(3 + LEDGER_TAIL_BYTES as usize - 1, b' ');
    bytes.push(b'\n');
    std::fs::write(directory.path().join("ledger.jsonl"), &bytes).unwrap();
    let run = ledger_run(directory.path());
    let (lines, offset) = runs::ledger_lines(&run, 0, bytes.len() as u64);
    assert_eq!(offset, bytes.len() as u64);
    assert_eq!(lines, vec![serde_json::json!({})]);

    // Extending the range by one byte moves the tail inside the long line.
    bytes.extend_from_slice(b" ");
    std::fs::write(directory.path().join("ledger.jsonl"), &bytes).unwrap();
    let (lines, offset) = runs::ledger_lines(&run, 0, bytes.len() as u64);
    assert!(lines.is_empty());
    assert_eq!(offset, bytes.len() as u64 - 1);
}

#[test]
fn reversed_ledger_range_does_not_panic() {
    use ergodis_serve::runs;
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("ledger.jsonl"), b"{}\n").unwrap();
    let run = ledger_run(directory.path());
    for (from, to) in [(4, 3), (u64::MAX, 0), (3, 3)] {
        assert_eq!(runs::ledger_lines(&run, from, to), (Vec::new(), from));
    }
    assert_eq!(
        runs::ledger_lines(&run, 0, 3),
        (vec![serde_json::json!({})], 3)
    );
}

#[cfg(unix)]
#[test]
fn maximum_output_limit_accepts_a_small_successful_command() {
    use ergodis_serve::{data, site};
    let directory = tempfile::tempdir().unwrap();
    let mut route = site::DataRoute {
        route: site::Route::parse("/small").unwrap(),
        source: site::DataSource::Command(vec!["printf".into(), "ok".into()]),
        content_type: "text/plain".into(),
        timeout_ms: 1000,
        max_bytes: usize::MAX,
        ttl_ms: 0,
        inputs: vec![],
    };
    for bound in [usize::MAX, 2] {
        route.max_bytes = bound;
        let result = data::produce(&route, directory.path(), &[], &data::Cache::default(), &[]);
        assert!(
            result.is_ok(),
            "output limit {bound} must accept a small command"
        );
        assert_eq!(result.unwrap_or_default(), b"ok");
    }
    for bound in [0, 1] {
        route.max_bytes = bound;
        let result = data::produce(&route, directory.path(), &[], &data::Cache::default(), &[]);
        assert_eq!(result.err().map(|failure| failure.status), Some(502));
    }
}
