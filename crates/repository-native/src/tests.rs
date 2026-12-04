use super::*;
use ergodis_runtime::{
    repository::*,
    repository_journal::Request,
    run_bundle::{Bundle, BundleLimits},
    run_record::RunRecord,
};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command as Process, Stdio},
};

fn id(n: u32) -> RunId {
    format!("01900000-0000-7000-8000-{n:012}").parse().unwrap()
}
fn request(n: u32, command: Command) -> String {
    serde_json::to_string(&Request {
        request: RequestId(id(n)),
        command,
    })
    .unwrap()
}
fn fixture() -> (Vec<u8>, RunRecord) {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../../../wasm/tests/fixtures/bundles.json")).unwrap();
    let bytes: Vec<u8> = serde_json::from_value(fixtures["supported"].clone()).unwrap();
    let record = Bundle::parse(&bytes, BundleLimits::default())
        .unwrap()
        .records()
        .next()
        .unwrap()
        .1
        .clone();
    (bytes, record)
}
fn directory() -> tempfile::TempDir {
    let parent =
        PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache/ergodis/repository-tests");
    fs::create_dir_all(&parent).unwrap();
    tempfile::tempdir_in(parent).unwrap()
}
fn setup() -> (tempfile::TempDir, FilesystemRepository, RunRecord, String) {
    let directory = directory();
    let repo = FilesystemRepository::create(directory.path().join("repository"), id(90)).unwrap();
    let (bytes, record) = fixture();
    repo.publish(&bytes).unwrap();
    let create = request(
        1,
        Command::Create {
            run: record.run_id(),
            initial: record.id(),
            limit: Budget {
                logical: 20,
                physical: 30,
            },
        },
    );
    repo.apply_json(&create).unwrap();
    (directory, repo, record, create)
}
fn acquire(record: &RunRecord, n: u32, revision: u64, replace_owner: bool) -> String {
    request(
        n,
        Command::Acquire {
            run: record.run_id(),
            expected_revision: revision,
            spec: record.spec(),
            attempt: AttemptId(id(n)),
            replace_owner,
        },
    )
}
fn snapshot(repo: &FilesystemRepository) -> RepositorySnapshot {
    repo.snapshot(ProjectionOptions::default()).unwrap()
}

#[test]
fn native_matches_portable_trace_and_reloads_exact_receipts() {
    let (_dir, repo, record, create) = setup();
    let (bytes, _) = fixture();
    let mut portable = Journal::new(id(90));
    portable.publish_bundle(&bytes).unwrap();
    portable.apply_json(&create).unwrap();
    let mut compare = |json: &str| {
        let first = portable.apply_json(json).unwrap();
        let native = repo.apply_json(json).unwrap();
        assert_eq!(first.reply, native.reply);
        assert_eq!(first.replayed, native.replayed);
        let recovered = FilesystemRepository::open(&repo.root).unwrap();
        let mut view = snapshot(&recovered);
        assert_eq!(view.persistence, Persistence::RestartPersistent);
        view.persistence = Persistence::Volatile;
        assert_eq!(portable.snapshot(ProjectionOptions::default()), view);
        native
    };
    let Reply::Acquired { lease, .. } = compare(&acquire(&record, 2, 0, false)).reply else {
        panic!()
    };
    let reserve = request(
        4,
        Command::Reserve {
            lease,
            expected_revision: 1,
            work: Budget {
                logical: 5,
                physical: 8,
            },
        },
    );
    compare(&reserve);
    compare(&reserve);
    compare(&acquire(&record, 5, 2, true));
    compare(&create);
    let before = snapshot(&repo);
    assert!(repo
        .apply_json(&request(
            6,
            Command::Reserve {
                lease,
                expected_revision: 3,
                work: Budget {
                    logical: 1,
                    physical: 1
                }
            }
        ))
        .unwrap_err()
        .to_string()
        .contains("fence"));
    assert_eq!(before, snapshot(&repo));
    assert_eq!(
        before.runs[0].charged,
        Budget {
            logical: 5,
            physical: 8
        }
    );
    assert_eq!(before.attempts[0].attempt.state, AttemptState::Interrupted);
    let reopened = FilesystemRepository::open(&repo.root).unwrap();
    assert_eq!(
        repo.export_bundle().unwrap(),
        reopened.export_bundle().unwrap()
    );
}

fn spawn_child(root: &Path, command: &str, scenario: &str) -> Child {
    Process::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::child", "--nocapture"])
        .env("ERGODIS_REPOSITORY_CHILD", scenario)
        .env("ERGODIS_REPOSITORY_ROOT", root)
        .env("ERGODIS_REPOSITORY_COMMAND", command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}
fn ready(child: &mut Child) {
    let stdout = child.stdout.take().unwrap();
    let mut found = false;
    for line in BufReader::new(stdout).lines().take(20) {
        if line.unwrap().contains("REPOSITORY_READY") {
            found = true;
            break;
        }
    }
    assert!(found, "child failed to reach the publication checkpoint");
}

#[test]
fn independent_processes_have_one_writer_winner() {
    let (_dir, repo, record, _) = setup();
    let mut a = spawn_child(&repo.root, &acquire(&record, 2, 0, false), "race");
    let mut b = spawn_child(&repo.root, &acquire(&record, 3, 0, false), "race");
    ready(&mut a);
    ready(&mut b);
    a.stdin.take().unwrap().write_all(b"go\n").unwrap();
    b.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let mut codes = [
        a.wait().unwrap().code().unwrap(),
        b.wait().unwrap().code().unwrap(),
    ];
    codes.sort();
    assert_eq!(codes, [0, 4]);
    assert_eq!(snapshot(&repo).runs[0].revision, 1);
}

#[test]
fn process_kill_at_each_publication_step_recovers_atomic_state() {
    for (stage, published) in [
        ("Candidate", false),
        ("Written", false),
        ("Synced", false),
        ("Replaced", true),
        ("Durable", true),
    ] {
        let (_dir, repo, record, _) = setup();
        let command = acquire(&record, 2, 0, false);
        let mut child = spawn_child(&repo.root, &command, stage);
        ready(&mut child);
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let reopened = FilesystemRepository::open(&repo.root).unwrap();
        assert_eq!(
            snapshot(&reopened).runs[0].revision,
            u64::from(published),
            "{stage}"
        );
        let retry = reopened.apply_json(&command).unwrap();
        assert_eq!(retry.replayed, published, "{stage}");
        assert_eq!(snapshot(&reopened).runs[0].revision, 1);
    }
}

#[test]
fn io_failures_reject_or_report_uncertainty_and_keep_exact_retry() {
    for stage in [
        Stage::Candidate,
        Stage::Written,
        Stage::Synced,
        Stage::Replaced,
        Stage::Durable,
    ] {
        let (_dir, repo, record, _) = setup();
        let command = acquire(&record, 2, 0, false);
        let failure = repo
            .apply_with(&command, |current| {
                if current == stage {
                    Err(io::Error::from_raw_os_error(libc::ENOSPC))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        let published = matches!(stage, Stage::Replaced | Stage::Durable);
        assert_eq!(matches!(failure, super::Error::Uncertain(_)), published);
        assert_eq!(repo.apply_json(&command).unwrap().replayed, published);
    }
}

#[test]
fn absent_corrupt_oversize_and_unsafe_paths_never_reinitialize() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let (dir, repo, _, _) = setup();
    assert!(FilesystemRepository::create(&repo.root, id(91)).is_err());
    symlink(&repo.root, dir.path().join("alias")).unwrap();
    assert!(FilesystemRepository::open(dir.path().join("alias")).is_err());
    let image_path = repo.root.join("state.ergrep");
    let bytes = fs::read(&image_path).unwrap();
    fs::write(&image_path, b"bad").unwrap();
    assert!(FilesystemRepository::open(&repo.root).is_err());
    let image_file = OpenOptions::new().write(true).open(&image_path).unwrap();
    image_file.set_len(MAX_JOURNAL_BYTES as u64 + 1).unwrap();
    assert!(FilesystemRepository::open(&repo.root).is_err());
    fs::write(&image_path, &bytes).unwrap();
    fs::set_permissions(&image_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(FilesystemRepository::open(&repo.root).is_err());
    fs::set_permissions(&image_path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&image_path).unwrap();
    assert!(FilesystemRepository::open(&repo.root).is_err());
    assert!(!image_path.exists());
}

// Spawned by process tests only; ordinary test discovery performs no action.
#[test]
fn child() {
    let Ok(scenario) = std::env::var("ERGODIS_REPOSITORY_CHILD") else {
        return;
    };
    let repo =
        FilesystemRepository::open(std::env::var_os("ERGODIS_REPOSITORY_ROOT").unwrap()).unwrap();
    let command = std::env::var("ERGODIS_REPOSITORY_COMMAND").unwrap();
    if scenario == "race" {
        println!("REPOSITORY_READY");
        io::stdout().flush().unwrap();
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        std::process::exit(if repo.apply_json(&command).is_ok() {
            0
        } else {
            4
        });
    }
    repo.apply_with(&command, |stage| {
        if format!("{stage:?}") == scenario {
            println!("REPOSITORY_READY");
            io::stdout().flush().unwrap();
            loop {
                std::thread::park();
            } // Parent SIGKILLs this exact owned child.
        }
        Ok(())
    })
    .unwrap();
    panic!("unrecognized crash checkpoint");
}
