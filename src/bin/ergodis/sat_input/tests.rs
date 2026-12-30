use super::*;

#[test]
fn each_limit_is_named_with_its_number() {
    let limit = |resource| Some(Refusal::capacity(resource, 7));
    for (resource, text) in [
        (Resource::InputBytes, "the formula takes more than 7 bytes"),
        (
            Resource::WorkspaceBytes,
            "solving the formula takes more than 7 bytes of memory",
        ),
    ] {
        assert_eq!(reason(limit(resource).unwrap()), text);
    }
    for (resource, text) in [
        (
            Resource::Variables,
            "the formula has more than 7 variables, the most for a parity formula",
        ),
        (
            Resource::References,
            "the formula has more than 7 parity constraints, the most for a parity formula",
        ),
        (
            Resource::WorkspaceBytes,
            "solving the formula as a parity formula takes more than 7 bytes of memory",
        ),
    ] {
        assert_eq!(parity_reason(limit(resource)), text);
    }
    assert_eq!(
        search_reason(limit(Resource::WorkspaceBytes)),
        "the search for a pigeonhole or clique contradiction takes more than 7 bytes of memory"
    );
}

#[test]
fn a_source_past_the_size_limit_is_not_decided() {
    // 64 MiB and one byte of comment, before the formula is looked at.
    let mut input = vec![b' '; (64 << 20) + 1];
    input[0] = b'c';
    let expected = "the formula takes more than 67108864 bytes".to_owned();
    assert_eq!(
        solve(certify, &input, "big.cnf", None),
        Ok(Answer::Unknown(expected))
    );
}

/// The real certificate with one bit changed: the first variable's value, the parity of the
/// first constraint of a refutation, or the first clause that forbids two literals.
fn spoiled(
    formula: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<Result<Certificate, String>, StructuredSatError> {
    let mut certificate = certify(formula, limits)?.unwrap();
    match &mut certificate {
        Certificate::Parity(parity) => match &mut parity.witness {
            ParityWitness::Sat { assignment } => assignment[0] ^= 1,
            ParityWitness::Unsat { rows, .. } => rows[0].rhs ^= 1,
        },
        Certificate::Clique(clique) => clique.exclusions[0] ^= 1,
    }
    Ok(Ok(certificate))
}

/// The run ends its process, so this test starts itself again for each formula.
#[test]
fn an_answer_that_fails_its_check_is_not_printed() {
    const FORMULA: &str = "ERGODIS_SAT_SPOILED_FORMULA";
    if let Some(path) = std::env::var_os(FORMULA) {
        let path = Path::new(&path);
        let proof = path.with_extension("pbp");
        run_with(spoiled, path, Some(&proof), ErrorFormat::Text).unwrap();
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("formula.cnf");
    let pigeons =
        "p cnf 6 9\n1 2 0\n3 4 0\n5 6 0\n-1 -3 0\n-1 -5 0\n-3 -5 0\n-2 -4 0\n-2 -6 0\n-4 -6 0\n";
    for formula in ["p cnf 1 1\n1 0\n", "p cnf 1 2\n1 0\n-1 0\n", pigeons] {
        std::fs::write(&path, formula).unwrap();
        let name = "sat_input::tests::an_answer_that_fails_its_check_is_not_printed";
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(FORMULA, &path)
            .output()
            .unwrap();
        let stderr = String::from_utf8(run.stderr).unwrap();
        assert!(stderr.starts_with("error[answer-rejected]: "), "{stderr}");
        assert_eq!(run.status.code(), Some(1));
        assert!(!path.with_extension("pbp").exists());
        // Only the test harness writes here, before the test starts.
        let stdout = String::from_utf8(run.stdout).unwrap();
        for answer in ["SATISFIABLE", "UNKNOWN", "\nv "] {
            assert!(!stdout.contains(answer), "{stdout}");
        }
    }
}
