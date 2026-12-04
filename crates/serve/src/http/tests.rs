use super::*;

fn parse(text: &str) -> Result<Option<Request>, Refusal> {
    read_request(&mut text.as_bytes()).unwrap()
}

#[test]
fn parses_get_with_query_and_keep_alive() {
    let request = parse("GET /a%20b/c.js?x=1 HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap()
        .unwrap();
    assert_eq!(request.method, Method::Get);
    assert_eq!(request.path, "/a b/c.js");
    assert_eq!(request.query, "x=1");
    assert!(request.keep_alive);
    assert_eq!(request.header("host"), Some("x"));
}

#[test]
fn refuses_traversal_bodies_and_other_methods() {
    for (text, status) in [
        ("GET /../etc/passwd HTTP/1.1\r\n\r\n", 400),
        ("GET /a/%2e%2e/b HTTP/1.1\r\n\r\n", 400),
        ("GET /a//b HTTP/1.1\r\n\r\n", 400),
        ("POST / HTTP/1.1\r\n\r\n", 405),
        ("GET / HTTP/1.1\r\nContent-Length: 3\r\n\r\n", 413),
        ("GET / HTTP/2\r\n\r\n", 505),
    ] {
        assert_eq!(parse(text).unwrap_err().status, status, "{text}");
    }
}

#[test]
fn refuses_body_lengths_in_every_header_occurrence() {
    for method in ["GET", "HEAD"] {
        for headers in [
            "Content-Length: 0\r\nContent-Length: 5",
            "Content-Length: 5\r\nContent-Length: 0",
            "Content-Length: 0\r\ncOnTeNt-LeNgTh: 5",
            "Content-Length: 0\r\nTransfer-Encoding: chunked",
            "Transfer-Encoding: chunked\r\nContent-Length: 0",
        ] {
            let input = format!("{method} / HTTP/1.1\r\n{headers}\r\n\r\nhello");
            let mut reader = input.as_bytes();
            let result = read_request(&mut reader).unwrap();
            assert_eq!(result.unwrap_err().status, 413, "{input}");
            assert_eq!(reader, b"hello");
        }
        let request = parse(&format!(
            "{method} / HTTP/1.1\r\nContent-Length: 0\r\ncontent-length: 0\r\n\r\n"
        ))
        .unwrap()
        .unwrap();
        assert_eq!(request.path, "/");
        assert!(request.keep_alive);
    }
}

#[test]
fn refuses_oversized_head_and_reports_clean_close() {
    let long = format!(
        "GET / HTTP/1.1\r\nX: {}\r\n\r\n",
        "a".repeat(MAX_REQUEST_HEAD)
    );
    assert_eq!(parse(&long).unwrap_err().status, 431);
    assert!(parse("").unwrap().is_none());
}
