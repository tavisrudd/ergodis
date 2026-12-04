use super::*;

#[test]
fn routes_bind_slug_parameters_only() {
    let route = Route::parse("/campaign/{run}/payload").unwrap();
    assert_eq!(
        route.matches("/campaign/run-1/payload"),
        Some(vec![("run".into(), "run-1".into())])
    );
    assert_eq!(route.matches("/campaign/.hidden/payload"), None);
    assert_eq!(route.matches("/campaign/a/b/payload"), None);
    assert!(Route::parse("/a/{bad name}").is_err());
    assert!(Route::parse("/a/x{y}").is_err());
    assert!(Route::parse("/a/../b").is_err());
}

#[test]
fn route_matching_refuses_invalid_paths_without_panicking() {
    let route = Route::parse("/{name}").unwrap();
    for path in ["", "é", "relative"] {
        let result = std::panic::catch_unwind(|| route.matches(path));
        assert!(result.is_ok(), "invalid path {path:?} must not panic");
        assert!(
            result.unwrap().is_none(),
            "invalid path {path:?} must not match"
        );
    }
    assert_eq!(
        route.matches("/run-1"),
        Some(vec![("name".into(), "run-1".into())])
    );
    assert_eq!(Route::parse("/").unwrap().matches("/"), Some(Vec::new()));
}

#[test]
fn paths_expand_environment_defaults_and_home() {
    let root = Path::new("/site");
    std::env::set_var("ERGODIS_SITE_TEST_DIR", "/override");
    assert_eq!(
        expand_path(root, "${ERGODIS_SITE_TEST_DIR:-/unused}/css"),
        PathBuf::from("/override/css")
    );
    assert_eq!(
        expand_path(root, "${ERGODIS_SITE_TEST_UNSET:-data}/x"),
        PathBuf::from("/site/data/x")
    );
    assert_eq!(expand_path(root, "assets"), PathBuf::from("/site/assets"));
}
