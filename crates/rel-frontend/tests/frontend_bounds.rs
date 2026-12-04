use ergodis_rel_frontend::{Budget, ErrorCode, Limits, Workspace};

#[test]
fn deep_module_names_must_refuse_instead_of_overflowing() {
    let source = format!(
        "{}def base = {{1}}\n{}",
        "module m\n".repeat(255),
        "end\n".repeat(255)
    );
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source.as_bytes()).unwrap();
    parsed.admit().unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parsed.lower()));
    let failure = result
        .expect("module name part overflow must be refused")
        .unwrap_err();
    assert_eq!(failure.budget, Budget::Parts);
    assert_eq!((failure.found, failure.limit), (256, 255));
    assert_eq!(parsed.lower().unwrap_err(), failure);
    assert!(workspace.rir().relations().is_empty());
    let mut valid = workspace.parse(b"module m\ndef base = {1}\nend\n").unwrap();
    valid.admit().unwrap();
    assert_eq!(valid.lower().unwrap().relations, 1);
}

#[test]
fn semantic_admission_must_refuse_an_extra_argument_at_255_parameters() {
    let parameters = (0..255)
        .map(|i| format!("x{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let arguments = vec!["1"; 256].join(",");
    let source = format!("def f({parameters}) = {{1}}\ndef a = f({arguments})\n");
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source.as_bytes()).unwrap();
    assert!(
        parsed.admit().is_err(),
        "256 arguments do not match 255 parameters"
    );
}

#[test]
fn admission_checks_the_arity_boundary_in_headers_and_calls() {
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    for count in [255, 256] {
        let parameters = (0..count)
            .map(|i| format!("x{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let arguments = vec!["1"; count].join(",");
        let source = format!("def f({parameters}) = {{1}}\ndef a = f({arguments})\n");
        let mut parsed = workspace.parse(source.as_bytes()).unwrap();
        if count == 255 {
            assert!(parsed.admit().is_ok());
        } else {
            let failure = parsed.admit().unwrap_err();
            assert_eq!(failure.code, ErrorCode::ArityCapacity);
            assert!(failure.code.is_semantic());
            assert_eq!(failure.code.id(), "REL0407");
            assert_eq!(parsed.admit().unwrap_err(), failure);
        }
    }
    let mut valid = workspace.parse(b"def f(x) = base(x)").unwrap();
    assert!(valid.admit().is_ok());
}

#[test]
fn text_values_must_have_distinct_canonical_bytes() {
    fn canonical(source: &[u8]) -> Vec<u8> {
        let mut workspace = Workspace::new(Limits::default()).unwrap();
        let mut parsed = workspace.parse(source).unwrap();
        parsed.admit().unwrap();
        parsed.lower().unwrap();
        let mut bytes = Vec::new();
        workspace.rir().canonical(&mut bytes);
        bytes
    }
    assert_ne!(canonical(b"def a = {\"x\"}"), canonical(b"def a = {\"y\"}"));
    assert_ne!(canonical(b"def a = {^X}"), canonical(b"def a = {^Y}"));
}

#[test]
fn text_value_lowering_reuses_its_owned_storage_without_allocating() {
    let source = b"def a = {\"x\"}\ndef b = {^Y}\n";
    let mut workspace = Workspace::new(Limits {
        source_bytes: u32::try_from(source.len()).unwrap(),
        values: 2,
        ..Limits::default()
    })
    .unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let (_, allocations) = ergodis_test_alloc::counted(|| {
        for _ in 0..32 {
            assert_eq!(parsed.lower().unwrap().values, 2);
        }
    });
    assert_eq!(allocations, 0);
}

#[test]
fn canonical_text_payload_survives_release_of_the_source_handle() {
    let mut source = b"def a = {\"x\"}\ndef b = {^Y}\n".to_vec();
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    {
        let mut parsed = workspace.parse(&source).unwrap();
        parsed.admit().unwrap();
        parsed.lower().unwrap();
    }
    let mut expected = Vec::new();
    workspace.rir().canonical(&mut expected);
    source.fill(b'!');
    let mut actual = Vec::new();
    workspace.rir().canonical(&mut actual);
    assert_eq!(actual, expected);
}

#[test]
fn unbound_variable_span_must_belong_to_the_current_definition() {
    let source = b"def keep(x) = base(x)\ndef bad(x,y) = base(x)\n";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    let failure = parsed.lower().unwrap_err();
    assert!(
        failure.start >= 21,
        "span points into preceding definition: {failure:?}"
    );
    assert_eq!(
        &source[usize::try_from(failure.start).unwrap()..usize::try_from(failure.end).unwrap()],
        b"y"
    );
    assert_eq!(parsed.lower().unwrap_err(), failure);
}

#[test]
fn forall_parameterized_module_guard_keeps_outer_free_variable() {
    let source = b"\
module M(a)
  def D(x) = base(a, x)
end
def out(a, b) = A(a) and B(b) and forall(x in M[a]:D : P(a, b, x))
";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let rir = workspace.rir();
    let witness = (0..rir.relations().len())
        .find(|&id| rir.name(id as u32).starts_with(b"fa_"))
        .expect("forall witness relation");
    assert_eq!(
        rir.relations()[witness].arity,
        2,
        "witness head must include both outer free variables (a, b)"
    );
}

#[test]
fn mangle_collision_disambiguation_never_aliases_existing_relation() {
    let source = b"\
def r_2(x) = base(x)
def \xce\xb1(x) = base(x)
def \xce\xb2(x) = base(x)
";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let rir = workspace.rir();
    let mut names = std::collections::HashSet::new();
    for id in 0..rir.relations().len() {
        let name = rir.name(id as u32).to_vec();
        assert!(
            names.insert(name.clone()),
            "duplicate mangled backend name: {:?}",
            String::from_utf8_lossy(&name)
        );
    }
}

#[test]
fn lower_boolean_rejects_recursive_min_cycle() {
    let source = b"\
def edge = {(1, 2)}
def init = {(1, 0)}
def cand(y, d) = init(y, d)
def cand(z, d) = exists(y: dist(y, d) and edge(y, z))
def dist(x, d) = d = min[c: cand(x, c)]
";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    let failure = parsed.lower_boolean().unwrap_err();
    assert_eq!(failure.code, ErrorCode::NotStratifiable);
}

#[test]
fn large_fact_set_lowers_linearly_in_exact_source_order() {
    let count = 2000u32;
    let body = (0..count)
        .map(|i| format!("({i}, {})", i + 1))
        .collect::<Vec<_>>()
        .join("; ");
    let source = format!("def edge = {{{body}}}\n");
    let mut workspace = Workspace::new(Limits {
        source_bytes: source.len() as u32 + 64,
        tokens: count * 8 + 64,
        nodes: count * 6 + 64,
        depth: count + 64,
        values: count + 64,
        ..Limits::default()
    })
    .unwrap();
    let mut parsed = workspace.parse(source.as_bytes()).unwrap();
    parsed.admit().unwrap();
    let summary = parsed.lower().unwrap();
    assert_eq!(summary.facts, count);
    let rir = workspace.rir();
    assert_eq!(rir.facts().len(), count as usize);
    for (idx, fact) in rir.facts().iter().enumerate() {
        let values = &rir.fact_values()[fact.first as usize..fact.last as usize];
        assert_eq!(values.len(), 2);
        let left = rir.values()[values[0] as usize].int;
        let right = rir.values()[values[1] as usize].int;
        assert_eq!(left, idx as i64);
        assert_eq!(right, idx as i64 + 1);
    }
}

#[test]
fn error_codes_are_unique_and_closed_forall_has_no_zero_budget_copy() {
    assert_ne!(
        ErrorCode::ArityCapacity.id(),
        ErrorCode::AdmissionRequiresParse.id()
    );
    assert_eq!(ErrorCode::AdmissionRequiresParse.id(), "REL0408");
    let source = b"def d = {1}\ndef bad(x) = d(x) and forall(y in d: d(y))\n";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    let failure = parsed.lower().unwrap_err();
    assert_eq!(failure.budget, Budget::ClosedForall);
    let diag = ergodis_rel_frontend::enrich_lowering(source, failure);
    assert!(
        diag.notes
            .iter()
            .all(|note| !note.contains("needs 0 and the backend admits 0")),
        "unexpected numeric budget copy: {:?}",
        diag.notes
    );
}
