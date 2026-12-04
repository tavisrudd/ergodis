use super::*;

fn key() -> ProposalIdempotencyKey {
    ProposalIdempotencyKey::new("session", 1, [3; 32]).unwrap()
}

#[test]
fn upload_is_streamed_published_and_replayed() {
    let temporary = tempfile::tempdir().unwrap();
    let run = temporary.path().join("run");
    fs::create_dir(&run).unwrap();
    let mut store = ProposalArtifactStore::create(&run, &run.join("artifacts")).unwrap();
    let session = "0123456789abcdef0123456789abcdef";
    store.create_session(session).unwrap();
    let upload = run.join(store.upload_relative_path(session, key(), 0).unwrap());
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&upload)
        .unwrap();
    output.write_all(b"compact result\n").unwrap();
    output.sync_all().unwrap();
    let artifact = store.publish(session, key(), 0, 1024).unwrap();
    assert_eq!(artifact.bytes, 15);
    assert_eq!(
        artifact.blake3,
        *blake3::hash(b"compact result\n").as_bytes()
    );
    assert!(!upload.exists());
    assert_eq!(
        store
            .inspect(
                session,
                key(),
                1024,
                Some((artifact.blake3, artifact.bytes))
            )
            .unwrap(),
        artifact
    );
    assert_eq!(store.publish(session, key(), 0, 1024).unwrap(), artifact);

    let request_upload = run.join(store.request_upload_relative_path(session, 9).unwrap());
    let request = b"typed request";
    fs::write(&request_upload, request).unwrap();
    fs::set_permissions(&request_upload, fs::Permissions::from_mode(0o600)).unwrap();
    let request_artifact = store
        .publish_request(
            session,
            9,
            key(),
            *blake3::hash(request).as_bytes(),
            request.len() as u64,
        )
        .unwrap();
    assert_eq!(request_artifact.bytes, request.len() as u64);
    assert_eq!(
        store
            .inspect_request(
                session,
                key(),
                *blake3::hash(request).as_bytes(),
                request.len() as u64,
            )
            .unwrap(),
        request_artifact
    );

    let rejected_key = ProposalIdempotencyKey::new("session", 2, [4; 32]).unwrap();
    let rejected_upload = run.join(store.request_upload_relative_path(session, 10).unwrap());
    fs::write(&rejected_upload, b"forged").unwrap();
    fs::set_permissions(&rejected_upload, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        store.publish_request(session, 10, rejected_key, [9; 32], 6),
        Err(ProposalArtifactError::MetadataMismatch)
    ));
    assert!(!run
        .join("artifacts/requests")
        .join(session)
        .join(format!("{}.request", rejected_key.to_hex()))
        .exists());
}

#[test]
fn oversize_and_symlink_uploads_fail_closed() {
    let temporary = tempfile::tempdir().unwrap();
    let run = temporary.path().join("run");
    fs::create_dir(&run).unwrap();
    let mut store = ProposalArtifactStore::create(&run, &run.join("artifacts")).unwrap();
    let session = "0123456789abcdef0123456789abcdef";
    store.create_session(session).unwrap();
    let upload = run.join(store.upload_relative_path(session, key(), 0).unwrap());
    fs::write(&upload, [7; 17]).unwrap();
    fs::set_permissions(&upload, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        store.publish(session, key(), 0, 16),
        Err(ProposalArtifactError::TooLarge)
    ));
    assert!(!run
        .join("artifacts/results")
        .join(session)
        .join(format!("{}.result", key().to_hex()))
        .exists());

    fs::remove_file(&upload).unwrap();
    let outside = run.join("outside");
    fs::write(&outside, b"small").unwrap();
    std::os::unix::fs::symlink(&outside, &upload).unwrap();
    assert!(matches!(
        store.publish(session, key(), 0, 16),
        Err(ProposalArtifactError::Io(error))
            if error.raw_os_error() == Some(libc::ELOOP)
    ));
    assert_eq!(fs::read(outside).unwrap(), b"small");
}
