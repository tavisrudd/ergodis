//! The `sat` command: its three answers, and the check of every printed model.
use crate::cli::run_with_input;
use ergodis_sat::outcome::ParseError;
use ergodis_sat_test_support::{scan_dimacs_clauses, Presentation};

const UNKNOWN: &str = "s UNKNOWN\n";
const ADVICE: &str = "; use a general SAT solver such as Kissat or CaDiCaL\n";

/// Run `sat` on `formula`, which must be answered: standard output and standard error.
fn answered(formula: &str) -> (String, String) {
    let (code, stdout, stderr) = run_with_input(&["sat"], formula);
    assert_eq!(code, Some(0), "{stderr}");
    (stdout, stderr)
}

fn clauses(formula: &str) -> (u32, Vec<Vec<i32>>) {
    let mut clauses = Vec::new();
    let (variables, _) = scan_dimacs_clauses::<ParseError>(formula.as_bytes(), |clause| {
        clauses.push(clause.to_vec());
        Ok(())
    })
    .unwrap();
    (variables, clauses)
}

/// The printed model gives each variable one value, in short lines, and makes each clause of
/// the formula as written true.
fn assert_model(formula: &str, printed: &str) {
    let mut lines = printed.lines();
    assert_eq!(lines.next(), Some("s SATISFIABLE"));
    let mut model = Vec::new();
    for line in lines {
        assert!(line.len() <= 78, "{line}");
        let literals = line.strip_prefix("v ").unwrap().split(' ');
        model.extend(literals.map(|literal| literal.parse::<i32>().unwrap()));
    }
    assert_eq!(model.pop(), Some(0));
    let (variables, clauses) = clauses(formula);
    let named: Vec<_> = model.iter().map(|literal| literal.unsigned_abs()).collect();
    assert_eq!(named, (1..=variables).collect::<Vec<_>>());
    for clause in clauses {
        assert!(clause.iter().any(|v| model.contains(v)), "{clause:?}");
    }
}

/// Every pigeon has a hole, and no two have the same one, with variables from `first`.
fn pigeons(pigeons: usize, holes: usize, first: usize) -> String {
    let own = |pigeon, hole| pigeon * holes + hole + first;
    let mut clauses: Vec<String> = (0..pigeons)
        .map(|p| (0..holes).map(|h| format!("{} ", own(p, h))).collect())
        .collect();
    for hole in 0..holes {
        for p in 0..pigeons {
            clauses.extend((0..p).map(|q| format!("-{} -{} ", own(q, hole), own(p, hole))));
        }
    }
    let last = own(pigeons - 1, holes - 1);
    let header = format!("p cnf {last} {}\n", clauses.len());
    header
        + &clauses
            .iter()
            .map(|c| format!("{c}0\n"))
            .collect::<String>()
}

#[test]
fn more_pigeons_than_holes_are_refuted() {
    let refuted = ("s UNSATISFIABLE\n".to_owned(), String::new());
    assert_eq!(answered(&pigeons(3, 2, 1)), refuted);
    // Also with higher variables than a parity formula may have.
    assert_eq!(answered(&pigeons(3, 2, 70_001)), refuted);
}

/// A clause `1 2 3` that more than 8,192 clauses fit, which is the most that are compared. The
/// variables start above `base`.
fn crowded(base: usize) -> String {
    let fitting = 8193;
    let last = base + 3 * fitting + 3;
    let mut formula = format!("p cnf {last} {}\n", 1 + 4 * fitting);
    let own = |clause, literal| base + 3 * clause + literal;
    for clause in 0..=fitting {
        let [a, b, c] = [1, 2, 3].map(|literal| own(clause, literal));
        formula += &format!("{a} {b} {c} 0\n");
        for literal in (1..=3).filter(|_| clause > 0) {
            formula += &format!("-{} -{} 0\n", own(0, literal), own(clause, literal));
        }
    }
    formula
}

/// `length` variables in a ring, each different from the next: two colours suffice
/// exactly when the ring is even.
fn ring(length: i32) -> String {
    let mut formula = format!("p cnf {length} {}\n", 2 * length);
    for one in 1..=length {
        let next = one % length + 1;
        formula += &format!("{one} {next} 0\n-{one} -{next} 0\n");
    }
    formula
}

#[test]
fn a_ring_of_different_neighbours_is_satisfiable_when_it_is_even() {
    let (stdout, stderr) = answered(&ring(4));
    assert_model(&ring(4), &stdout);
    assert_eq!(stderr, "");
    let odd = ("s UNSATISFIABLE\n".to_owned(), String::new());
    assert_eq!(answered(&ring(3)), odd);
    // Renamed, reordered and sign-flipped copies have the same answer.
    for length in [40, 41] {
        let formula = ring(length);
        let (_, clauses) = clauses(&formula);
        for seed in 0..4 {
            let mut state = seed;
            let copy = Presentation::new(length as usize, clauses.len(), seed, || {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                state >> 33
            });
            let copy = String::from_utf8(copy.encode_source(formula.as_bytes()).unwrap()).unwrap();
            if length == 40 {
                assert_model(&copy, &answered(&copy).0);
            } else {
                assert_eq!(answered(&copy), odd);
            }
        }
    }
}

#[test]
fn small_formulas_have_the_answer_worked_out_by_hand() {
    for (formula, answer) in [
        ("p cnf 0 0\n", "s SATISFIABLE\nv 0\n"),
        ("p cnf 2 2\n1 0\n-2 0\n", "s SATISFIABLE\nv 1 -2 0\n"),
        // The first clause says "one or two", the second "not two" and the third nothing.
        (
            "c note\np cnf 2 4\n1 1 2 0\n-2 -2 0\n1 -1 2 0\n1 0\n",
            "s SATISFIABLE\nv 1 -2 0\n",
        ),
        ("p cnf 2 1\n0\n", "s UNSATISFIABLE\n"),
        ("p cnf 1 2\n1 0\n-1 0\n", "s UNSATISFIABLE\n"),
    ] {
        assert_eq!(answered(formula), (answer.into(), String::new()));
    }
    let tautology = "p cnf 3 1\n2 -2 0\n";
    assert_model(tautology, &answered(tautology).0);
}

#[test]
fn a_long_model_is_cut_into_short_lines() {
    let units: String = (1..=100).map(|v| format!("-{v} 0\n")).collect();
    let formula = format!("p cnf 100 100\n{units}");
    let (stdout, _) = answered(&formula);
    assert_model(&formula, &stdout);
    // "v", then " -1" to " -9" and 12 numbers of 4 characters: 76 characters.
    let first: String = (1..=21).map(|v| format!(" -{v}")).collect();
    assert_eq!(stdout.lines().nth(1), Some(&*format!("v{first}")));
}

#[test]
fn an_undecided_formula_is_an_answer_with_a_reason() {
    let wide = format!("p cnf 1 1\n{}0\n", "1 ".repeat(1025));
    for (formula, reason) in [
        (
            "p cnf 3 1\n1 2 3 0\n",
            "the formula has clauses that are not part of a parity constraint, and `sat` found no pigeonhole or clique contradiction in it",
        ),
        // Three pigeons in three holes. The search claims nothing about the formula.
        (
            &*pigeons(3, 3, 1),
            "the formula has clauses that are not part of a parity constraint, and `sat` found no pigeonhole or clique contradiction in it",
        ),
        (
            &*wide,
            "a clause has more than 1024 literals, the most that `sat` reads",
        ),
        (
            "p cnf 4000000000 1\n1 0\n",
            "the formula has more than 65534 variables, the most for a parity formula, and `sat` found no pigeonhole or clique contradiction in it",
        ),
        (
            &*pigeons(3, 3, 70_001),
            "the formula has more than 65534 variables, the most for a parity formula, and `sat` found no pigeonhole or clique contradiction in it",
        ),
        // The search has a limit too, and reaching it is said beside either reason.
        (
            &*crowded(0),
            "the formula has clauses that are not part of a parity constraint, and the search for a pigeonhole or clique contradiction reached its limit",
        ),
        (
            &*crowded(70_000),
            "the formula has more than 65534 variables, the most for a parity formula, and the search for a pigeonhole or clique contradiction reached its limit",
        ),
    ] {
        let expected = (UNKNOWN.into(), format!("unknown: {reason}{ADVICE}"));
        assert_eq!(answered(formula), expected);
    }
}

#[test]
fn a_malformed_file_is_an_error_that_names_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("ring.cnf");
    let path = path.to_str().unwrap();
    let list = |count, variables| {
        format!("{count}, each a list of numbers from -{variables} to {variables} that ends in 0")
    };
    let header = |header: &str| {
        format!("{path} has a mistake in its clauses, or their number differs from its header `{header}`")
    };
    for (formula, message, expected) in [
        (
            "",
            format!("{path} is not a DIMACS CNF formula"),
            "a line `p cnf VARIABLES CLAUSES` before the first clause".to_owned(),
        ),
        // The last clause has no 0, and the header's size does not excuse that.
        (
            "p cnf 2 2\n1 2 0\n-1 -2",
            header("p cnf 2 2"),
            list("2 clauses", 2),
        ),
        (
            "p cnf 4000000000 1\n",
            header("p cnf 4000000000 1"),
            "1 clause, a list of numbers from -4000000000 to 4000000000 that ends in 0".to_owned(),
        ),
        (
            "p cnf 1 0\n1 0\n",
            header("p cnf 1 0"),
            "no clauses".to_owned(),
        ),
        (
            "p cnf 0 2\n0\n1 0\n",
            header("p cnf 0 2"),
            "2 clauses, each a single 0".to_owned(),
        ),
    ] {
        std::fs::write(path, formula).unwrap();
        let report = format!("error[not-dimacs]: {message}\n  = expected: {expected}\n");
        let run = run_with_input(&["sat", path], "");
        assert_eq!(run, (Some(1), String::new(), report));
    }
}

/// Run `sat` on a file with these bytes, which must be refused; its report names the file `FILE`.
fn refused(bytes: &[u8]) -> String {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("formula");
    let path = path.to_str().unwrap();
    std::fs::write(path, bytes).unwrap();
    let (code, stdout, stderr) = run_with_input(&["sat", path], "");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    stderr.replace(path, "FILE")
}

#[test]
fn the_percent_line_of_old_collections_is_named_when_it_is_the_only_mistake() {
    let named = "error[not-dimacs]: line 4 of FILE is `%`, which is not part of DIMACS CNF\n  \
                 = help: the file can be used without that line and everything after it\n";
    for (formula, only) in [
        ("p cnf 2 2\n1 2 0\n-1 -2 0\n%\n0\n\n", true),
        ("p cnf 2 2\r\n1 2 0\r\n-1 -2 0\r\n % \r\n0\r\n", true),
        // The clauses before the line are too few, or have a mistake of their own.
        ("p cnf 2 3\n1 2 0\n-1 -2 0\n%\n0\n", false),
        ("p cnf 2 2\n1 x 0\n-1 -2 0\n%\n0\n", false),
    ] {
        let report = refused(formula.as_bytes());
        assert_eq!(report == named, only, "{report}");
        assert!(only || report.contains(" has a mistake in its clauses, or "));
        // Without that line and the rest, the file is accepted, as the help says.
        if only {
            let (clauses, _) = formula.split_once('%').unwrap();
            assert_model(clauses, &answered(clauses).0);
        }
    }
}

#[test]
fn a_compressed_file_is_named_with_a_way_to_read_it() {
    for (start, program) in [(&b"\x1f\x8b\x08\x00"[..], "gzip"), (b"\xfd7zXZ\x00", "xz")] {
        let report = format!(
            "error[not-dimacs]: FILE is compressed with {program}\n  \
             = help: decompress it first, as in `{program} -dc FILE | ergodis sat`\n"
        );
        assert_eq!(refused(start), report);
        // Also when the compressed file is larger than a formula may be.
        let large = [start, &vec![0; 64 << 20]].concat();
        assert_eq!(refused(&large), report);
    }
}

/// A folder with `formula` in it, and the paths of that file and of a proof beside it.
fn with_proof(formula: &str) -> (tempfile::TempDir, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let path = |name| directory.path().join(name).to_str().unwrap().to_owned();
    let (file, proof) = (path("formula.cnf"), path("formula.pbp"));
    std::fs::write(&file, formula).unwrap();
    (directory, file, proof)
}

/// The tests beside the writer compare whole refutations; here the file matters.
#[test]
fn a_proof_is_written_for_each_answer_and_changes_nothing_else() {
    let model = "pseudo-Boolean proof version 3.0\nf 2 ;\noutput NONE ;\n\
                 conclusion SAT : x1 ~x2 ;\nend pseudo-Boolean proof ;\n";
    for (formula, start, end) in [
        ("p cnf 2 2\n1 0\n-2 0\n".to_owned(), model, model),
        (
            ring(3),
            "pseudo-Boolean proof version 3.0\nf 6 ;\n",
            " ;\nend pseudo-Boolean proof ;\n",
        ),
        (
            pigeons(3, 2, 1),
            "pseudo-Boolean proof version 3.0\nf 9 ;\npol 4 5 + 6 + 2 d ;\n",
            "\nconclusion UNSAT : 12 ;\nend pseudo-Boolean proof ;\n",
        ),
    ] {
        let (_directory, file, proof) = with_proof(&formula);
        let without = run_with_input(&["sat", &file], "");
        let with = run_with_input(&["sat", &file, "--proof", &proof], "");
        assert_eq!(with, without);
        assert_eq!((with.0, with.2.as_str()), (Some(0), ""));
        let written = std::fs::read_to_string(&proof).unwrap();
        assert!(written.starts_with(start), "{written}");
        assert!(written.ends_with(end), "{written}");
        // The formula can come from standard input too.
        std::fs::remove_file(&proof).unwrap();
        let piped = run_with_input(&["sat", "--proof", &proof], &formula);
        assert_eq!(piped, without);
        assert_eq!(std::fs::read_to_string(&proof).unwrap(), written);
    }
}

#[test]
fn an_undecided_formula_has_no_proof() {
    let (_directory, file, proof) = with_proof("p cnf 3 1\n1 2 3 0\n");
    let (code, stdout, stderr) = run_with_input(&["sat", &file, "--proof", &proof], "");
    assert_eq!((code, stdout.as_str()), (Some(0), UNKNOWN));
    let advice = ADVICE.replace('\n', "; no proof was written\n");
    assert!(stderr.ends_with(&advice), "{stderr}");
    assert!(!std::path::Path::new(&proof).exists());
}

#[test]
fn a_file_that_exists_is_never_overwritten() {
    // One formula would be decided and the other not; the formula itself is a file that exists too.
    for formula in [ring(4), "p cnf 3 1\n1 2 3 0\n".to_owned()] {
        let (_directory, file, proof) = with_proof(&formula);
        std::fs::write(&proof, "kept").unwrap();
        for (target, content) in [(&proof, "kept"), (&file, &*formula)] {
            let report = format!(
                "error[unwritable-output]: the proof file {target} exists already\n  \
                 = help: give the proof another name, or remove the file if you do not need it\n"
            );
            let run = run_with_input(&["sat", &file, "--proof", target], "");
            assert_eq!(run, (Some(1), String::new(), report));
            assert_eq!(std::fs::read_to_string(target).unwrap(), content);
        }
    }
}

#[test]
fn a_proof_needs_a_file_that_can_be_made() {
    let (directory, file, _) = with_proof(&ring(4));
    let run = run_with_input(&["sat", &file, "--proof", "-"], "");
    let report =
        "error[unwritable-output]: --proof needs the name of a file, because standard output \
                  carries the answer\n";
    assert_eq!(run, (Some(1), String::new(), report.to_owned()));
    let nowhere = directory.path().join("missing/formula.pbp");
    let nowhere = nowhere.to_str().unwrap();
    let (code, stdout, stderr) = run_with_input(&["sat", &file, "--proof", nowhere], "");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let start = format!("error[unwritable-output]: failed to write the proof {nowhere}: ");
    assert!(stderr.starts_with(&start), "{stderr}");
}

/// A limit on the size of files stands in for a full disk.
#[cfg(target_os = "linux")]
#[test]
fn a_proof_that_does_not_fit_leaves_no_file_and_no_answer() {
    let (_directory, file, proof) = with_proof(&ring(2001));
    let output = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$0\" \"$@\""])
        .args([env!("CARGO_BIN_EXE_ergodis"), "sat", &file])
        .args(["--proof", &proof])
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!((output.status.code(), output.stdout), (Some(1), Vec::new()));
    assert!(stderr.contains("File too large"), "{stderr}");
    assert!(!std::path::Path::new(&proof).exists());
}

/// CakePB refuses these files, and `ergodis sat` reads them.
#[test]
fn a_proof_comes_with_a_warning_when_the_checker_cannot_read_the_formula() {
    let warning = "warning: the checker CakePB cannot read this formula, because it needs each clause \
                   on a line of its own; https://github.com/tavisrudd/ergodis/blob/main/docs/sat-proofs.md \
                   shows how to rewrite it\n";
    for (formula, readable) in [
        ("p cnf 2 2\n1 0\n-2 0\n", true),
        // These forms are unusual, and CakePB reads them.
        ("\nc\n  c note\n  p cnf 2 2\r\n\r\n\t+1 00\n -2 -0", true),
        ("p cnf 2 2\n1 0 -2 0\n", false),
        ("p cnf 2 2\n1\n0\n-2 0\n", false),
        ("cnote\np cnf 2 2\n1 0\n-2 0\n", false),
        ("c a\x0cb\np cnf 2 2\n1 0\n-2 0\n", true),
        ("c\x0cb\np cnf 2 2\n1 0\n-2 0\n", false),
        ("p cnf 2 2\n1\x0c0\n-2 0\n", false),
        ("p cnf 2 2\n1 0\x0c\n-2 0\n", false),
        ("p cnf 2 2\n1 0\r-2 0\n", false),
    ] {
        let (_directory, file, proof) = with_proof(formula);
        let (code, _, stderr) = run_with_input(&["sat", &file, "--proof", &proof], "");
        assert_eq!(code, Some(0));
        assert_eq!(stderr, if readable { "" } else { warning }, "{formula}");
        assert!(std::path::Path::new(&proof).exists());
        // Without a proof, nothing is said.
        assert_eq!(run_with_input(&["sat", &file], "").2, "");
    }
}
