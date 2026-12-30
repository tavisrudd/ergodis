//! End-to-end checks of the single-port server over real sockets.

use ergodis_serve::{Config, Server};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn get(address: SocketAddr, path: &str, extra: &[(&str, &str)]) -> Reply {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n");
    for (name, value) in extra {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    Reply {
        status,
        headers,
        body: body.to_owned(),
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const WASM_NAME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.wasm";

/// A browser package, a site exercising every manifest field, and a run
/// directory whose controller is not running.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            &root.join("wasm/www/index.html"),
            "<html><head></head><body>core</body></html>",
        );
        write(&root.join("wasm/www/client.js"), "export const x = 1;");
        write(&root.join("wasm/www/pkg/ergodis_wasm_bg.wasm"), "wasm");
        write(
            &root.join("wasm/www/pkg/ergodis_wasm.js"),
            "export default 1;",
        );
        let site = root.join("site");
        write(
            &site.join("assets/page.html"),
            "<html><head></head><body><script type=\"module\" src=\"/app.mjs\"></script><a href=\"/other\">x</a></body></html>",
        );
        write(
            &site.join("assets/app.mjs"),
            "import '/core/client.js'; import './helper.mjs';",
        );
        write(
            &site.join("assets/helper.mjs"),
            "export const base = '/threads-thread-runtime/', entry = '/threads-thread-runtime/worker.js', modules = '/modules/alpha/', root = '/modules/', template = `/modules/${family}/manifest.json`;",
        );
        write(&site.join("assets/secret.py"), "not served");
        write(&site.join("assets/preload.mjs"), "");
        write(&site.join("assets/lan.mjs"), "");
        write(&site.join("open/readme.txt"), "open mount");
        write(&site.join("data/fixed.json"), "{\"fixed\":true}");
        write(
            &site.join("modules/alpha-wasm/manifest.json"),
            &format!("{{\"artifact\":\"{WASM_NAME}\"}}"),
        );
        write(
            &site.join(format!("modules/alpha-wasm/{WASM_NAME}")),
            "module",
        );
        write(
            &site.join("runtimes/threads/manifest.json"),
            "{\"assets\":[{\"path\":\"worker.js\"}]}",
        );
        write(&site.join("runtimes/threads/worker.js"), "self.x = 1;");
        write(&site.join("runtimes/threads/unlisted.js"), "no");
        write(
            &site.join("site.json"),
            r#"{
  "schema": "ergodis-site-v1",
  "name": "fixture",
  "title": "Fixture site",
  "mounts": [
    {"prefix": "/", "dir": "assets", "files": ["app.mjs", "helper.mjs", "preload.mjs", "lan.mjs"]},
    {"prefix": "/open/", "dir": "open"}
  ],
  "pages": [
    {"route": "/page", "file": "assets/page.html", "title": "Page", "section": "examples", "group": "Fixtures", "summary": "A page"},
    {"route": "/tour", "file": "assets/page.html", "title": "Tour", "section": "demos", "group": "Start here", "summary": "A tour"},
    {"route": "/view/{run}", "title": "Run view", "summary": "Per run"},
    {"route": "/paged/{run}", "file": "assets/page.html", "title": "Run page", "summary": "One file for every run"}
  ],
  "modules": {"dir": "modules", "families": ["alpha", "beta"]},
  "runtimes": [{"family": "threads", "dir": "runtimes/threads"}],
  "data": [
    {"route": "/fixed.json", "file": "data/fixed.json"},
    {"route": "/echo/{name}", "command": ["sh", "-c", "printf '{\"name\":\"%s\"}' \"$0\"", "{name}"]},
    {"route": "/slow", "command": ["sleep", "5"], "timeout_ms": 200},
    {"route": "/large", "command": ["head", "-c", "5000", "/dev/zero"], "max_bytes": 100},
    {"route": "/fail", "command": ["sh", "-c", "echo broken >&2; exit 3"]},
    {"route": "/clock", "command": ["date", "+%N"], "ttl_ms": 60000},
    {"route": "/view/{run}", "command": ["sh", "-c", "printf '<html><head></head><body>%s %s</body></html>' \"$0\" \"$1\"", "{run}", "{run_dir}"], "content_type": "text/html; charset=utf-8"}
  ],
  "preload": {"module": "/preload.mjs"},
  "lan_prelude": {"module": "/lan.mjs"},
  "problems": {"fixture problem": {"title": "Fixture problem", "summary": "A titled problem"}},
  "trails": {"/page": {"section": "demos", "group": "Start here"}}
}"#,
        );
        let run = root.join("runs/first/run");
        write(
            &run.join("manifest.json"),
            &format!(
                r#"{{"schema":"ergodis-control-experimental-v0","run_id":"r1","nonce":"n","socket":"{}","run_dir":"{}","pid":1,"code_commit":"abc","presentation_hash":"h","problem":"fixture problem"}}"#,
                run.join("absent.sock").display(),
                run.display()
            ),
        );
        write(
            &run.join("ledger.jsonl"),
            "{\"seq\":1,\"kind\":\"started\"}\n{\"seq\":2,\"kind\":\"next\"}\n{\"seq\":3,\"kind\":\"part",
        );
        Self { dir }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    fn config(&self, host: &str) -> Config {
        Config {
            host: host.to_owned(),
            port: 0,
            www: self.path("wasm/www"),
            sites: vec![self.path("site")],
            runs: vec![self.path("runs")],
            request_log: None,
            hidden_sections: Vec::new(),
        }
    }

    fn serve(&self) -> SocketAddr {
        Server::bind(self.config("127.0.0.1")).unwrap().spawn()
    }
}

#[test]
fn every_response_is_cross_origin_isolated() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    for path in ["/", "/core/client.js", "/missing", "/fixed.json", "/fail"] {
        let reply = get(address, path, &[]);
        assert_eq!(
            reply.header("Cross-Origin-Opener-Policy"),
            Some("same-origin"),
            "{path}"
        );
        assert_eq!(
            reply.header("Cross-Origin-Embedder-Policy"),
            Some("require-corp"),
            "{path}"
        );
    }
}

#[test]
fn a_hidden_section_leaves_the_navigation_but_its_pages_are_still_served() {
    let fixture = Fixture::new();
    let mut config = fixture.config("127.0.0.1");
    config.hidden_sections = vec![ergodis_serve::site::Section::Examples];
    let address = Server::bind(config).unwrap().spawn();
    let nav: serde_json::Value = serde_json::from_str(&get(address, "/api/nav", &[]).body).unwrap();
    let sections: Vec<&str> = nav["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| section["id"].as_str().unwrap())
        .collect();
    assert_eq!(sections, ["campaigns", "demos", "library"]);
    assert_eq!(
        nav["trails"],
        serde_json::json!([{"route": "/page", "title": "Page", "section": "demos", "group": "Start here"}])
    );
    assert_eq!(get(address, "/page", &[]).status, 200);
}

#[test]
fn navigation_lists_core_and_site_pages_and_reports_missing_modules() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let nav: serde_json::Value = serde_json::from_str(&get(address, "/api/nav", &[]).body).unwrap();
    let routes: Vec<&str> = nav["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|section| section["pages"].as_array().unwrap())
        .map(|page| page["route"].as_str().unwrap())
        .collect();
    assert!(
        routes.contains(&"/page")
            && routes.contains(&"/tour")
            && routes.contains(&"/runs/")
            && routes.contains(&"/core/bundle.html")
    );
    let sections: Vec<&str> = nav["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| section["id"].as_str().unwrap())
        .collect();
    assert_eq!(sections, ["campaigns", "demos", "examples", "library"]);
    assert_eq!(nav["trails"][0]["route"], "/page", "listed or not");
    assert_eq!(nav["run_views"][0]["route"], "/view/{run}");
    assert_eq!(
        nav["problems"]["fixture problem"]["title"],
        "Fixture problem"
    );
    assert_eq!(nav["problems"]["fixture problem"]["site"], "fixture");
    let warnings = nav["warnings"].to_string();
    assert!(
        warnings.contains("beta") && !warnings.contains("alpha"),
        "{warnings}"
    );
    // Warnings follow the files: building the missing family clears its warning.
    write(
        &fixture.path("site/modules/beta-wasm/manifest.json"),
        &format!("{{\"artifact\":\"{WASM_NAME}\"}}"),
    );
    std::thread::sleep(Duration::from_millis(600));
    let nav: serde_json::Value = serde_json::from_str(&get(address, "/api/nav", &[]).body).unwrap();
    assert!(
        !nav["warnings"].to_string().contains("beta"),
        "{}",
        nav["warnings"]
    );
}

#[test]
fn mounts_serve_only_listed_or_contained_files() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    assert_eq!(get(address, "/helper.mjs", &[]).status, 200);
    assert_eq!(get(address, "/secret.py", &[]).status, 404);
    assert_eq!(get(address, "/open/readme.txt", &[]).body, "open mount");
    assert_eq!(get(address, "/open/../site.json", &[]).status, 400);
    assert_eq!(get(address, "/open/%2e%2e/site.json", &[]).status, 400);
    std::os::unix::fs::symlink(
        fixture.path("site/site.json"),
        fixture.path("site/open/escape.json"),
    )
    .unwrap();
    assert_eq!(get(address, "/open/escape.json", &[]).status, 404);
    assert_eq!(
        get(address, "/core/client.js", &[]).body,
        "export const x = 1;"
    );
    assert!(get(address, "/core/", &[]).body.contains("core"));
}

#[test]
fn pages_reference_revisioned_assets_that_turn_stale_on_change() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let page = get(address, "/page", &[]);
    assert_eq!(page.header("Cache-Control"), Some("no-cache"));
    assert!(page.body.contains("/_shell/shell.js"), "shell is injected");
    assert!(
        page.body.contains("href=\"/other\""),
        "links are not revisioned"
    );
    let start = page.body.find("/_assets/").unwrap();
    let script = &page.body[start..page.body[start..].find('"').unwrap() + start];
    assert!(script.ends_with("/app.mjs"), "{script}");
    let preload = page
        .body
        .split("id=\"ergodis-preload-assets\" type=\"application/json\">")
        .nth(1)
        .unwrap();
    assert!(
        preload.contains("/core/pkg/ergodis_wasm_bg.wasm") && preload.contains("/modules/alpha/")
    );

    let asset = get(address, script, &[]);
    assert_eq!(asset.status, 200);
    assert!(asset.header("Cache-Control").unwrap().contains("immutable"));
    assert!(asset.body.contains("/_assets/") && asset.body.contains("/core/client.js"));
    let helper = get(address, &script.replace("app.mjs", "helper.mjs"), &[]).body;
    let revision = script.split('/').nth(2).unwrap();
    for url in [
        "/threads-thread-runtime/'",
        "/threads-thread-runtime/worker.js'",
        "/modules/alpha/'",
        "/modules/'",
        "/modules/${family}/manifest.json`",
    ] {
        assert!(
            helper.contains(&format!("/_assets/{revision}{url}")),
            "{url} in {helper}"
        );
    }
    let etag = asset.header("ETag").unwrap().to_owned();
    assert_eq!(
        get(address, script, &[("If-None-Match", &etag)]).status,
        304
    );

    std::thread::sleep(Duration::from_millis(600));
    write(
        &fixture.path("site/assets/helper.mjs"),
        "export const changed = 1;",
    );
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(get(address, script, &[]).status, 409);
    assert!(!get(address, "/page", &[]).body.contains(script));
}

#[test]
fn modules_and_runtimes_follow_their_layouts() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    assert_eq!(
        get(address, "/modules/alpha/manifest.json", &[]).status,
        200
    );
    let wasm = get(address, &format!("/modules/alpha/{WASM_NAME}"), &[]);
    assert!(wasm.header("Cache-Control").unwrap().contains("immutable"));
    assert_eq!(wasm.header("Content-Type"), Some("application/wasm"));
    assert_eq!(get(address, "/modules/alpha/other.wasm", &[]).status, 404);
    assert_eq!(
        get(address, "/modules/gamma/manifest.json", &[]).status,
        404
    );
    assert_eq!(
        get(address, "/threads-thread-runtime/worker.js", &[]).status,
        200
    );
    assert_eq!(
        get(address, "/threads-thread-runtime/unlisted.js", &[]).status,
        404
    );
}

#[test]
fn command_routes_are_bounded() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    assert_eq!(
        get(address, "/echo/alpha-1", &[]).body,
        "{\"name\":\"alpha-1\"}"
    );
    assert_eq!(get(address, "/echo/.hidden", &[]).status, 404);
    let slow = get(address, "/slow", &[]);
    assert_eq!(slow.status, 504, "{}", slow.body);
    let large = get(address, "/large", &[]);
    assert_eq!(large.status, 502);
    assert!(large.body.contains("bound"));
    let fail = get(address, "/fail", &[]);
    assert_eq!(fail.status, 502);
    assert!(fail.body.contains("broken"));
    assert_eq!(
        get(address, "/clock", &[]).body,
        get(address, "/clock", &[]).body,
        "ttl cache"
    );
    assert_eq!(get(address, "/fixed.json", &[]).body, "{\"fixed\":true}");
}

#[test]
fn run_routes_resolve_known_runs_only() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let view = get(address, "/view/first.run", &[]);
    assert_eq!(view.status, 200);
    assert!(view.body.contains("first.run") && view.body.contains("runs/first/run"));
    assert_eq!(get(address, "/view/nothing", &[]).status, 404);
    let paged = get(address, "/paged/first.run", &[]);
    assert_eq!(paged.status, 200);
    assert!(paged.body.contains("/_shell/shell.js"));
    assert_eq!(get(address, "/paged/nothing", &[]).status, 404);
    assert_eq!(get(address, "/runs/first.run", &[]).status, 200);
    assert_eq!(get(address, "/runs/nothing", &[]).status, 404);
}

#[test]
fn runs_expose_status_and_complete_ledger_lines() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let list: serde_json::Value =
        serde_json::from_str(&get(address, "/api/runs", &[]).body).unwrap();
    assert_eq!(list["runs"][0]["id"], "first.run");
    assert_eq!(list["runs"][0]["live"], false);
    let run: serde_json::Value =
        serde_json::from_str(&get(address, "/api/runs/first.run", &[]).body).unwrap();
    assert_eq!(
        run["ledger"].as_array().unwrap().len(),
        2,
        "partial final line is held back"
    );
    assert!(run["status"].is_null());
}

#[test]
fn head_event_request_does_not_send_an_event_body() {
    let fixture = Fixture::new();
    let address = Server::bind(fixture.config("127.0.0.1")).unwrap().spawn();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(
            b"HEAD /api/runs/first.run/events HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        head.push_str(&line);
        if line == "\r\n" {
            break;
        }
    }
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(
        head.contains("Content-Type: text/event-stream\r\n"),
        "{head}"
    );
    assert!(head.contains("Cache-Control: no-store\r\n"), "{head}");
    assert!(
        head.contains("Cross-Origin-Opener-Policy: same-origin\r\n"),
        "{head}"
    );
    let mut body = [0; 64];
    let count = reader
        .read(&mut body)
        .expect("HEAD must close without starting an event loop");
    assert_eq!(count, 0, "HEAD response emitted body: {:?}", &body[..count]);
}

#[test]
fn event_stream_delivers_appended_ledger_lines() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(b"GET /api/runs/first.run/events HTTP/1.1\r\nHost: test\r\n\r\n")
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut seen = String::new();
    while !seen.contains("event: snapshot") {
        reader.read_line(&mut seen).unwrap();
    }
    assert!(seen.contains("text/event-stream"));
    let ledger = fixture.path("runs/first/run/ledger.jsonl");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&ledger)
        .unwrap();
    file.write_all(b"ial\"}\n{\"seq\":4,\"kind\":\"appended\"}\n")
        .unwrap();
    let mut events = String::new();
    while !events.contains("appended") {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        events.push_str(&line);
    }
    assert!(events.contains("event: ledger") && events.contains("\"partial\""));
}

#[test]
fn conflicting_and_reserved_routes_are_refused() {
    let fixture = Fixture::new();
    let mut config = fixture.config("127.0.0.1");
    config.sites.push(fixture.path("site"));
    assert!(Server::bind(config).is_err(), "duplicate site name");

    let other = fixture.path("other");
    write(
        &other.join("site.json"),
        r#"{"schema":"ergodis-site-v1","name":"other","title":"Other","data":[{"route":"/fixed.json","command":["true"]}]}"#,
    );
    let mut config = fixture.config("127.0.0.1");
    config.sites.push(other.clone());
    let error = Server::bind(config).err().unwrap().to_string();
    assert!(error.contains("/fixed.json"), "{error}");

    write(
        &other.join("site.json"),
        r#"{"schema":"ergodis-site-v1","name":"other","title":"Other","data":[{"route":"/api/x","command":["true"]}]}"#,
    );
    let mut config = fixture.config("127.0.0.1");
    config.sites.push(other);
    assert!(Server::bind(config)
        .err()
        .unwrap()
        .to_string()
        .contains("reserved"));
}

#[test]
fn network_prelude_applies_only_off_loopback() {
    let fixture = Fixture::new();
    let loopback = fixture.serve();
    assert!(!get(loopback, "/helper.mjs", &[]).body.contains("lan.mjs"));
    let server = Server::bind(fixture.config("0.0.0.0")).unwrap();
    let port = server.spawn().port();
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    assert!(get(address, "/helper.mjs", &[])
        .body
        .starts_with("import '/lan.mjs';"));
    assert!(!get(address, "/lan.mjs", &[])
        .body
        .contains("import '/lan.mjs'"));
}

#[test]
fn a_problem_titled_by_two_sites_is_refused() {
    let fixture = Fixture::new();
    let other = fixture.path("other");
    write(
        &other.join("site.json"),
        r#"{"schema": "ergodis-site-v1", "name": "other", "title": "Other",
  "problems": {"fixture problem": {"title": "Another title"}}}"#,
    );
    let mut config = fixture.config("127.0.0.1");
    config.sites.push(other);
    let error = Server::bind(config)
        .err()
        .expect("conflicting titles are refused");
    assert!(error.to_string().contains("titled by two sites"), "{error}");
}

#[test]
fn a_site_may_bring_its_own_front_page() {
    let fixture = Fixture::new();
    let other = fixture.path("other");
    write(&other.join("front.html"), "<title>Front</title>");
    write(
        &other.join("site.json"),
        r#"{"schema":"ergodis-site-v1","name":"other","title":"Other","pages":[{"route":"/","file":"front.html","title":"Front","summary":"The front page"}]}"#,
    );
    let mut config = fixture.config("127.0.0.1");
    config.sites.push(other);
    let address = Server::bind(config).unwrap().spawn();
    assert!(get(address, "/", &[]).body.contains("<title>Front</title>"));
    assert!(get(address, "/runs/", &[])
        .body
        .contains("<h1>Native runs</h1>"));
}

#[test]
fn an_empty_problem_title_is_refused() {
    let fixture = Fixture::new();
    let other = fixture.path("other");
    write(
        &other.join("site.json"),
        r#"{"schema": "ergodis-site-v1", "name": "other", "title": "Other",
  "problems": {"some problem": {"title": " "}}}"#,
    );
    let mut config = fixture.config("127.0.0.1");
    config.sites = vec![other];
    let error = Server::bind(config)
        .err()
        .expect("an empty title is refused");
    assert!(format!("{error:#}").contains("non-empty"), "{error:#}");
}

#[test]
fn shell_fonts_are_served_with_their_licences() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let css = get(address, "/_shell/shell.css", &[]).body;
    let named: Vec<&str> = css
        .split('"')
        .filter(|part| part.starts_with("/_shell/fonts/"))
        .collect();
    for text in ["NOTICE.txt", "OFL-STIXTwo.txt", "OFL-ErgodisMono.txt"] {
        assert!(named.iter().any(|path| path.ends_with(text)), "{text}");
    }
    for path in named {
        assert_eq!(get(address, path, &[]).status, 200, "{path}");
    }
}

#[test]
fn every_shell_page_serves_its_own_content() {
    let fixture = Fixture::new();
    let address = fixture.serve();
    let run = get(address, "/api/runs", &[]).body;
    let run: serde_json::Value = serde_json::from_str(&run).unwrap();
    let run = format!("/runs/{}", run["runs"][0]["id"].as_str().unwrap());
    for (path, content) in [
        ("/", "<title>Ergodis workspace</title>"),
        ("/runs/", "<h1>Native runs</h1>"),
        (run.as_str(), "<tbody id=\"ledger\">"),
        ("/sections/demos", "class=\"eg-jumps\""),
    ] {
        let page = get(address, path, &[]);
        assert_eq!(page.status, 200, "{path}");
        assert_eq!(
            page.header("Content-Type"),
            Some("text/html; charset=utf-8"),
            "{path}"
        );
        assert!(page.body.contains(content), "{path}");
        assert!(page.body.contains("/_shell/shell.js"), "{path}");
    }
    for (path, content_type) in [
        ("/_shell/shell.css", "text/css; charset=utf-8"),
        ("/_shell/shell.js", "text/javascript; charset=utf-8"),
    ] {
        let file = get(address, path, &[]);
        assert_eq!(file.header("Content-Type"), Some(content_type), "{path}");
    }
}

/// A second site whose manifest holds these fields after its name and title.
fn with_site(fixture: &Fixture, fields: &str) -> Config {
    let other = fixture.path("other");
    write(
        &other.join("site.json"),
        &format!(r#"{{"schema":"ergodis-site-v1","name":"other","title":"Other",{fields}}}"#),
    );
    let mut config = fixture.config("127.0.0.1");
    config.sites.push(other);
    config
}

#[test]
fn replaced_addresses_lead_to_their_new_pages() {
    let fixture = Fixture::new();
    write(&fixture.path("wasm/www/repair.html"), "old repair");
    let config = with_site(
        &fixture,
        r#""redirects": {"/first": "/tour", "/core/repair.html": "/tour", "/core/index.html": "/page#part"}"#,
    );
    let address = Server::bind(config).unwrap().spawn();
    for (path, location) in [
        ("/first", "/tour"),
        ("/first?a=1&b=2", "/tour?a=1&b=2"),
        ("/first?a=\rb", "/tour"),
        ("/core/repair.html", "/tour"),
        ("/core/index.html", "/page#part"),
        ("/core/?a=1", "/page?a=1#part"),
    ] {
        let reply = get(address, path, &[]);
        assert_eq!(reply.status, 302, "{path}");
        assert_eq!(reply.header("Location"), Some(location), "{path}");
        assert_eq!(reply.header("Cache-Control"), Some("no-store"), "{path}");
    }
    assert_eq!(get(address, "/core/client.js", &[]).status, 200);
    let nav = get(address, "/api/nav", &[]).body;
    assert!(!nav.contains("/core/repair.html") && nav.contains("/core/budgets.html"));
    // Without the site, the package keeps its own page.
    let alone = fixture.serve();
    let page = get(alone, "/core/repair.html", &[]);
    assert!(page.status == 200 && page.body.ends_with("old repair"));
}

#[test]
fn a_redirect_that_hides_a_page_or_leads_to_none_is_refused() {
    let fixture = Fixture::new();
    for (from, to, reason) in [
        ("/page", "/tour", "also listed as a page"),
        ("/fixed.json", "/tour", "claimed by both"),
        ("/api/nav", "/tour", "reserved"),
        ("/", "/tour", "reserved"),
        ("/core/client.js", "/tour", "reserved"),
        ("/first", "/missing", "no page /missing"),
        ("/first", "/missing#part", "no page /missing"),
        ("/first", "/first", "redirects again"),
        ("/first", "https://example.org/", "absolute path"),
        ("/first", "//example.org/", "absolute path"),
        ("/first/{run}", "/tour", "fixed addresses"),
    ] {
        let config = with_site(&fixture, &format!(r#""redirects": {{"{from}": "{to}"}}"#));
        let error = format!("{:#}", Server::bind(config).err().expect(from));
        assert!(error.contains(reason) && error.contains(from), "{error}");
    }
}

#[test]
fn a_site_may_place_a_core_page() {
    let fixture = Fixture::new();
    let config = with_site(
        &fixture,
        r#""pages": [{"route": "/core/access.html", "title": "Placed", "section": "demos", "group": "Start here"}]"#,
    );
    let address = Server::bind(config).unwrap().spawn();
    let nav: serde_json::Value = serde_json::from_str(&get(address, "/api/nav", &[]).body).unwrap();
    let listed: Vec<(&str, &str)> = nav["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|section| {
            let id = section["id"].as_str().unwrap();
            let pages = section["pages"].as_array().unwrap().iter();
            pages
                .filter(|page| page["route"] == "/core/access.html")
                .map(move |page| (id, page["title"].as_str().unwrap()))
        })
        .collect();
    assert_eq!(listed, [("demos", "Placed")]);
}
