use super::super::tests::input::recognize_parity_part;
use super::*;
fn load_clauses(input: &[u8], limits: ParityLimits) -> Result<LoadedClauses, StructuredSatError> {
    let cnf = Cnf::parse(input, limits.input_bytes)?;
    super::load_clauses(&cnf, limits)
}

#[test]
fn loaded_records_preserve_normalization_and_original_ordinals() {
    let input = b"p cnf 9 7\n3 -1 3 0\n2 -2 0\n0\n9 8 7 6 5 4 3 2 1 0\n4 -6 0\n8 -9 0\n9 8 7 6 5 4 3 2 -1 0";
    let ((variables, clauses, records), events) = ergodis_test_alloc::measure_allocations(|| {
        load_clauses(input, ParityLimits::default()).unwrap()
    });
    assert_eq!((variables, clauses), (9, 7));
    assert_eq!(records.len(), 4);
    assert_eq!(records[0].ordinal, 0);
    assert_eq!(records[0].support, [1, 3, 0, 0, 0, 0, 0, 0]);
    assert_eq!((records[0].width, records[0].mask), (2, 1));
    assert_eq!((records[1].ordinal, records[1].width), (2, 0));
    assert_eq!(
        (records[2].ordinal, records[2].width, records[2].mask),
        (4, 2, 2)
    );
    assert_eq!(
        (records[3].ordinal, records[3].width, records[3].mask),
        (5, 2, 2)
    );
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
#[ignore = "retained mixed-clause load probe; select input, iterations and residency"]
fn prepared_dimacs_load_probe() {
    let path =
        std::env::var("ERGODIS_DIMACS_INPUT").expect("set ERGODIS_DIMACS_INPUT to a DIMACS file");
    let iterations: usize = std::env::var("ERGODIS_PREPARED_ITERATIONS")
        .expect("set ERGODIS_PREPARED_ITERATIONS to the load count")
        .parse()
        .expect("ERGODIS_PREPARED_ITERATIONS must be a positive integer");
    assert!(
        iterations > 0,
        "ERGODIS_PREPARED_ITERATIONS must be positive"
    );
    let mode = std::env::var("ERGODIS_DIMACS_LOAD_MODE").unwrap_or_else(|_| "resident".into());
    let stage = std::env::var("ERGODIS_DIMACS_LOAD_STAGE").unwrap_or_else(|_| "load".into());
    let run: fn(&std::path::Path, &[u8], usize) -> serde_json::Value =
        match (stage.as_str(), mode.as_str()) {
            ("load", "resident") => run_load_probe::<false>,
            ("load", "read") => run_load_probe::<true>,
            ("prepare", "resident") => run_prepare_probe::<false>,
            ("prepare", "read") => run_prepare_probe::<true>,
            ("load" | "prepare", _) => panic!("ERGODIS_DIMACS_LOAD_MODE must be resident or read"),
            _ => panic!("ERGODIS_DIMACS_LOAD_STAGE must be load or prepare"),
        };
    drop(mode);
    drop(stage);
    let input = std::fs::read(&path).unwrap();
    if std::env::var_os("ERGODIS_DIMACS_FRESH_PAGES").is_some() {
        unsafe extern "C" {
            fn mallopt(parameter: i32, value: i32) -> i32;
        }
        // SAFETY: glibc's fixed mmap-threshold option takes an integer byte count.
        assert_ne!(unsafe { mallopt(-3, 65_536) }, 0);
    }
    println!("{}", run(std::path::Path::new(&path), &input, iterations));
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[inline(never)]
fn run_load_probe<const READ: bool>(
    path: &std::path::Path,
    input: &[u8],
    iterations: usize,
) -> serde_json::Value {
    let (loaded, completed) = run_load_iterations::<READ, _>(path, input, iterations, |source| {
        load_clauses(source, ParityLimits::default())
    });
    let mut fingerprint = blake3::Hasher::new();
    for record in &loaded.2 {
        fingerprint.update(&record.ordinal.to_le_bytes());
        fingerprint.update(&[record.width, record.mask]);
        for id in record.support {
            fingerprint.update(&id.to_le_bytes());
        }
    }
    serde_json::json!({
        "iterations": completed, "header": [loaded.0, loaded.1], "records": loaded.2.len(),
        "pool_fingerprint": fingerprint.finalize().to_hex().as_str(),
    })
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[inline(always)]
fn run_load_iterations<const READ: bool, T>(
    path: &std::path::Path,
    input: &[u8],
    iterations: usize,
    mut prepare: impl FnMut(&[u8]) -> Result<T, StructuredSatError>,
) -> (T, usize) {
    assert!(iterations > 0, "load count must be positive");
    let mut completed = 0;
    let loaded = loop {
        let bytes;
        let source = if READ {
            bytes = std::fs::read(path).unwrap();
            bytes.as_slice()
        } else {
            input
        };
        let loaded = prepare(std::hint::black_box(source)).unwrap();
        std::hint::black_box(&loaded);
        completed += 1;
        if completed == iterations {
            break loaded;
        }
        drop(loaded);
    };
    (loaded, completed)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[inline(never)]
fn run_prepare_probe<const READ: bool>(
    path: &std::path::Path,
    input: &[u8],
    iterations: usize,
) -> serde_json::Value {
    let (part, completed) = run_load_iterations::<READ, _>(path, input, iterations, |source| {
        recognize_parity_part(source, ParityLimits::default())
    });
    let mut fingerprint = blake3::Hasher::new();
    for row in &part.rows {
        for variable in row.support {
            fingerprint.update(&variable.to_le_bytes());
        }
        fingerprint.update(&row.clause_start.to_le_bytes());
        fingerprint.update(&[row.width, row.rhs]);
    }
    for value in part
        .clause_ids
        .iter()
        .chain(part.residual.iter())
        .chain(part.ends.iter())
    {
        fingerprint.update(&value.to_le_bytes());
    }
    for literal in &part.literals {
        fingerprint.update(&literal.to_le_bytes());
    }
    serde_json::json!({
        "iterations": completed, "header": [part.variables, part.clauses],
        "rows": part.rows.len(), "clause_ids": part.clause_ids.len(),
        "residual_clauses": part.residual.len(), "literals": part.literals.len(),
        "ends": part.ends.len(), "pool_fingerprint": fingerprint.finalize().to_hex().as_str(),
    })
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn read_probe_fingerprints_the_measured_path_and_completed_loads() {
    let preload = b"p cnf 3 1\n1 0\n";
    let measured = b"p cnf 3 1\n2 0\n";
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("changed.cnf");
    std::fs::write(&path, measured).unwrap();
    type Probe = fn(&std::path::Path, &[u8], usize) -> serde_json::Value;
    for (read, resident) in [
        (
            run_load_probe::<true> as Probe,
            run_load_probe::<false> as Probe,
        ),
        (
            run_prepare_probe::<true> as Probe,
            run_prepare_probe::<false> as Probe,
        ),
    ] {
        for iterations in [1, 2] {
            let actual = read(&path, preload, iterations);
            let expected = resident(&path, measured, iterations);
            let original = resident(&path, preload, iterations);
            assert_eq!(actual, expected);
            assert_eq!(actual["iterations"], iterations);
            assert_ne!(actual["pool_fingerprint"], original["pool_fingerprint"]);
        }
    }
}
