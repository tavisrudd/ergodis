use super::HASHED_SOURCES;
use std::collections::BTreeSet;
use std::path::Path;

/// The identity covers the whole package and hashes what it names. A module
/// added to `src/` and left off the hashed list fails here, as does a list
/// entry whose name and embedded bytes belong to different files. The list
/// describes a flat source directory, so a module written as `foo/mod.rs`
/// fails here too rather than escaping both the list and this check.
#[test]
fn sources_are_complete() {
    let source = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
    let mut present: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(source).expect("package source directory") {
        let entry = entry.expect("directory entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !entry.file_type().expect("entry kind").is_dir(),
            "{name} is a directory; the hashed list describes a flat source directory"
        );
        if name.ends_with(".rs") {
            present.insert(name);
        }
    }
    let listed: BTreeSet<&str> = HASHED_SOURCES.iter().map(|(name, _)| *name).collect();
    let present: BTreeSet<&str> = present.iter().map(String::as_str).collect();
    assert_eq!(listed, present);
    for (name, bytes) in HASHED_SOURCES {
        let read = std::fs::read(source.join(name)).expect("listed source file");
        assert_eq!(read, bytes, "{name} contributes another file's bytes");
    }
}
