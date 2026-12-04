use ergodis_rel_frontend::lower::BodyPolicy;
use ergodis_rel_frontend::{ErrorCode, Limits, ParsedSource, Workspace};

const SOURCE: &[u8] = b"def a = {1}\ndef b(x) = a(x)\n";

#[test]
fn every_lowering_entry_uses_the_source_borrowed_by_parse() {
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(SOURCE).unwrap();
    assert_eq!(
        parsed.lower().unwrap_err().code,
        ErrorCode::LoweringRequiresAdmission
    );
    parsed.admit().unwrap();
    let ordinary = parsed.lower().unwrap();
    assert_eq!(ordinary, parsed.lower_boolean().unwrap());
    let binarized = parsed.lower_with(BodyPolicy::Binarize).unwrap();
    assert_eq!(
        binarized,
        parsed.lower_boolean_with(BodyPolicy::Binarize).unwrap()
    );
    parsed.admit().unwrap();
    assert_eq!(ordinary, parsed.lower().unwrap());
}

#[test]
fn a_handle_can_be_reborrowed_and_the_workspace_reused_after_release() {
    fn admit_and_lower(parsed: &mut ParsedSource<'_, '_>) {
        parsed.admit().unwrap();
        parsed.lower().unwrap();
    }
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    admit_and_lower(&mut workspace.parse(SOURCE).unwrap());
    let replacement = b"def replacement = {2}";
    let mut parsed = workspace.parse(replacement).unwrap();
    assert_eq!(
        parsed.lower().unwrap_err().code,
        ErrorCode::LoweringRequiresAdmission
    );
    admit_and_lower(&mut parsed);
}

#[test]
fn failed_and_recovering_parses_do_not_return_an_authorized_handle() {
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    assert!(workspace.parse(b"def =").is_err());
    assert!(workspace.parse(b"\xff").is_err());
    let mut failures = [Default::default(); 2];
    assert_eq!(
        workspace.parse_recovering(SOURCE, &mut failures).failures,
        0
    );
    // A compact parse is required to obtain the handle even after recovery succeeds.
    let mut parsed = workspace.parse(SOURCE).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
}
