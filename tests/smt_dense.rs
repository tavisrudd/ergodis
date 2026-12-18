use crate::allocation_counter::{measure_allocations, HotLoopAllocationGuard};
use ergodis::smt_dense::{decode, SmtCheckPayload, SmtDenseCheck, SmtScriptSource, DECODERS};
use ergodis_certificate_codec::completion::publish_into;
use ergodis_certificate_codec::{DecodeLimits, DenseReader, Registry};
use ergodis_ufidl::rat::ExactRat;
use ergodis_ufidl::{
    verify_result, Atom, CheckResult, CheckStats, CongruenceStep, FarkasTerm, RefinementVc,
    SmtAnswer, SmtOptions, SmtSession, SolveLimits, SplitKind, TheoryLemma, UnsatProof,
};
use num_bigint::BigInt;
use std::process::Command;

const LIMITS: DecodeLimits = DecodeLimits {
    input_bytes: 1 << 24,
    records: 1 << 22,
    nesting: 8,
    json_bytes: 1 << 24,
};

/// Unsat by Farkas lemmas, sat with a model, unsat by congruence, unsat by
/// integer, linear and trichotomy splits, and a constant-false refutation.
const SCRIPT: &str = "
    (set-logic QF_UFLIA)
    (declare-const lo Int) (declare-const hi Int) (declare-const mid Int)
    (declare-fun len (Int) Int) (declare-const xs Int) (declare-const ys Int)
    (assert (<= 0 lo)) (assert (<= lo hi))
    (assert (<= (* 2 mid) (+ lo hi))) (assert (<= (+ lo hi) (+ (* 2 mid) 1)))
    (push 1) (assert (not (and (<= lo mid) (<= mid hi)))) (check-sat) (pop 1)
    (push 1) (assert (= xs ys)) (assert (= lo hi)) (check-sat) (pop 1)
    (push 1) (assert (= xs ys)) (assert (distinct (len xs) (len ys))) (check-sat) (pop 1)
    (push 1) (assert (= (+ xs ys) 1)) (assert (= (- xs ys) 0)) (check-sat) (pop 1)
    (push 1) (assert (= mid (+ (* 4 xs) (* 4 ys)))) (assert (<= 1 mid 3)) (check-sat) (pop 1)
    (push 1) (assert (= (+ (* 3 xs) (* 3 ys)) 1)) (check-sat) (pop 1)
    (declare-const a Int) (declare-const b Int) (declare-const c Int) (declare-const d Int)
    (push 1) (assert (distinct a b c d))
    (assert (and (<= 0 a 2) (<= 0 b 2) (<= 0 c 2) (<= 0 d 2))) (check-sat) (pop 1)
    (push 1) (assert false) (check-sat) (pop 1)
";

struct Seen {
    vc: RefinementVc,
    check: SmtDenseCheck,
    bytes: Vec<u8>,
    original: Option<CheckResult>,
}

/// Run `script`, encoding every check through the output window and
/// decoding it against the expected source identity.
fn run(script: &str, options: SmtOptions) -> Vec<Seen> {
    let source = SmtScriptSource::new(script.as_bytes());
    let mut seen = Vec::new();
    let mut buffer = Vec::new();
    let _ = SmtSession::new(options).run_script_with(script, &mut |check| {
        let payload = SmtCheckPayload::new(&source, check.index, check.answer.ok(), check.result);
        let done = publish_into(&mut buffer, &payload, || ()).unwrap();
        assert_eq!(done.publication.total_bytes as usize, buffer.len());
        let expected = source.check_identity(check.index);
        let decoded = decode(&buffer, LIMITS, Some(&expected)).unwrap();
        assert_eq!(decoded.index, check.index);
        assert_eq!(decoded.answer, check.answer.ok());
        seen.push(Seen {
            vc: check.vc.clone(),
            check: decoded,
            bytes: buffer.clone(),
            original: check.result.cloned(),
        });
    });
    seen
}

#[test]
fn decoded_certificates_match_and_verify_like_the_in_memory_ones() {
    let seen = run(SCRIPT, SmtOptions::default());
    let answers: Vec<_> = seen.iter().map(|s| s.check.answer.unwrap()).collect();
    use SmtAnswer::{Sat, Unsat};
    assert_eq!(
        answers,
        [Unsat, Sat, Unsat, Unsat, Unsat, Unsat, Unsat, Unsat]
    );
    let (mut steps, mut splits) = (0, Vec::new());
    for s in &seen {
        let decoded = s.check.certificate.as_ref().unwrap();
        assert_eq!(Some(decoded), s.original.as_ref());
        assert_eq!(s.check.stats, decoded.stats());
        assert_eq!(
            verify_result(&s.vc, decoded),
            verify_result(&s.vc, s.original.as_ref().unwrap())
        );
        verify_result(&s.vc, decoded).unwrap();
        if let CheckResult::Valid {
            proof: UnsatProof::CdclTheory {
                lemmas, splits: sp, ..
            },
            ..
        } = decoded
        {
            for lemma in lemmas {
                if let UnsatProof::Farkas { congruences, .. } = &lemma.proof {
                    steps += congruences.len();
                }
            }
            splits.extend(sp.iter().map(std::mem::discriminant));
        }
        let mut json = Vec::new();
        let registry = Registry::new(DECODERS).unwrap();
        DenseReader::new(&s.bytes[..])
            .decode_json(&registry, LIMITS, None, &mut json)
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let answer = s.check.answer.unwrap().as_str();
        assert_eq!(json["payload"]["answer"], answer);
    }
    assert!(steps > 0, "a lemma replays congruence steps");
    let kinds = [
        SplitKind::IntegerBranch { term: 0, floor: 0 },
        SplitKind::LinearBranch {
            terms: vec![],
            floor: 0,
        },
        SplitKind::Trichotomy { lhs: 0, rhs: 0 },
    ];
    for kind in &kinds {
        assert!(splits.contains(&std::mem::discriminant(kind)), "{kind:?}");
    }
    assert!(matches!(
        seen.last().unwrap().check.certificate,
        Some(CheckResult::Valid {
            proof: UnsatProof::DirectFalse,
            ..
        })
    ));
}

#[test]
fn unknown_and_refused_checks_carry_no_certificate() {
    let script = "(declare-const a Int) (declare-const b Int) (declare-const c Int) \
                  (declare-const d Int) (assert (distinct a b c d)) \
                  (assert (and (<= 0 a 2) (<= 0 b 2) (<= 0 c 2) (<= 0 d 2))) (check-sat)";
    let tight = |max_branches, max_learned_bytes| {
        SmtOptions::new(SolveLimits {
            max_branches,
            max_learned_bytes,
            ..SolveLimits::default()
        })
    };
    let unknown = run(script, tight(1, u64::MAX));
    assert_eq!(unknown[0].check.answer, Some(SmtAnswer::Unknown));
    let refused = run(script, tight(4096, 1));
    assert_eq!(refused[0].check.answer, None);
    for s in unknown.iter().chain(&refused) {
        assert_eq!(s.check.certificate, None);
        assert_eq!(s.bytes.len(), 64 + 16 + 40);
    }
}

fn row(terms: Vec<(u32, i64)>, multiplier: ExactRat) -> FarkasTerm {
    FarkasTerm {
        terms,
        bound: -3,
        multiplier,
    }
}

/// Every atom, split and multiplier form, including multipliers wider than
/// 64 bits of either sign.
fn every_shape() -> CheckResult {
    let wide = BigInt::from(u64::MAX) * BigInt::from(u64::MAX) + BigInt::from(2);
    let lemma = TheoryLemma {
        premises: vec![
            Atom::DiffLe {
                lhs: 1,
                rhs: 2,
                bound: -1,
            },
            Atom::LinearLe {
                terms: vec![(1, 2), (3, -5)],
                bound: 7,
            },
            Atom::Eq { lhs: 2, rhs: 3 },
            Atom::Neq { lhs: 3, rhs: 1 },
        ],
        proof: UnsatProof::Farkas {
            congruences: vec![CongruenceStep { lhs: 4, rhs: 5 }],
            terms: vec![
                row(vec![(1, 1)], ExactRat::from_ratio_i128(3, 7)),
                row(vec![], ExactRat::from_big(wide.clone(), BigInt::from(3))),
                row(
                    vec![(2, -1), (3, 1)],
                    ExactRat::from_big(-wide, BigInt::from(5)),
                ),
            ],
        },
    };
    CheckResult::Valid {
        proof: UnsatProof::CdclTheory {
            lemmas: vec![lemma.clone(), lemma],
            splits: vec![
                SplitKind::IntegerBranch { term: 1, floor: -4 },
                SplitKind::LinearBranch {
                    terms: vec![(1, 3)],
                    floor: 2,
                },
                SplitKind::Trichotomy { lhs: 1, rhs: 2 },
                SplitKind::Disequality { lhs: 2, rhs: 3 },
            ],
            rup_clauses: vec![vec![3, 8], vec![], vec![1]],
        },
        stats: CheckStats {
            branches_explored: 1,
            idl_runs: 2,
            simplex_pivots: 3,
            congruence_steps: 4,
        },
    }
}

fn encode(result: &CheckResult, answer: SmtAnswer) -> Vec<u8> {
    let source = SmtScriptSource::new(b"");
    let payload = SmtCheckPayload::new(&source, 9, Some(answer), Some(result));
    let mut buffer = Vec::new();
    publish_into(&mut buffer, &payload, || ()).unwrap();
    buffer
}

#[test]
fn every_refutation_shape_round_trips_exactly() {
    let result = every_shape();
    let bytes = encode(&result, SmtAnswer::Unsat);
    let identity = SmtScriptSource::new(b"").check_identity(9);
    let decoded = decode(&bytes, LIMITS, Some(&identity)).unwrap();
    assert_eq!(decoded.certificate, Some(result));
    assert_eq!(decoded.index, 9);
    let other = SmtScriptSource::new(b"").check_identity(8);
    assert!(decode(&bytes, LIMITS, Some(&other)).is_err());
}

#[test]
fn a_model_has_the_specified_bytes() {
    let result = CheckResult::Invalid {
        model: ergodis_ufidl::ModelCertificate::narrow(vec![0, -2]),
        stats: CheckStats::default(),
    };
    let bytes = encode(&result, SmtAnswer::Sat);
    let header = 64 + 16;
    let mut payload = vec![1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 9];
    payload.resize(48, 0);
    payload[40] = 2;
    payload.extend(0i64.to_le_bytes());
    payload.extend((-2i64).to_le_bytes());
    assert_eq!(&bytes[header..], &payload[..]);
    assert_eq!(&bytes[64..79], b"smt-check.le.v1");
}

#[test]
fn shapes_without_a_dense_form_and_corrupt_payloads_are_refused() {
    let source = SmtScriptSource::new(b"");
    let mut buffer = Vec::new();
    let cycle = CheckResult::Valid {
        proof: UnsatProof::NegativeCycle {
            congruences: vec![],
            edges: vec![],
        },
        stats: CheckStats::default(),
    };
    let disjunction = CheckResult::Valid {
        proof: UnsatProof::CdclTheory {
            lemmas: vec![],
            splits: vec![SplitKind::Disjunction { disjuncts: vec![] }],
            rup_clauses: vec![],
        },
        stats: CheckStats::default(),
    };
    for result in [&cycle, &disjunction] {
        let payload = SmtCheckPayload::new(&source, 0, Some(SmtAnswer::Unsat), Some(result));
        assert!(publish_into(&mut buffer, &payload, || ()).is_err());
    }
    let wide = CheckResult::Invalid {
        model: ergodis_ufidl::ModelCertificate {
            values: vec![0, 0],
            wide: vec![(1, num_bigint::BigInt::from(u64::MAX))],
        },
        stats: CheckStats::default(),
    };
    let payload = SmtCheckPayload::new(&source, 0, Some(SmtAnswer::Sat), Some(&wide));
    assert!(publish_into(&mut buffer, &payload, || ()).is_err());
    let bytes = encode(&every_shape(), SmtAnswer::Unsat);
    let body = 80;
    // Version, answer, body kind, reserved word, the reserved count word,
    // and the first row's denominator, which makes 3/7 into 6/14.
    let first_row = body + 80 + 2 * 12 + 8 * 24 + 2 * 8;
    for (offset, value) in [
        (body, 2u8),
        (body + 4, 7),
        (body + 8, 1),
        (body + 12, 1),
        (body + 76, 1),
        (first_row + 16, 14),
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset] = value;
        if offset == first_row + 16 {
            corrupt[first_row + 8] = 6;
        }
        assert!(decode(&corrupt, LIMITS, None).is_err(), "offset {offset}");
    }
    assert!(decode(&bytes[..bytes.len() - 4], LIMITS, None).is_err());
}

#[test]
fn warm_encoding_through_the_output_window_does_not_allocate() {
    let result = every_shape();
    let source = SmtScriptSource::new(b"");
    let mut buffer = Vec::new();
    let payload = SmtCheckPayload::new(&source, 0, Some(SmtAnswer::Unsat), Some(&result));
    publish_into(&mut buffer, &payload, || ()).unwrap();
    for _ in 0..3 {
        let (_, events) = measure_allocations(|| {
            let guard = HotLoopAllocationGuard::enter();
            let payload = SmtCheckPayload::new(&source, 0, Some(SmtAnswer::Unsat), Some(&result));
            publish_into(&mut buffer, &payload, move || drop(guard)).unwrap();
        });
        assert_eq!(events.allocations + events.reallocations, 0);
    }
}

#[test]
fn the_smt_command_writes_one_dense_file_per_check_into_an_existing_directory() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("script.smt2");
    std::fs::write(&input, SCRIPT).unwrap();
    let out = directory.path().join("dense");
    let missing = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["smt", "--dense-out"])
        .arg(&out)
        .arg("--input")
        .arg(&input)
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("not an existing directory"));
    std::fs::create_dir(&out).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["smt", "--check-time", "--dense-out"])
        .arg(&out)
        .arg("--input")
        .arg(&input)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(" emit_ns="), "{stderr}");
    let seen = run(SCRIPT, SmtOptions::default());
    assert_eq!(seen.len(), 8);
    for (index, s) in seen.iter().enumerate() {
        let bytes = std::fs::read(out.join(format!("check-{index}.dense"))).unwrap();
        assert_eq!(bytes, s.bytes, "check {index}");
    }
}

/// An artifact written field by field from the specification: one lemma
/// with one difference premise, one congruence step and one wide-multiplier
/// row, one linear split and one clause. The row's multiplier has numerator
/// limbs `num`, denominator limbs `den` and multiplier form `form`.
fn golden(num: &[u64], den: &[u64], form: u32) -> Vec<u8> {
    let mut p = Vec::new();
    let w32 =
        |p: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| p.extend(v.to_le_bytes()));
    let w64 = |p: &mut Vec<u8>, v: u64| p.extend(v.to_le_bytes());
    let limbs = (num.len() + den.len()) as u32;
    w32(&mut p, &[1, 2, 3, 0]); // version, unsat, refutation, reserved
    w64(&mut p, 9); // check index
    w32(&mut p, &[0, 0, 0, 0]); // counters
    w32(&mut p, &[1, 1, 1, 1, 1, 1, 2, limbs, 2, 0]); // counts, reserved
    w32(&mut p, &[1, 1, 1]); // lemma: one premise, step and row
    w32(&mut p, &[0, 1, 2, 0]); // premise 1 - 2 <= -1
    w64(&mut p, -1i64 as u64);
    w32(&mut p, &[3, 4]); // congruence step
    w64(&mut p, -3i64 as u64); // row bound, limb counts, one entry, form
    w64(&mut p, num.len() as u64);
    w64(&mut p, den.len() as u64);
    w32(&mut p, &[1, form]);
    w32(&mut p, &[1, 0, 0, 1]); // linear split with one entry at floor 5
    w64(&mut p, 5);
    w32(&mut p, &[2]); // clause length
    w32(&mut p, &[1]); // row entry (1, 1)
    w64(&mut p, 1);
    w32(&mut p, &[2]); // split entry (2, 3)
    w64(&mut p, 3);
    num.iter().chain(den).for_each(|&l| w64(&mut p, l));
    w32(&mut p, &[7, 4]); // clause literals
    let mut a = Vec::new();
    w32(&mut a, &[1]);
    a.extend(b"ERGDENS\0");
    w32(&mut a, &[80, 15, 0]);
    w64(&mut a, p.len() as u64);
    a.extend(SmtScriptSource::new(b"").check_identity(9));
    a.extend(b"smt-check.le.v1\0");
    a.extend(p);
    a
}

#[test]
fn a_refutation_has_the_specified_bytes() {
    let wide = (BigInt::from(1u8) << 64) + BigInt::from(1u8);
    let result = CheckResult::Valid {
        proof: UnsatProof::CdclTheory {
            lemmas: vec![TheoryLemma {
                premises: vec![Atom::DiffLe {
                    lhs: 1,
                    rhs: 2,
                    bound: -1,
                }],
                proof: UnsatProof::Farkas {
                    congruences: vec![CongruenceStep { lhs: 3, rhs: 4 }],
                    terms: vec![row(vec![(1, 1)], ExactRat::from_big(wide, BigInt::from(3)))],
                },
            }],
            splits: vec![SplitKind::LinearBranch {
                terms: vec![(2, 3)],
                floor: 5,
            }],
            rup_clauses: vec![vec![7, 4]],
        },
        stats: CheckStats::default(),
    };
    let bytes = golden(&[1, 1], &[3], 1);
    assert_eq!(bytes.len(), 80 + 240);
    assert_eq!(encode(&result, SmtAnswer::Unsat), bytes);
    assert_eq!(
        decode(&bytes, LIMITS, None).unwrap().certificate,
        Some(result)
    );
}

#[test]
fn hostile_refutations_are_refused() {
    let base = golden(&[1, 1], &[3], 1);
    let patch = |offset: usize, value: u32| {
        let mut bytes = base.clone();
        bytes[80 + offset..80 + offset + 4].copy_from_slice(&value.to_le_bytes());
        bytes
    };
    // Each case names the check that refuses it, so removing that check
    // fails this test.
    let cases = [
        (patch(40, u32::MAX), "Truncated"),
        (patch(80, 2), r#"NonCanonical("SMT lemma table")"#),
        (patch(180, 3), r#"NonCanonical("SMT clause lengths")"#),
        (patch(64, 3), r#"NonCanonical("SMT entry pool")"#),
        (patch(68, 4), r#"NonCanonical("SMT limb pool")"#),
        (patch(104, 1), r#"NonCanonical("SMT premise atom")"#),
        (
            golden(&[1, 1], &[3], 3),
            r#"NonCanonical("SMT multiplier form")"#,
        ),
        (
            golden(&[5], &[3], 1),
            r#"NonCanonical("SMT multiplier not canonical")"#,
        ),
        (
            golden(&[1, 0], &[3], 1),
            r#"NonCanonical("SMT multiplier limbs")"#,
        ),
        (
            golden(&[0, 3], &[3], 1),
            r#"NonCanonical("SMT multiplier not in lowest terms")"#,
        ),
    ];
    for (bytes, expected) in cases {
        let error = decode(&bytes, LIMITS, None).unwrap_err();
        assert_eq!(format!("{error:?}"), expected);
    }
}

#[test]
fn records_crossing_the_staging_boundary_round_trip() {
    // 12-byte entries and 24-byte atoms put records across every 4096-byte
    // stage boundary of a payload of tens of kilobytes.
    let lemma = |k: u32| TheoryLemma {
        premises: vec![
            Atom::LinearLe {
                terms: (0..7).map(|t| (k + t, i64::from(t) - 3)).collect(),
                bound: i64::from(k),
            },
            Atom::DiffLe {
                lhs: k,
                rhs: k + 1,
                bound: -1,
            },
        ],
        proof: UnsatProof::Farkas {
            congruences: vec![CongruenceStep { lhs: k, rhs: k + 2 }],
            terms: vec![row(
                vec![(k, 1), (k + 1, -2)],
                ExactRat::from_ratio_i128(1, 3),
            )],
        },
    };
    let result = CheckResult::Valid {
        proof: UnsatProof::CdclTheory {
            lemmas: (0..300).map(lemma).collect(),
            splits: vec![SplitKind::Trichotomy { lhs: 1, rhs: 2 }],
            rup_clauses: (0..300).map(|k| vec![k, k + 1, k + 2]).collect(),
        },
        stats: CheckStats::default(),
    };
    let source = SmtScriptSource::new(b"");
    let payload = SmtCheckPayload::new(&source, 9, Some(SmtAnswer::Unsat), Some(&result));
    let bytes = encode(&result, SmtAnswer::Unsat);
    assert!(bytes.len() > 40_000, "{}", bytes.len());
    let expected = ergodis_certificate_codec::artifact_bytes(&payload).unwrap();
    assert_eq!(bytes.len() as u64, expected);
    assert_eq!(
        decode(&bytes, LIMITS, None).unwrap().certificate,
        Some(result)
    );
}

#[test]
fn a_model_beyond_64_bits_has_no_file_and_its_error_follows_the_scripts() {
    let directory = tempfile::tempdir().unwrap();
    let run = |script: &str| {
        let out = tempfile::tempdir_in(directory.path()).unwrap();
        let input = out.path().join("script.smt2");
        std::fs::write(&input, script).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(["smt", "--dense-out"])
            .arg(out.path())
            .arg("--input")
            .arg(&input)
            .output()
            .unwrap();
        let files: Vec<bool> = (0..3)
            .map(|i| out.path().join(format!("check-{i}.dense")).exists())
            .collect();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        (output.status.code(), stdout, stderr, files)
    };
    // The wide model of check 1 has no file; checks 0 and 2 have theirs.
    let wide = "(declare-const x Int)(assert (> x 3))(check-sat)
                (push 1)(assert (> x 99999999999999999999))(check-sat)(pop 1)(check-sat)";
    let (code, stdout, stderr, files) = run(wide);
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "sat\nsat\nsat\n");
    assert!(stderr.starts_with("error[dense-wide-model]: "), "{stderr}");
    assert_eq!(files, [true, false, true]);
    // A later mistake of the script comes first, then the dense error.
    let mistaken = "(declare-const x Int)(assert (> x 99999999999999999999))(check-sat)
                    (assert (> y 0))";
    let (code, stdout, stderr, files) = run(mistaken);
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "sat\n");
    assert!(stderr.starts_with("error[unknown-symbol]: "), "{stderr}");
    assert!(stderr.contains("error[dense-wide-model]: "), "{stderr}");
    assert_eq!(files, [false, false, false]);
}
