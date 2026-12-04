use super::*;

#[test]
fn rewrites_only_accepted_absolute_urls() {
    let text = r#"<script src="/a.js?x"></script><a href="/page">x</a>
import x from '/b.mjs'; new Worker(`/c.js`); fetch("//cdn/x.js"); "./d.js""#;
    let out = rewrite_urls(text, "abc", |path| {
        path.ends_with(".js") || path.ends_with(".mjs")
    });
    assert!(out.contains(r#"src="/_assets/abc/a.js?x""#));
    assert!(out.contains(r#"href="/page""#));
    assert!(out.contains("'/_assets/abc/b.mjs'"));
    assert!(out.contains("`/_assets/abc/c.js`"));
    assert!(out.contains(r#""//cdn/x.js""#));
    assert!(out.contains(r#""./d.js""#));
    let again = rewrite_urls(&out, "abc", |_| true);
    assert!(!again.contains("/_assets/abc/_assets/"));
    assert!(again.contains(r#"href="/_assets/abc/page""#));
}

#[test]
fn injection_falls_back_without_markers() {
    assert_eq!(inject_head("<head></head>", "X"), "<head>X</head>");
    assert_eq!(inject_head("<p>", "X"), "X<p>");
    assert_eq!(
        inject_head("<!doctype html><html lang=\"en\"><meta>", "X"),
        "<!doctype html><html lang=\"en\">X<meta>"
    );
    assert_eq!(
        inject_head("<!DOCTYPE html><p>", "X"),
        "<!DOCTYPE html>X<p>"
    );
    assert_eq!(inject_body_end("<body></body>", "X"), "<body>X</body>");
    assert_eq!(inject_body_end("<p>", "X"), "<p>X");
}
