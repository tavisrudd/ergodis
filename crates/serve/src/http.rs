//! Bounded HTTP/1.1 request parsing and response writing.
//!
//! The server accepts only `GET` and `HEAD` without a request body. Every
//! limit is checked before allocation grows past it, and every response
//! carries the cross-origin isolation headers that shared-memory WebAssembly
//! threads require.

use std::io::{self, BufRead, Write};

/// Largest accepted request head, request line and headers together.
pub const MAX_REQUEST_HEAD: usize = 16 * 1024;
/// Largest accepted number of request headers.
pub const MAX_HEADERS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
}

#[derive(Debug)]
pub struct Request {
    pub method: Method,
    /// Percent-decoded, normalized absolute path without the query.
    pub path: String,
    pub query: String,
    headers: Vec<(String, String)>,
    pub keep_alive: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A request the server refuses before routing, with its status.
#[derive(Debug)]
pub struct Refusal {
    pub status: u16,
    pub message: &'static str,
}

const fn refuse(status: u16, message: &'static str) -> Refusal {
    Refusal { status, message }
}

/// Read one request head. `Ok(None)` means the peer closed the connection
/// cleanly between requests.
pub fn read_request(reader: &mut impl BufRead) -> io::Result<Result<Option<Request>, Refusal>> {
    let mut head = Vec::with_capacity(1024);
    loop {
        let before = head.len();
        let read = io::Read::take(&mut *reader, (MAX_REQUEST_HEAD + 1 - before) as u64)
            .read_until(b'\n', &mut head)?;
        if read == 0 {
            return Ok(if head.is_empty() {
                Ok(None)
            } else {
                Err(refuse(400, "incomplete request head"))
            });
        }
        if head.len() > MAX_REQUEST_HEAD {
            return Ok(Err(refuse(431, "request head too large")));
        }
        let line = &head[before..];
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    Ok(parse_head(&head).map(Some))
}

fn parse_head(head: &[u8]) -> Result<Request, Refusal> {
    let text = std::str::from_utf8(head).map_err(|_| refuse(400, "request head is not UTF-8"))?;
    let mut lines = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    let request_line = lines.next().ok_or(refuse(400, "missing request line"))?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(refuse(400, "malformed request line"));
    };
    let method = match method {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        _ => return Err(refuse(405, "only GET and HEAD are served")),
    };
    let http11 = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(refuse(505, "unsupported HTTP version")),
    };
    let mut headers = Vec::new();
    for line in lines.filter(|line| !line.is_empty()) {
        if headers.len() == MAX_HEADERS {
            return Err(refuse(431, "too many request headers"));
        }
        let (name, value) = line
            .split_once(':')
            .ok_or(refuse(400, "malformed request header"))?;
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
    }
    let mut request = Request {
        method,
        path: String::new(),
        query: String::new(),
        headers,
        keep_alive: http11,
    };
    if request.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("transfer-encoding")
            || (name.eq_ignore_ascii_case("content-length") && value.trim() != "0")
    }) {
        return Err(refuse(413, "request bodies are not accepted"));
    }
    if let Some(connection) = request.header("connection") {
        if connection.eq_ignore_ascii_case("close") {
            request.keep_alive = false;
        } else if connection.eq_ignore_ascii_case("keep-alive") {
            request.keep_alive = true;
        }
    }
    let (raw_path, query) = target.split_once('?').unwrap_or((target, ""));
    request.path = normalize_path(raw_path)?;
    request.query = query.to_owned();
    Ok(request)
}

/// Percent-decode an absolute path and reject traversal, empty segments
/// inside the path, and control characters.
pub fn normalize_path(raw: &str) -> Result<String, Refusal> {
    if !raw.starts_with('/') {
        return Err(refuse(400, "request target must be an absolute path"));
    }
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = bytes
                .get(index + 1..index + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or(refuse(400, "malformed percent escape"))?;
            decoded.push(pair);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let path = String::from_utf8(decoded).map_err(|_| refuse(400, "path is not UTF-8"))?;
    if path.chars().any(|c| c.is_control() || c == '\\') {
        return Err(refuse(400, "path contains a forbidden character"));
    }
    let segments: Vec<&str> = path[1..].split('/').collect();
    for (position, segment) in segments.iter().enumerate() {
        let last = position + 1 == segments.len();
        if *segment == ".." || *segment == "." || (segment.is_empty() && !last) {
            return Err(refuse(400, "path traversal is not served"));
        }
    }
    Ok(path)
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", content_type.to_owned())],
            body,
        }
    }

    pub fn text(status: u16, message: impl Into<String>) -> Self {
        let mut response = Self::new(
            status,
            "text/plain; charset=utf-8",
            message.into().into_bytes(),
        );
        response.header("Cache-Control", "no-store");
        response
    }

    pub fn json(value: &serde_json::Value) -> Self {
        let mut response = Self::new(
            200,
            "application/json",
            serde_json::to_vec(value).unwrap_or_default(),
        );
        response.header("Cache-Control", "no-store");
        response
    }

    pub fn header(&mut self, name: &'static str, value: impl Into<String>) -> &mut Self {
        self.headers.push((name, value.into()));
        self
    }
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "Status",
    }
}

/// Headers sent on every response, including streams.
pub const ISOLATION_HEADERS: [(&str, &str); 3] = [
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("Cross-Origin-Embedder-Policy", "require-corp"),
    ("X-Content-Type-Options", "nosniff"),
];

pub fn write_response(
    out: &mut impl Write,
    response: &Response,
    head_only: bool,
    keep_alive: bool,
) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: {}\r\n",
        response.status,
        reason(response.status),
        response.body.len(),
        if keep_alive { "keep-alive" } else { "close" }
    );
    for (name, value) in ISOLATION_HEADERS {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    if !head_only {
        out.write_all(&response.body)?;
    }
    out.flush()
}

/// Write the head of a Server-Sent Events stream. The connection is closed
/// when the stream ends.
pub fn write_event_stream_head(out: &mut impl Write) -> io::Result<()> {
    let mut head = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n",
    );
    for (name, value) in ISOLATION_HEADERS {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.flush()
}

pub fn content_type(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests;
