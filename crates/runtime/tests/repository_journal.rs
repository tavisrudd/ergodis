use ergodis_runtime::{
    repository::*,
    repository_journal::{Error as JournalError, Journal, Request, MAX_COMMAND_BYTES},
    run_bundle::{Bundle, BundleLimits},
    run_record::*,
};

fn id(n: u32) -> RunId {
    format!("01900000-0000-7000-8000-{n:012}").parse().unwrap()
}
fn image() -> (Journal, RunRecord) {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../../../wasm/tests/fixtures/bundles.json")).unwrap();
    let bytes: Vec<u8> = serde_json::from_value(fixtures["supported"].clone()).unwrap();
    let parsed = Bundle::parse(&bytes, BundleLimits::default()).unwrap();
    let record = parsed.records().next().unwrap().1.clone();
    let mut journal = Journal::new(id(90));
    journal.publish_bundle(&bytes).unwrap();
    let before = journal.as_bytes().to_vec();
    journal.publish_bundle(&bytes).unwrap();
    assert_eq!(
        before,
        journal.as_bytes(),
        "upload retry is byte-idempotent"
    );
    (journal, record)
}
fn apply(journal: &mut Journal, n: u32, command: Command) -> Receipt {
    journal
        .apply_json(
            &serde_json::to_string(&Request {
                request: RequestId(id(n)),
                command,
            })
            .unwrap(),
        )
        .unwrap()
}
fn reload(journal: &Journal) -> Journal {
    Journal::from_bytes(journal.as_bytes()).unwrap()
}
fn options() -> ProjectionOptions {
    ProjectionOptions {
        system_metadata: true,
        annotations: true,
    }
}

#[test]
fn reload_preserves_receipts_fences_reservations_and_sidecars() {
    let (mut journal, record) = image();
    let create = Command::Create {
        run: record.run_id(),
        initial: record.id(),
        limit: Budget {
            logical: u64::MAX,
            physical: u64::MAX,
        },
    };
    let first = apply(&mut journal, 1, create.clone());
    journal = reload(&journal);
    let before = journal.as_bytes().to_vec();
    let retry = apply(&mut journal, 1, create);
    assert!(retry.replayed);
    assert_eq!(first.reply, retry.reply);
    assert_eq!(before, journal.as_bytes());
    let acquisition = Command::Acquire {
        run: record.run_id(),
        expected_revision: 0,
        spec: record.spec(),
        attempt: AttemptId(id(2)),
        replace_owner: false,
    };
    let Reply::Acquired { lease, .. } = apply(&mut journal, 2, acquisition.clone()).reply else {
        panic!()
    };
    journal = reload(&journal);
    apply(
        &mut journal,
        3,
        Command::Reserve {
            lease,
            expected_revision: 1,
            work: Budget {
                logical: 5,
                physical: 8,
            },
        },
    );
    journal = reload(&journal);
    apply(
        &mut journal,
        4,
        Command::Acquire {
            run: record.run_id(),
            expected_revision: 2,
            spec: record.spec(),
            attempt: AttemptId(id(4)),
            replace_owner: true,
        },
    );
    journal = reload(&journal);
    assert!(
        apply(&mut journal, 2, acquisition).replayed,
        "old reply does not renew the lease"
    );
    let before = journal.as_bytes().to_vec();
    let stale = serde_json::to_string(&Request {
        request: RequestId(id(5)),
        command: Command::Reserve {
            lease,
            expected_revision: 3,
            work: Budget {
                logical: 1,
                physical: 1,
            },
        },
    })
    .unwrap();
    assert!(journal
        .apply_json(&stale)
        .unwrap_err()
        .to_string()
        .contains("fence"));
    assert_eq!(before, journal.as_bytes());
    apply(
        &mut journal,
        6,
        Command::Annotate {
            run: record.run_id(),
            target: record.id(),
            key: id(6),
            expected_version: None,
            value: Sidecar {
                schema: 999,
                text: "saved note".into(),
                author: "user".into(),
            },
        },
    );
    let snapshot = journal.snapshot(options());
    let recovered = reload(&journal).snapshot(options());
    assert_eq!(snapshot, recovered);
    assert_eq!(
        recovered.runs[0].charged,
        Budget {
            logical: 5,
            physical: 8
        }
    );
    assert_eq!(
        recovered.attempts[0].attempt.state,
        AttemptState::Interrupted
    );
    assert_eq!(
        recovered.annotations[0].versions[0].value.text,
        "saved note"
    );
    assert_eq!(
        recovered.persistence,
        Persistence::Volatile,
        "replay bytes alone do not establish durability"
    );
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json["runs"][0]["limit"]["logical"], u64::MAX.to_string());
    assert_eq!(
        Bundle::parse(&journal.export_bundle().unwrap(), BundleLimits::default())
            .unwrap()
            .records()
            .count(),
        1
    );
}

#[test]
fn partial_publication_failed_commands_and_request_conflicts_survive_reload() {
    let (mut journal, record) = image();
    let create = Command::Create {
        run: record.run_id(),
        initial: record.id(),
        limit: Budget {
            logical: 1,
            physical: 1,
        },
    };
    apply(&mut journal, 1, create.clone());
    let request = Request {
        request: RequestId(id(1)),
        command: Command::Create {
            run: id(99),
            initial: record.id(),
            limit: Budget {
                logical: 1,
                physical: 1,
            },
        },
    };
    journal = reload(&journal);
    let before = journal.as_bytes().to_vec();
    assert!(journal
        .apply_json(&serde_json::to_string(&request).unwrap())
        .unwrap_err()
        .to_string()
        .contains("reused"));
    assert_eq!(before, journal.as_bytes());
    assert!(apply(&mut journal, 1, create).replayed);
}

#[test]
fn corrupt_truncated_and_forged_images_reject() {
    let (journal, _) = image();
    for size in [0, 8, 27, 28, 59, journal.as_bytes().len() - 1] {
        assert!(Journal::from_bytes(&journal.as_bytes()[..size]).is_err());
    }
    let mut corrupt = journal.as_bytes().to_vec();
    corrupt[30] ^= 1;
    assert!(Journal::from_bytes(&corrupt).is_err());
    // Rehashing malformed framing still fails the semantic/frame checks.
    use sha2::{Digest, Sha256};
    let end = corrupt.len() - 32;
    corrupt[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    let hash = Sha256::digest(&corrupt[..end]);
    corrupt[end..].copy_from_slice(&hash);
    assert!(Journal::from_bytes(&corrupt).is_err());
}

#[test]
fn json_boundaries_reject_lossy_counters_bad_ids_and_oversize() {
    let (mut journal, record) = image();
    let valid = serde_json::to_value(Request {
        request: RequestId(id(1)),
        command: Command::Create {
            run: record.run_id(),
            initial: record.id(),
            limit: Budget {
                logical: u64::MAX,
                physical: 0,
            },
        },
    })
    .unwrap();
    for wrong in [
        serde_json::json!(9007199254740992u64),
        serde_json::json!("01"),
        serde_json::json!("18446744073709551616"),
    ] {
        let mut value = valid.clone();
        value["command"]["Create"]["limit"]["logical"] = wrong;
        assert!(journal.apply_json(&value.to_string()).is_err());
    }
    let mut bad_id = valid.clone();
    bad_id["request"] = serde_json::json!("01900000-0000-4000-8000-000000000001");
    assert!(journal.apply_json(&bad_id.to_string()).is_err());
    assert!(journal.apply_json(&" ".repeat(16385)).is_err());
    assert_eq!(journal.snapshot(options()).revision, 0);
}

#[test]
fn canonical_request_size_keeps_the_journal_reloadable() {
    for canonical_len in [
        MAX_COMMAND_BYTES - 1,
        MAX_COMMAND_BYTES,
        MAX_COMMAND_BYTES + 1,
    ] {
        let (mut journal, record) = image();
        apply(
            &mut journal,
            1,
            Command::Create {
                run: record.run_id(),
                initial: record.id(),
                limit: Budget {
                    logical: 0,
                    physical: 0,
                },
            },
        );
        let mut request = Request {
            request: RequestId(id(2)),
            command: Command::Annotate {
                run: record.run_id(),
                target: record.id(),
                key: id(3),
                expected_version: None,
                value: Sidecar {
                    schema: 1,
                    text: "\0".repeat(2600),
                    author: String::new(),
                },
            },
        };
        let initial = serde_json::to_string(&request).unwrap().len();
        let Command::Annotate { value, .. } = &mut request.command else {
            unreachable!()
        };
        value.text.push_str(&"x".repeat(canonical_len - initial));
        let canonical = serde_json::to_string(&request).unwrap();
        assert_eq!(canonical.len(), canonical_len);
        // Compact UUIDs grow by twelve hyphens during canonical serialization.
        let wire = canonical.replace('-', "");
        assert_eq!(wire.len(), canonical_len - 12);
        assert!(wire.len() <= MAX_COMMAND_BYTES);
        let before_snapshot = journal.snapshot(options());
        let before_image = journal.as_bytes().to_vec();
        let result = journal.apply_json(&wire);
        let restored = Journal::from_bytes(journal.as_bytes());
        assert!(
            restored.is_ok(),
            "wire bytes={}, canonical bytes={}, accepted={}, reload error={:?}",
            wire.len(),
            canonical.len(),
            result.is_ok(),
            restored.err()
        );
        if canonical_len > MAX_COMMAND_BYTES {
            assert!(matches!(result, Err(JournalError::Bounds)));
            assert_eq!(journal.snapshot(options()), before_snapshot);
            assert_eq!(journal.as_bytes(), before_image);
            assert_eq!(reload(&journal).snapshot(options()), before_snapshot);
            // Refusal must not reserve the request ID or mutate sidecar history.
            let Command::Annotate { value, .. } = &mut request.command else {
                unreachable!()
            };
            value.text = "within the replay limit".into();
            let receipt = journal
                .apply_json(&serde_json::to_string(&request).unwrap())
                .unwrap();
            assert!(!receipt.replayed);
        } else {
            let receipt = result.unwrap();
            assert!(!receipt.replayed);
            assert_eq!(journal.snapshot(options()).annotations[0].versions.len(), 1);
            let accepted_image = journal.as_bytes().to_vec();
            let retry = journal.apply_json(&wire).unwrap();
            assert!(retry.replayed);
            assert_eq!(retry.reply, receipt.reply);
            assert_eq!(journal.as_bytes(), accepted_image);
        }
        assert_eq!(
            reload(&journal).snapshot(options()),
            journal.snapshot(options())
        );
    }
}
