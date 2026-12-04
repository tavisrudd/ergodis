use ergodis_contract::SearchMode;
use ergodis_runtime::repository::*;
use ergodis_runtime::run_bundle::{Bundle, BundleEntry, BundleLimits};
use ergodis_runtime::run_record::{ContentRef, ReferenceKind, RunId, RunRecord, RunSpec};

fn id(n: u64) -> RunId {
    format!("01900000-0000-7000-8000-{n:012}").parse().unwrap()
}
fn req(n: u64) -> RequestId {
    RequestId(id(n))
}
fn budget(logical: u64, physical: u64) -> Budget {
    Budget { logical, physical }
}
fn frame(entries: &[BundleEntry<'_>]) -> Vec<u8> {
    Bundle::encode(entries, BundleLimits::default()).unwrap()
}

struct Fixture {
    spec: RunSpec,
    start: RunRecord,
    updates: [RunRecord; 2],
    full: Vec<u8>,
}
fn fixture() -> Fixture {
    let refs: Vec<_> = [
        ReferenceKind::Model,
        ReferenceKind::Query,
        ReferenceKind::Representation,
        ReferenceKind::Semantics,
        ReferenceKind::SourceState,
        ReferenceKind::Event,
    ]
    .iter()
    .map(|kind| ContentRef::new(*kind, "opaque", b"input").unwrap())
    .collect();
    let spec = RunSpec::new(
        SearchMode::ProofGenerating,
        refs[0].clone(),
        refs[1].clone(),
        refs[2].clone(),
        refs[3].clone(),
        vec![],
    )
    .unwrap();
    let start = RunRecord::start(id(1), &spec, refs[4].clone(), None, vec![]).unwrap();
    let a = RunRecord::update(&start, refs[4].clone(), refs[5].clone(), None, vec![]).unwrap();
    let b = RunRecord::update(
        &start,
        refs[4].clone(),
        refs[5].clone(),
        Some(ContentRef::new(ReferenceKind::Snapshot, "opaque", b"input").unwrap()),
        vec![],
    )
    .unwrap();
    let snapshot = ContentRef::new(ReferenceKind::Snapshot, "opaque", b"input").unwrap();
    let mut entries = vec![
        BundleEntry::Spec(&spec),
        BundleEntry::Record(&start),
        BundleEntry::Blob(&snapshot, b"input"),
    ];
    for r in &refs {
        entries.push(BundleEntry::Blob(r, b"input"));
    }
    Fixture {
        full: frame(&entries),
        spec,
        start,
        updates: [a, b],
    }
}
fn create<R: RunRepository>(repo: &mut R, f: &Fixture) {
    repo.publish_bundle(&f.full).unwrap();
    repo.apply(
        req(1),
        Command::Create {
            run: id(1),
            initial: f.start.id(),
            limit: budget(10, 20),
        },
    )
    .unwrap();
}
fn acquire<R: RunRepository>(repo: &mut R, f: &Fixture, n: u64, replace_owner: bool) -> Lease {
    let view = repo.run(id(1)).unwrap();
    match repo
        .apply(
            req(n),
            Command::Acquire {
                run: id(1),
                expected_revision: view.revision,
                spec: f.spec.id(),
                attempt: AttemptId(id(n)),
                replace_owner,
            },
        )
        .unwrap()
        .reply
    {
        Reply::Acquired { lease, .. } => lease,
        _ => panic!("expected lease"),
    }
}

// Reusable against a future adapter factory with an isolated empty repository.
fn publication_contract<R: RunRepository>(mut repo: R) {
    let f = fixture();
    repo.publish_bundle(&frame(&[BundleEntry::Record(&f.start)]))
        .unwrap();
    let command = Command::Create {
        run: id(1),
        initial: f.start.id(),
        limit: budget(10, 20),
    };
    assert_eq!(repo.apply(req(1), command.clone()), Err(Error::Missing));
    assert!(repo.run(id(1)).is_none());
    // Staged orphan survives; publishing the missing closure makes retry possible.
    assert_eq!(repo.record(f.start.id()).unwrap(), f.start);
    repo.publish_bundle(&f.full).unwrap();
    repo.publish_bundle(&f.full).unwrap();
    assert!(repo.content(f.spec.model()).is_some());
    assert_eq!(repo.specification(f.spec.id()).unwrap(), f.spec);
    let first = repo.apply(req(1), command.clone()).unwrap();
    let retry = repo.apply(req(1), command.clone()).unwrap();
    assert!(!first.replayed && retry.replayed);
    assert_eq!(first.reply, retry.reply);
    assert_eq!(repo.apply(req(2), command), Err(Error::RunCollision));
    assert_eq!(
        repo.apply(
            req(1),
            Command::Create {
                run: id(9),
                initial: f.start.id(),
                limit: budget(10, 20)
            }
        ),
        Err(Error::RequestConflict)
    );
}

#[test]
fn partial_publication_retries_and_duplicate_run_ids() {
    publication_contract(MemoryRepository::new(id(100)));
}

#[test]
fn memory_acknowledgements_explicitly_report_volatility() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    assert_eq!(repo.publish_bundle(&f.full).unwrap(), Persistence::Volatile);
    let command = Command::Create {
        run: id(1),
        initial: f.start.id(),
        limit: budget(1, 1),
    };
    assert_eq!(
        repo.apply(req(1), command.clone()).unwrap().persistence,
        Persistence::Volatile
    );
    assert_eq!(
        repo.apply(req(1), command).unwrap().persistence,
        Persistence::Volatile
    );
    assert_eq!(
        repo.snapshot(ProjectionOptions::default()).persistence,
        Persistence::Volatile
    );
}

#[test]
fn activation_and_head_races_have_one_winner_in_both_orders() {
    for order in [[0, 1], [1, 0]] {
        let mut repo = MemoryRepository::new(id(100));
        let f = fixture();
        create(&mut repo, &f);
        let commands = [20, 21].map(|n| Command::Acquire {
            run: id(1),
            expected_revision: 0,
            spec: f.spec.id(),
            attempt: AttemptId(id(n)),
            replace_owner: false,
        });
        let winner = repo
            .apply(req(20 + order[0] as u64), commands[order[0]].clone())
            .unwrap();
        assert_eq!(
            repo.apply(req(20 + order[1] as u64), commands[order[1]].clone()),
            Err(Error::Conflict)
        );
        let Reply::Acquired { lease, run } = winner.reply else {
            panic!()
        };
        for record in &f.updates {
            repo.publish_bundle(&frame(&[BundleEntry::Record(record)]))
                .unwrap();
        }
        let commit = |i: usize| Command::Commit {
            lease,
            expected_revision: run.revision,
            expected_head: run.head,
            record: f.updates[i].id(),
            physical_observed: 0,
            finish: false,
        };
        repo.apply(req(30), commit(order[0])).unwrap();
        assert_eq!(repo.apply(req(31), commit(order[1])), Err(Error::Conflict));
        assert_eq!(repo.run(id(1)).unwrap().head, f.updates[order[0]].id());
    }
}

#[test]
fn takeover_retains_ambiguous_charges_and_fences_late_writers() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    create(&mut repo, &f);
    let old = acquire(&mut repo, &f, 2, false);
    let reservation = Command::Reserve {
        lease: old,
        expected_revision: 1,
        work: budget(3, 8),
    };
    let receipt = repo.apply(req(3), reservation.clone()).unwrap();
    repo.apply(
        req(4),
        Command::Commit {
            lease: old,
            expected_revision: 2,
            expected_head: f.start.id(),
            record: f.start.id(),
            physical_observed: 2,
            finish: false,
        },
    )
    .unwrap();
    let new = acquire(&mut repo, &f, 5, true);
    let state = repo.run(id(1)).unwrap();
    assert_eq!(state.charged, budget(3, 8));
    let old_attempt = repo.attempt(id(1), AttemptId(id(2))).unwrap();
    assert_eq!(old_attempt.state, AttemptState::Interrupted);
    assert_eq!(old_attempt.physical_observed, 2);
    assert_eq!(old_attempt.reserved, budget(3, 8));
    // Lost acknowledgement replay neither charges twice nor renews a fence.
    assert_eq!(
        repo.apply(req(3), reservation.clone()).unwrap().reply,
        receipt.reply
    );
    assert_eq!(repo.apply(req(6), reservation), Err(Error::Fence));
    assert_eq!(
        repo.apply(
            req(7),
            Command::Commit {
                lease: old,
                expected_revision: state.revision,
                expected_head: state.head,
                record: state.head,
                physical_observed: 8,
                finish: true
            }
        ),
        Err(Error::Fence)
    );
    // Recovery repeats physical work with no new logical allocation.
    repo.apply(
        req(8),
        Command::Reserve {
            lease: new,
            expected_revision: state.revision,
            work: budget(0, 5),
        },
    )
    .unwrap();
    let state = repo.run(id(1)).unwrap();
    assert_eq!(state.charged, budget(3, 13));
    assert_eq!(
        repo.apply(
            req(9),
            Command::Reserve {
                lease: new,
                expected_revision: state.revision,
                work: budget(8, 0)
            }
        ),
        Err(Error::Budget)
    );
    assert_eq!(
        repo.apply(
            req(10),
            Command::Reserve {
                lease: new,
                expected_revision: state.revision,
                work: budget(0, 8)
            }
        ),
        Err(Error::Budget)
    );
    repo.apply(
        req(11),
        Command::Commit {
            lease: new,
            expected_revision: state.revision,
            expected_head: state.head,
            record: state.head,
            physical_observed: 5,
            finish: true,
        },
    )
    .unwrap();
    let end = repo.run(id(1)).unwrap();
    assert_eq!(end.charged, budget(3, 13));
    assert_eq!(end.owner, None);
}

#[test]
fn rejected_commit_changes_neither_head_nor_accounting() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    create(&mut repo, &f);
    let lease = acquire(&mut repo, &f, 2, false);
    repo.apply(
        req(3),
        Command::Reserve {
            lease,
            expected_revision: 1,
            work: budget(2, 4),
        },
    )
    .unwrap();
    let before = repo.run(id(1)).unwrap();
    let candidate = &f.updates[0];
    let command = Command::Commit {
        lease,
        expected_revision: before.revision,
        expected_head: before.head,
        record: candidate.id(),
        physical_observed: 3,
        finish: true,
    };
    assert_eq!(repo.apply(req(4), command.clone()), Err(Error::Missing));
    assert_eq!(repo.run(id(1)).unwrap(), before);
    assert_eq!(
        repo.attempt(id(1), AttemptId(id(2)))
            .unwrap()
            .physical_observed,
        0
    );
    repo.publish_bundle(&frame(&[BundleEntry::Record(candidate)]))
        .unwrap();
    repo.apply(req(4), command).unwrap();
    assert_eq!(repo.run(id(1)).unwrap().charged, before.charged);
}

#[test]
fn incompatible_restart_and_reused_attempt_are_rejected() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    create(&mut repo, &f);
    acquire(&mut repo, &f, 2, false);
    assert_eq!(
        repo.apply(
            req(3),
            Command::Acquire {
                run: id(1),
                expected_revision: 1,
                spec: f.start.id(),
                attempt: AttemptId(id(3)),
                replace_owner: true
            }
        ),
        Err(Error::Semantics)
    );
    assert_eq!(
        repo.apply(
            req(4),
            Command::Acquire {
                run: id(1),
                expected_revision: 1,
                spec: f.spec.id(),
                attempt: AttemptId(id(2)),
                replace_owner: true
            }
        ),
        Err(Error::AttemptCollision)
    );
    assert_eq!(
        repo.apply(
            req(5),
            Command::Acquire {
                run: id(1),
                expected_revision: 1,
                spec: f.spec.id(),
                attempt: AttemptId(id(5)),
                replace_owner: false
            }
        ),
        Err(Error::Owned)
    );
}

#[test]
fn notes_and_system_observations_are_versioned_without_changing_evidence() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    create(&mut repo, &f);
    let lease = acquire(&mut repo, &f, 2, false);
    let value = Sidecar {
        schema: 99,
        text: "unknown future metadata <script>".into(),
        author: "declared author".into(),
    };
    let note = |expected_version, value| Command::Annotate {
        run: id(1),
        target: f.start.id(),
        key: id(90),
        expected_version,
        value,
    };
    repo.apply(req(3), note(None, value.clone())).unwrap();
    assert_eq!(
        repo.apply(req(4), note(None, value.clone())),
        Err(Error::Conflict)
    );
    let correction = Sidecar {
        text: "correction".into(),
        ..value.clone()
    };
    repo.apply(req(4), note(Some(0), correction.clone()))
        .unwrap();
    let history = repo.sidecars(f.start.id(), id(90), false);
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].value, value);
    assert_eq!(history[1].value, correction);
    assert_eq!(repo.run(id(1)).unwrap().revision, 1); // notes do not steer execution
    let metadata = Command::SystemMetadata {
        lease,
        expected_revision: 1,
        target: f.start.id(),
        key: id(90),
        expected_version: None,
        value,
    };
    repo.apply(req(5), metadata).unwrap();
    assert_eq!(
        repo.sidecars(f.start.id(), id(90), true)[0].attempt,
        Some(AttemptId(id(2)))
    );
    assert_eq!(
        repo.record(f.start.id()).unwrap().encode(),
        f.start.encode()
    );
    acquire(&mut repo, &f, 6, true);
    let metadata = Command::SystemMetadata {
        lease,
        expected_revision: 3,
        target: f.start.id(),
        key: id(90),
        expected_version: Some(0),
        value: correction,
    };
    assert_eq!(repo.apply(req(7), metadata), Err(Error::Fence));
}

#[test]
fn leases_cannot_cross_repository_namespaces() {
    let f = fixture();
    let mut a = MemoryRepository::new(id(100));
    let mut b = MemoryRepository::new(id(101));
    create(&mut a, &f);
    create(&mut b, &f);
    let lease = acquire(&mut a, &f, 2, false);
    acquire(&mut b, &f, 2, false);
    assert_eq!(
        b.apply(
            req(3),
            Command::Reserve {
                lease,
                expected_revision: 1,
                work: budget(1, 1)
            }
        ),
        Err(Error::Fence)
    );
}

#[test]
fn catalog_snapshot_is_coherent_versioned_and_sidecars_are_opt_in() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    create(&mut repo, &f);
    let lease = acquire(&mut repo, &f, 2, false);
    repo.apply(
        req(3),
        Command::Reserve {
            lease,
            expected_revision: 1,
            work: budget(2, 6),
        },
    )
    .unwrap();
    let reservation_view = repo.snapshot(ProjectionOptions::default());
    assert_eq!(reservation_view.revision, 3);
    assert_eq!(
        reservation_view.runs[0].charged,
        reservation_view.attempts[0].attempt.reserved
    );
    let value = Sidecar {
        schema: 1,
        text: "private note".into(),
        author: "user".into(),
    };
    let note = Command::Annotate {
        run: id(1),
        target: f.start.id(),
        key: id(90),
        expected_version: None,
        value: value.clone(),
    };
    repo.apply(req(4), note.clone()).unwrap();
    repo.apply(req(4), note).unwrap();
    assert_eq!(repo.snapshot(ProjectionOptions::default()).revision, 4); // retry is not an event
    repo.apply(
        req(5),
        Command::SystemMetadata {
            lease,
            expected_revision: 2,
            target: f.start.id(),
            key: id(90),
            expected_version: None,
            value,
        },
    )
    .unwrap();
    let redacted = repo.snapshot(ProjectionOptions::default());
    assert!(redacted.annotations.is_empty() && redacted.system_metadata.is_empty());
    let included = repo.snapshot(ProjectionOptions {
        annotations: true,
        system_metadata: true,
    });
    assert_eq!(included.revision, 5);
    assert_eq!(included.annotations.len(), 1);
    assert_eq!(included.system_metadata.len(), 1);
    acquire(&mut repo, &f, 6, true);
    let after = repo.snapshot(ProjectionOptions::default());
    assert_eq!(after.revision, 6);
    assert_eq!(after.attempts[0].attempt.state, AttemptState::Interrupted);
    assert_eq!(
        reservation_view.attempts[0].attempt.state,
        AttemptState::Active
    ); // detached stable view
    assert_eq!(after.runs[0].charged, budget(2, 6));
}

#[test]
fn observations_are_monotone_bounded_and_never_refund_reservations() {
    let mut repo = MemoryRepository::new(id(100));
    let f = fixture();
    create(&mut repo, &f);
    let lease = acquire(&mut repo, &f, 2, false);
    repo.apply(
        req(3),
        Command::Reserve {
            lease,
            expected_revision: 1,
            work: budget(2, 4),
        },
    )
    .unwrap();
    let commit = |revision, observed| Command::Commit {
        lease,
        expected_revision: revision,
        expected_head: f.start.id(),
        record: f.start.id(),
        physical_observed: observed,
        finish: false,
    };
    repo.apply(req(4), commit(2, 3)).unwrap();
    let before = repo.snapshot(ProjectionOptions::default());
    assert_eq!(repo.apply(req(5), commit(3, 2)), Err(Error::Observation));
    assert_eq!(repo.apply(req(6), commit(3, 5)), Err(Error::Observation));
    assert_eq!(repo.snapshot(ProjectionOptions::default()), before);
    assert_eq!(before.runs[0].charged, budget(2, 4));
}
