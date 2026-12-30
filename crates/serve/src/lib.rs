//! Single-port local server for the Ergodis browser workspace.
//!
//! The server hosts the public browser package, a navigation shell, a
//! read-only view of native campaign runs, and any number of site extensions
//! described by `site.json` manifests (see [`site`]). It binds to loopback by
//! default, accepts only `GET` and `HEAD`, and sends cross-origin isolation
//! headers on every response so shared-memory WebAssembly threads work on
//! every page.

pub mod assets;
pub mod data;
pub mod http;
pub mod runs;
pub mod site;

use anyhow::{bail, Context, Result};
use http::{Method, Request, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use site::{DataSource, Section, Site};
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_PORT: u16 = 8765;
/// Concurrent connections served; further connections receive 503.
pub const MAX_CONNECTIONS: usize = 256;
/// Idle time before a kept-alive connection is closed.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a computed asset revision is reused.
const REVISION_REUSE: Duration = Duration::from_millis(500);
const EVENT_POLL: Duration = Duration::from_millis(750);
const EVENT_HEARTBEAT: Duration = Duration::from_secs(15);

/// Reserves the shell's space and applies the viewer's saved theme, sidebar
/// state and, for a window of the same width, the height that wrapped masthead
/// links took, all before first paint. It then loads the navigation shell. The
/// two faces every page starts with load ahead of the stylesheet that names them.
const SHELL_SNIPPET: &str = concat!(
    r#"<script>if(window.top===window)document.documentElement.classList.add("eg-shell");"#,
    r#"try{const s=localStorage,h=document.documentElement;"#,
    r#"const t=s.getItem("ergodis.theme");"#,
    r#"if(t==="paper"||t==="instrument")h.dataset.egTheme=t;"#,
    r#"if(s.getItem("ergodis.nav")==="hidden")h.dataset.egNav="hidden";"#,
    r#"const[w,x]=(s.getItem("ergodis.links")||"").split(" ");"#,
    r#"if(w==innerWidth&&x>0)h.style.setProperty("--eg-links",+x+"px");}catch{}</script>"#,
    r#"<link rel="preload" href="/_shell/fonts/stix-two-text-400.woff2" as="font" type="font/woff2" crossorigin>"#,
    r#"<link rel="preload" href="/_shell/fonts/ergodis-mono-400.woff2" as="font" type="font/woff2" crossorigin>"#,
    r#"<link rel="stylesheet" href="/_shell/shell.css"><script type="module" src="/_shell/shell.js"></script>"#
);
/// Fonts the shell declares (SIL Open Font License); `SHELL_FILES` serves
/// their notice and licence texts beside them.
const FONT_FILES: [(&str, &[u8]); 6] = [
    (
        "stix-two-text-400.woff2",
        include_bytes!("shell/fonts/stix-two-text-400.woff2"),
    ),
    (
        "stix-two-text-600.woff2",
        include_bytes!("shell/fonts/stix-two-text-600.woff2"),
    ),
    (
        "stix-two-text-400-italic.woff2",
        include_bytes!("shell/fonts/stix-two-text-400-italic.woff2"),
    ),
    (
        "stix-two-symbols.woff2",
        include_bytes!("shell/fonts/stix-two-symbols.woff2"),
    ),
    (
        "ergodis-mono-400.woff2",
        include_bytes!("shell/fonts/ergodis-mono-400.woff2"),
    ),
    (
        "ergodis-mono-600.woff2",
        include_bytes!("shell/fonts/ergodis-mono-600.woff2"),
    ),
];
const SHELL_FILES: [(&str, &str, &str); 9] = [
    (
        "fonts/NOTICE.txt",
        "text/plain; charset=utf-8",
        include_str!("shell/fonts/NOTICE.txt"),
    ),
    (
        "fonts/OFL-STIXTwo.txt",
        "text/plain; charset=utf-8",
        include_str!("shell/fonts/OFL-STIXTwo.txt"),
    ),
    (
        "fonts/OFL-ErgodisMono.txt",
        "text/plain; charset=utf-8",
        include_str!("shell/fonts/OFL-ErgodisMono.txt"),
    ),
    (
        "shell.js",
        "text/javascript; charset=utf-8",
        include_str!("shell/shell.js"),
    ),
    (
        "shell.css",
        "text/css; charset=utf-8",
        include_str!("shell/shell.css"),
    ),
    (
        "home.html",
        "text/html; charset=utf-8",
        include_str!("shell/home.html"),
    ),
    (
        "runs.html",
        "text/html; charset=utf-8",
        include_str!("shell/runs.html"),
    ),
    (
        "run.html",
        "text/html; charset=utf-8",
        include_str!("shell/run.html"),
    ),
    (
        "section.html",
        "text/html; charset=utf-8",
        include_str!("shell/section.html"),
    ),
];
/// The content type and text of a shell file. Files are always taken by name:
/// their order in `SHELL_FILES` carries no meaning.
fn shell_file(name: &str) -> Option<(&'static str, &'static str)> {
    SHELL_FILES
        .iter()
        .find(|(file, _, _)| *file == name)
        .map(|&(_, content_type, text)| (content_type, text))
}

/// Navigation sections, each with an index page at /sections/ID.
const SECTION_IDS: [&str; 5] = ["campaigns", "demos", "docs", "examples", "library"];

/// Pages the core contributes to the navigation shell: section, group,
/// route, title and summary.
const CORE_PAGES: [(Section, &str, &str, &str, &str); 9] = [
    (
        Section::Campaigns,
        "",
        "/runs/",
        "Native runs",
        "Follow native campaign runs: controller status and ledger, updated live.",
    ),
    (
        Section::Library,
        "",
        "/core/bundle.html",
        "Run bundles",
        "Open, check, store and fork saved run bundles in the browser.",
    ),
    (
        Section::Library,
        "",
        "/core/campaign.html",
        "Campaign controls",
        "Create, check, execute, checkpoint and restore bounded campaigns by hand.",
    ),
    (
        Section::Examples,
        "What Ergodis does",
        "/core/index.html",
        "Overview",
        "Four live examples: it shrinks the search, reuses one preparation, checks shortcuts and proves a complete answer.",
    ),
    (
        Section::Examples,
        "What Ergodis does",
        "/core/repair.html",
        "Rebuild a lost block",
        "Read plans multiply by four per disk; the exact search grows only linearly.",
    ),
    (
        Section::Examples,
        "What Ergodis does",
        "/core/budgets.html",
        "Every budget at once",
        "One preparation answers every capacity budget exactly, each with its plan.",
    ),
    (
        Section::Examples,
        "What Ergodis does",
        "/core/shortcut.html",
        "Prove or refute a shortcut",
        "Three plausible repair shortcuts checked against all 65,536 plans.",
    ),
    (
        Section::Examples,
        "What Ergodis does",
        "/core/blast.html",
        "Blast radius of a vulnerable dependency",
        "Every package a vulnerability reaches, and a checked proof that the rest are safe.",
    ),
    (
        Section::Examples,
        "What Ergodis does",
        "/core/access.html",
        "Prove who cannot reach production",
        "An access audit over nested groups whose checked certificate proves who cannot get in.",
    ),
];

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    /// The public browser package directory, served at `/core/`.
    pub www: PathBuf,
    pub sites: Vec<PathBuf>,
    /// Run directories, or directories holding run directories.
    pub runs: Vec<PathBuf>,
    /// Append one JSON line per request path (without query) to this file.
    pub request_log: Option<PathBuf>,
    /// Navigation sections left out of the shell's sidebar; their pages are
    /// still served.
    pub hidden_sections: Vec<Section>,
}

enum Target {
    Page { site: usize, page: usize },
    File { site: usize, path: PathBuf },
    Data { site: usize, index: usize },
    Redirect(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Html { shell: bool, preload: Option<usize> },
    Asset,
    Immutable,
    Runtime,
}

enum Resolved {
    Embedded(&'static str),
    Font(&'static str),
    Nav,
    RunsApi,
    RunApi(String),
    RunEvents(String),
    RunPage(String),
    Favicon,
    Redirect(String),
    Static {
        path: PathBuf,
        kind: Kind,
    },
    Data {
        site: usize,
        index: usize,
        params: Vec<(String, String)>,
    },
    Missing,
}

struct State {
    www: PathBuf,
    sites: Vec<Site>,
    run_roots: Vec<PathBuf>,
    loopback: bool,
    exact: HashMap<String, Target>,
    param_data: Vec<(usize, usize)>,
    /// Pages whose route has parameters: one file served for every binding.
    param_pages: Vec<(usize, usize)>,
    prefixes: Vec<(String, usize, usize)>,
    modules: HashMap<String, usize>,
    runtimes: HashMap<String, (usize, usize)>,
    revision: Mutex<Option<(Instant, String)>>,
    warnings: Mutex<Option<(Instant, Vec<String>)>>,
    cache: data::Cache,
    request_log: Option<Mutex<std::fs::File>>,
    hidden_sections: Vec<Section>,
    active: AtomicUsize,
}

pub struct Server {
    state: Arc<State>,
    listener: TcpListener,
}

const RESERVED_PREFIXES: [&str; 7] = [
    "/core/",
    "/_shell/",
    "/_assets/",
    "/api/",
    "/runs/",
    "/modules/",
    "/sections/",
];

fn reserved(route: &str) -> bool {
    route == "/"
        || route == "/favicon.ico"
        || RESERVED_PREFIXES
            .iter()
            .any(|prefix| route.starts_with(prefix) || route == prefix.trim_end_matches('/'))
}

/// Whether `route` is a page of the browser package that the navigation lists.
/// A site may redirect such a page; every other core address stays its own.
fn core_page(route: &str) -> bool {
    route.starts_with("/core/") && CORE_PAGES.iter().any(|page| page.2 == route)
}

/// Refuse a redirect that hides a page or leads to none.
fn check_redirects(sites: &[Site]) -> Result<()> {
    let site_page = |route: &str| {
        let mut pages = sites.iter().flat_map(|site| &site.pages);
        pages.any(|page| page.route == route)
    };
    for site in sites {
        for (from, to) in &site.redirects {
            let entry = format!("site {}: redirect {from} to {to}", site.name);
            if site_page(from) {
                bail!("{entry}: {from} is also listed as a page");
            }
            if reserved(from) && !core_page(from) {
                bail!("{entry}: {from} is reserved");
            }
            let page = to.split_once('#').map_or(to.as_str(), |(page, _)| page);
            if sites.iter().any(|site| site.redirects.contains_key(page)) {
                bail!("{entry}: {page} redirects again");
            }
            if !site_page(page) && !core_page(page) {
                bail!("{entry}: there is no page {page}");
            }
        }
    }
    Ok(())
}

impl Server {
    pub fn bind(config: Config) -> Result<Self> {
        let www = config
            .www
            .canonicalize()
            .with_context(|| format!("browser package directory {}", config.www.display()))?;
        let mut sites = Vec::new();
        for dir in &config.sites {
            sites.push(Site::load(dir)?);
        }
        check_redirects(&sites)?;
        let mut exact: HashMap<String, Target> = HashMap::new();
        let mut owners: HashMap<String, String> = HashMap::new();
        let mut claim = |route: String, owner: &str, target: Target| -> Result<()> {
            // `check_redirects` has already judged the addresses of redirects.
            let redirect = matches!(target, Target::Redirect(_));
            if route != "/" && reserved(&route) && !redirect {
                bail!("{owner} claims reserved route {route}");
            }
            if let Some(previous) = owners.insert(route.clone(), owner.to_owned()) {
                bail!("route {route} is claimed by both {previous} and {owner}");
            }
            exact.insert(route, target);
            Ok(())
        };
        let mut param_data = Vec::new();
        let mut param_pages = Vec::new();
        let mut prefixes = Vec::new();
        let mut modules = HashMap::new();
        let mut runtimes = HashMap::new();
        let mut titled = std::collections::HashSet::new();
        let mut names = std::collections::BTreeSet::new();
        for (index, site) in sites.iter().enumerate() {
            if !names.insert(site.name.clone()) {
                bail!("two sites are named {}", site.name);
            }
            let owner = format!("site {}", site.name);
            for (mount_index, mount) in site.mounts.iter().enumerate() {
                match &mount.files {
                    Some(files) => {
                        for file in files {
                            claim(
                                format!("{}{file}", mount.prefix),
                                &owner,
                                Target::File {
                                    site: index,
                                    path: mount.dir.join(file),
                                },
                            )?;
                        }
                    }
                    None => {
                        if mount.prefix != "/" && reserved(&mount.prefix) {
                            bail!("{owner} mounts reserved prefix {}", mount.prefix);
                        }
                        prefixes.push((mount.prefix.clone(), index, mount_index));
                    }
                }
            }
            for (page_index, page) in site.pages.iter().enumerate() {
                if page.file.is_some()
                    && site::Route::parse(&page.route).is_ok_and(|route| route.has_params())
                {
                    if reserved(&page.route) {
                        bail!("{owner} claims reserved route {}", page.route);
                    }
                    param_pages.push((index, page_index));
                } else if page.file.is_some() {
                    claim(
                        page.route.clone(),
                        &owner,
                        Target::Page {
                            site: index,
                            page: page_index,
                        },
                    )?;
                }
            }
            for (data_index, route) in site.data.iter().enumerate() {
                if route.route.has_params() {
                    if reserved(&route.route.text) {
                        bail!("{owner} claims reserved route {}", route.route.text);
                    }
                    param_data.push((index, data_index));
                } else {
                    claim(
                        route.route.text.clone(),
                        &owner,
                        Target::Data {
                            site: index,
                            index: data_index,
                        },
                    )?;
                }
            }
            for (from, to) in &site.redirects {
                claim(from.clone(), &owner, Target::Redirect(to.clone()))?;
            }
            if let Some(site_modules) = &site.modules {
                for family in &site_modules.families {
                    if modules.insert(family.clone(), index).is_some() {
                        bail!("module family {family} is provided by two sites");
                    }
                }
            }
            for (runtime_index, runtime) in site.runtimes.iter().enumerate() {
                if runtimes
                    .insert(runtime.family.clone(), (index, runtime_index))
                    .is_some()
                {
                    bail!("runtime family {} is provided by two sites", runtime.family);
                }
            }
            for id in site.problems.keys() {
                if !titled.insert(id.clone()) {
                    bail!("problem {id} is titled by two sites");
                }
            }
        }
        // Longest prefix first, so nested mounts take precedence.
        prefixes.sort_by_key(|prefix| std::cmp::Reverse(prefix.0.len()));
        let loopback = match config.host.as_str() {
            "localhost" => true,
            host => host
                .parse::<IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false),
        };
        let request_log = match &config.request_log {
            Some(path) => Some(Mutex::new(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .with_context(|| format!("request log {}", path.display()))?,
            )),
            None => None,
        };
        let listener = TcpListener::bind((config.host.as_str(), config.port))
            .with_context(|| format!("binding {}:{}", config.host, config.port))?;
        Ok(Self {
            state: Arc::new(State {
                www,
                sites,
                run_roots: config.runs,
                loopback,
                exact,
                param_data,
                param_pages,
                prefixes,
                modules,
                runtimes,
                revision: Mutex::new(None),
                warnings: Mutex::new(None),
                cache: data::Cache::default(),
                request_log,
                hidden_sections: config.hidden_sections,
                active: AtomicUsize::new(0),
            }),
            listener,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.listener
            .local_addr()
            .expect("bound listener has an address")
    }

    pub fn warnings(&self) -> Vec<String> {
        self.state.warnings()
    }

    /// Accept connections until the process ends.
    pub fn run(self) {
        for stream in self.listener.incoming() {
            let Ok(stream) = stream else { continue };
            let state = Arc::clone(&self.state);
            if state.active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                state.active.fetch_sub(1, Ordering::AcqRel);
                let mut stream = stream;
                let _ = http::write_response(
                    &mut stream,
                    &Response::text(503, "too many connections"),
                    false,
                    false,
                );
                continue;
            }
            std::thread::spawn(move || {
                let _ = connection(&state, stream);
                state.active.fetch_sub(1, Ordering::AcqRel);
            });
        }
    }

    /// Run the accept loop on a background thread and return the address.
    pub fn spawn(self) -> SocketAddr {
        let address = self.local_addr();
        std::thread::spawn(move || self.run());
        address
    }
}

fn collect_warnings(www: &Path, sites: &[Site]) -> Vec<String> {
    let mut warnings = Vec::new();
    let package = www.join("pkg/ergodis_wasm_bg.wasm");
    match std::fs::metadata(&package).and_then(|metadata| metadata.modified()) {
        Err(_) => warnings.push(
            "The browser WebAssembly package is not built; run `nix run .#wasm-build` in the Ergodis checkout."
                .to_owned(),
        ),
        Ok(built) => {
            if let Some(crate_dir) = www.parent() {
                let mut sources = assets::walk(&crate_dir.join("src"));
                sources.push(crate_dir.join("Cargo.toml"));
                let newer = sources.iter().any(|source| {
                    std::fs::metadata(source)
                        .and_then(|metadata| metadata.modified())
                        .is_ok_and(|modified| modified > built)
                });
                if newer {
                    warnings.push(
                        "The browser WebAssembly package is older than its Rust sources; run `nix run .#wasm-build` to rebuild it."
                            .to_owned(),
                    );
                }
            }
        }
    }
    if !www.join("datalog-module/manifest.json").is_file() {
        warnings.push(
            "The Datalog provider module for the blast-radius and access-audit pages is not built; run `nix run .#wasm-build` in the Ergodis checkout."
                .to_owned(),
        );
    }
    for site in sites {
        let first = warnings.len();
        if let Some(modules) = &site.modules {
            let missing: Vec<&str> = modules
                .families
                .iter()
                .filter(|family| {
                    !modules
                        .dir
                        .join(format!("{family}-wasm/manifest.json"))
                        .is_file()
                })
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                warnings.push(format!(
                    "Site {}: provider modules not built: {}.",
                    site.title,
                    missing.join(", ")
                ));
            }
        }
        let missing: Vec<&str> = site
            .runtimes
            .iter()
            .filter(|runtime| !runtime.dir.join("manifest.json").is_file())
            .map(|runtime| runtime.family.as_str())
            .collect();
        if !missing.is_empty() {
            warnings.push(format!(
                "Site {}: threaded runtimes not built: {}.",
                site.title,
                missing.join(", ")
            ));
        }
        // The setup hint describes how to build missing assets, so it
        // follows only the module and runtime warnings.
        if let Some(setup) = &site.setup {
            for warning in &mut warnings[first..] {
                warning.push(' ');
                warning.push_str(setup);
            }
        }
        for page in &site.pages {
            if let Some(file) = &page.file {
                if !file.is_file() {
                    warnings.push(format!(
                        "Site {}: page {} has no file at {}.",
                        site.title,
                        page.route,
                        file.display()
                    ));
                }
            }
        }
    }
    warnings
}

fn connection(state: &State, stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(IDLE_TIMEOUT))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    loop {
        let request = match http::read_request(&mut reader)? {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            Err(refusal) => {
                let response = Response::text(refusal.status, refusal.message);
                return http::write_response(&mut writer, &response, false, false);
            }
        };
        state.log(&request.path);
        if !state.handle(&request, &mut writer)? || !request.keep_alive {
            return Ok(());
        }
    }
}

fn runtime_route(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix('/')?;
    let (head, relative) = rest.split_once('/')?;
    let family = head.strip_suffix("-thread-runtime")?;
    Some((family, relative))
}

fn module_file_allowed(file: &str) -> bool {
    file == "manifest.json"
        || file == "LEGAL-NOTICE.txt"
        || file.strip_suffix(".wasm").is_some_and(|stem| {
            stem.len() == 64
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

fn is_script(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("js" | "mjs")
    )
}

fn is_html(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()) == Some("html")
}

impl State {
    fn log(&self, path: &str) {
        if let Some(log) = &self.request_log {
            if let Ok(mut file) = log.lock() {
                let time_ns = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_nanos())
                    .unwrap_or(0);
                let _ = writeln!(file, "{}", json!({"time_ns": time_ns, "path": path}));
            }
        }
    }

    /// Setup warnings, recomputed when older than [`REVISION_REUSE`], so they
    /// clear as soon as the missing files appear.
    fn warnings(&self) -> Vec<String> {
        let mut cached = self
            .warnings
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some((at, warnings)) = cached.as_ref() {
            if at.elapsed() < REVISION_REUSE {
                return warnings.clone();
            }
        }
        let warnings = collect_warnings(&self.www, &self.sites);
        *cached = Some((Instant::now(), warnings.clone()));
        warnings
    }

    fn revision(&self) -> String {
        let mut cached = self
            .revision
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some((at, revision)) = cached.as_ref() {
            if at.elapsed() < REVISION_REUSE {
                return revision.clone();
            }
        }
        let mut paths: Vec<PathBuf> = assets::walk(&self.www);
        for site in &self.sites {
            paths.push(site.manifest.clone());
            for mount in &site.mounts {
                match &mount.files {
                    Some(files) => paths.extend(files.iter().map(|file| mount.dir.join(file))),
                    None => paths.extend(assets::walk(&mount.dir)),
                }
            }
            paths.extend(site.pages.iter().filter_map(|page| page.file.clone()));
            for route in &site.data {
                if let DataSource::File(path) = &route.source {
                    paths.push(path.clone());
                }
                paths.extend(route.inputs.iter().cloned());
            }
            if let Some(modules) = &site.modules {
                paths.extend(
                    modules
                        .families
                        .iter()
                        .map(|family| modules.dir.join(format!("{family}-wasm/manifest.json"))),
                );
            }
            paths.extend(
                site.runtimes
                    .iter()
                    .map(|runtime| runtime.dir.join("manifest.json")),
            );
        }
        let revision = assets::stat_signature(paths.iter().map(PathBuf::as_path))
            [..assets::REVISION_LEN]
            .to_owned();
        *cached = Some((Instant::now(), revision.clone()));
        revision
    }

    /// The address that replaces `route`, if a site redirects it.
    fn redirect(&self, route: &str) -> Option<&str> {
        let route = if route == "/core/" {
            "/core/index.html"
        } else {
            route
        };
        match self.exact.get(route) {
            Some(Target::Redirect(to)) => Some(to),
            _ => None,
        }
    }

    fn resolve(&self, path: &str) -> Resolved {
        if let Some(to) = self.redirect(path) {
            return Resolved::Redirect(to.to_owned());
        }
        match path {
            // A site may bring its own front page.
            "/" if !self.exact.contains_key("/") => return Resolved::Embedded("home.html"),
            "/runs" | "/runs/" => return Resolved::Embedded("runs.html"),
            _ if path
                .strip_prefix("/sections/")
                .is_some_and(|id| SECTION_IDS.contains(&id)) =>
            {
                return Resolved::Embedded("section.html")
            }
            "/favicon.ico" => return Resolved::Favicon,
            "/api/nav" => return Resolved::Nav,
            "/api/runs" => return Resolved::RunsApi,
            _ => {}
        }
        if let Some((file, _)) = path
            .strip_prefix("/_shell/fonts/")
            .and_then(|name| FONT_FILES.iter().find(|(file, _)| *file == name))
        {
            return Resolved::Font(file);
        }
        if let Some(name) = path.strip_prefix("/_shell/") {
            return match SHELL_FILES.iter().find(|(file, _, _)| *file == name) {
                Some((file, _, _)) => Resolved::Embedded(file),
                None => Resolved::Missing,
            };
        }
        if let Some(rest) = path.strip_prefix("/api/runs/") {
            return match rest.split_once('/') {
                None if site::is_slug(rest) => Resolved::RunApi(rest.to_owned()),
                Some((id, "events")) if site::is_slug(id) => Resolved::RunEvents(id.to_owned()),
                _ => Resolved::Missing,
            };
        }
        if let Some(id) = path.strip_prefix("/runs/") {
            return if site::is_slug(id) {
                Resolved::RunPage(id.to_owned())
            } else {
                Resolved::Missing
            };
        }
        if let Some(relative) = path.strip_prefix("/core/") {
            let relative = if relative.is_empty() || relative.ends_with('/') {
                format!("{relative}index.html")
            } else {
                relative.to_owned()
            };
            return self.contained(&self.www, &relative, None);
        }
        if let Some(rest) = path.strip_prefix("/modules/") {
            let Some((family, file)) = rest.split_once('/') else {
                return Resolved::Missing;
            };
            let Some(&site) = self.modules.get(family) else {
                return Resolved::Missing;
            };
            if !module_file_allowed(file) {
                return Resolved::Missing;
            }
            let modules = self.sites[site]
                .modules
                .as_ref()
                .expect("registered modules");
            let path = modules.dir.join(format!("{family}-wasm")).join(file);
            let kind = if file.ends_with(".wasm") {
                Kind::Immutable
            } else {
                Kind::Asset
            };
            return if path.is_file() {
                Resolved::Static { path, kind }
            } else {
                Resolved::Missing
            };
        }
        if let Some((family, relative)) = runtime_route(path) {
            if let Some(&(site, index)) = self.runtimes.get(family) {
                let dir = &self.sites[site].runtimes[index].dir;
                let allowed = relative == "manifest.json"
                    || std::fs::read(dir.join("manifest.json"))
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                        .and_then(|manifest| {
                            manifest["assets"].as_array().map(|assets| {
                                assets
                                    .iter()
                                    .any(|asset| asset["path"].as_str() == Some(relative))
                            })
                        })
                        .unwrap_or(false);
                return if allowed && http::normalize_path(&format!("/{relative}")).is_ok() {
                    Resolved::Static {
                        path: dir.join(relative),
                        kind: Kind::Runtime,
                    }
                } else {
                    Resolved::Missing
                };
            }
        }
        if let Some(target) = self.exact.get(path) {
            return match target {
                Target::Page { site, page } => {
                    let page = &self.sites[*site].pages[*page];
                    Resolved::Static {
                        path: page.file.clone().expect("file page"),
                        kind: Kind::Html {
                            shell: page.shell,
                            preload: Some(*site),
                        },
                    }
                }
                Target::File { site, path } => Resolved::Static {
                    path: path.clone(),
                    kind: if is_html(path) {
                        Kind::Html {
                            shell: true,
                            preload: Some(*site),
                        }
                    } else {
                        Kind::Asset
                    },
                },
                Target::Data { site, index } => Resolved::Data {
                    site: *site,
                    index: *index,
                    params: Vec::new(),
                },
                Target::Redirect(to) => Resolved::Redirect(to.clone()),
            };
        }
        for &(site, index) in &self.param_data {
            if let Some(params) = self.sites[site].data[index].route.matches(path) {
                return Resolved::Data {
                    site,
                    index,
                    params,
                };
            }
        }
        for &(site, index) in &self.param_pages {
            let page = &self.sites[site].pages[index];
            let Ok(route) = site::Route::parse(&page.route) else {
                continue;
            };
            if let Some(params) = route.matches(path) {
                // A run parameter must name a known run, as for data routes.
                if params.iter().any(|(name, value)| {
                    name == "run" && runs::find(&self.run_roots, value).is_none()
                }) {
                    return Resolved::Missing;
                }
                return Resolved::Static {
                    path: page.file.clone().expect("file page"),
                    kind: Kind::Html {
                        shell: page.shell,
                        preload: Some(site),
                    },
                };
            }
        }
        for (prefix, site, mount) in &self.prefixes {
            if let Some(relative) = path.strip_prefix(prefix.as_str()) {
                let dir = &self.sites[*site].mounts[*mount].dir;
                let relative = if relative.is_empty() || relative.ends_with('/') {
                    format!("{relative}index.html")
                } else {
                    relative.to_owned()
                };
                if let resolved @ Resolved::Static { .. } =
                    self.contained(dir, &relative, Some(*site))
                {
                    return resolved;
                }
            }
        }
        Resolved::Missing
    }

    /// Resolve `relative` inside `dir`, refusing anything that escapes it
    /// through symbolic links.
    fn contained(&self, dir: &Path, relative: &str, preload: Option<usize>) -> Resolved {
        let candidate = dir.join(relative);
        let (Ok(real), Ok(root)) = (candidate.canonicalize(), dir.canonicalize()) else {
            return Resolved::Missing;
        };
        if !real.starts_with(&root) || !real.is_file() {
            return Resolved::Missing;
        }
        let kind = if is_html(&candidate) {
            Kind::Html {
                shell: true,
                preload,
            }
        } else {
            Kind::Asset
        };
        Resolved::Static {
            path: candidate,
            kind,
        }
    }

    /// Whether an absolute URL path names a static asset that may be served
    /// from the revision namespace.
    fn revisionable(&self, path: &str) -> bool {
        // Module and runtime namespaces move as a whole, including their bare
        // directory URLs, so code that derives one URL from another by prefix
        // sees a consistent revision.
        // The whole module namespace, including the bare prefix and
        // template-literal URLs that interpolate the family name.
        if path.starts_with("/modules/") && !self.modules.is_empty() {
            return true;
        }
        if let Some((family, _)) = runtime_route(path) {
            if self.runtimes.contains_key(family) {
                return true;
            }
        }
        match self.resolve(path) {
            Resolved::Static { kind, .. } => !matches!(kind, Kind::Html { .. }),
            Resolved::Data {
                site,
                index,
                params,
            } => params.is_empty() && self.sites[site].data[index].deterministic(),
            _ => false,
        }
    }

    fn prelude_for(&self, request_path: &str, path: &Path, kind: Kind) -> Option<&str> {
        if self.loopback || kind == Kind::Runtime || !is_script(path) {
            return None;
        }
        let prelude = self
            .sites
            .iter()
            .find_map(|site| site.lan_prelude.as_ref())?;
        let excluded = request_path == prelude.module
            || prelude
                .exclude
                .iter()
                .any(|prefix| request_path.starts_with(prefix.as_str()));
        (!excluded).then_some(prelude.module.as_str())
    }

    fn preload_list(&self, site: usize, revision: &str) -> Vec<String> {
        let prefix = format!("/_assets/{revision}");
        let wanted = |path: &Path| {
            matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("js" | "mjs" | "json" | "wasm")
            ) && !path.to_string_lossy().contains(".test.")
        };
        let mut urls = Vec::new();
        for (route, target) in &self.exact {
            match target {
                Target::File { site: owner, path }
                    if *owner == site && wanted(path) && path.is_file() =>
                {
                    urls.push(format!("{prefix}{route}"))
                }
                Target::Data { site: owner, index } if *owner == site => {
                    let data = &self.sites[site].data[*index];
                    let preloadable = match &data.source {
                        DataSource::File(path) => wanted(path) && path.is_file(),
                        DataSource::Command(_) => {
                            data.deterministic()
                                && data.content_type.starts_with("application/json")
                        }
                    };
                    if preloadable {
                        urls.push(format!("{prefix}{route}"));
                    }
                }
                _ => {}
            }
        }
        for path in assets::walk(&self.www) {
            if wanted(&path) {
                if let Ok(relative) = path.strip_prefix(&self.www) {
                    urls.push(format!("{prefix}/core/{}", relative.display()));
                }
            }
        }
        if let Some(modules) = &self.sites[site].modules {
            for family in &modules.families {
                let manifest = modules.dir.join(format!("{family}-wasm/manifest.json"));
                let Ok(bytes) = std::fs::read(&manifest) else {
                    continue;
                };
                urls.push(format!("{prefix}/modules/{family}/manifest.json"));
                if let Some(artifact) = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|value| value["artifact"].as_str().map(str::to_owned))
                {
                    if module_file_allowed(&artifact) && artifact.ends_with(".wasm") {
                        urls.push(format!("{prefix}/modules/{family}/{artifact}"));
                    }
                }
            }
        }
        for runtime in &self.sites[site].runtimes {
            let Ok(bytes) = std::fs::read(runtime.dir.join("manifest.json")) else {
                continue;
            };
            urls.push(format!(
                "{prefix}/{}-thread-runtime/manifest.json",
                runtime.family
            ));
            if let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) {
                for asset in manifest["assets"].as_array().into_iter().flatten() {
                    if let Some(path) = asset["path"].as_str() {
                        urls.push(format!("{prefix}/{}-thread-runtime/{path}", runtime.family));
                    }
                }
            }
        }
        urls.sort();
        urls.dedup();
        urls
    }

    fn handle(&self, request: &Request, out: &mut TcpStream) -> std::io::Result<bool> {
        let mut path = request.path.as_str();
        let mut versioned = false;
        let revision = self.revision();
        if let Some(rest) = path.strip_prefix("/_assets/") {
            let Some((requested, tail)) = rest.split_once('/') else {
                return self.send(out, request, Response::text(404, "not found"));
            };
            if requested != revision {
                return self.send(
                    out,
                    request,
                    Response::text(409, "The served assets changed; reload the page."),
                );
            }
            path = &request.path[("/_assets/".len() + requested.len())..];
            if tail.is_empty() {
                return self.send(out, request, Response::text(404, "not found"));
            }
            versioned = true;
        }
        match self.resolve(path) {
            Resolved::Favicon => {
                let mut response = Response::new(204, "image/x-icon", Vec::new());
                response.header("Cache-Control", "max-age=86400");
                self.send(out, request, response)
            }
            Resolved::Missing => self.send(out, request, Response::text(404, "not found")),
            // A temporary redirect: the same local address may later belong to
            // a server without this site. Browsers carry the reader's fragment
            // over when the new address names none.
            Resolved::Redirect(to) => {
                let mut response = Response::text(302, format!("This page is now at {to}"));
                let query = &request.query;
                let plain = query.bytes().all(|b| b.is_ascii_graphic());
                let location = if query.is_empty() || !plain {
                    to
                } else {
                    match to.split_once('#') {
                        Some((page, part)) => format!("{page}?{query}#{part}"),
                        None => format!("{to}?{query}"),
                    }
                };
                response.header("Location", location);
                self.send(out, request, response)
            }
            Resolved::Font(name) => {
                let (_, bytes) = FONT_FILES
                    .iter()
                    .find(|(file, _)| *file == name)
                    .expect("embedded font");
                let mut response = Response::new(200, "font/woff2", bytes.to_vec());
                response.header("Cache-Control", "public, max-age=604800");
                self.send(out, request, response)
            }
            Resolved::Embedded(name) => {
                let (content_type, text) = shell_file(name).expect("embedded file");
                let body = if content_type.starts_with("text/html") {
                    assets::inject_head(text, SHELL_SNIPPET).into_bytes()
                } else {
                    text.as_bytes().to_vec()
                };
                self.send_cached(out, request, content_type, body, false)
            }
            Resolved::RunPage(id) => {
                if runs::find(&self.run_roots, &id).is_none() {
                    return self.send(out, request, Response::text(404, "no such run"));
                }
                let (content_type, text) = shell_file("run.html").expect("embedded file");
                let body = assets::inject_head(text, SHELL_SNIPPET).into_bytes();
                self.send_cached(out, request, content_type, body, false)
            }
            Resolved::Nav => self.send(out, request, Response::json(&self.nav())),
            Resolved::RunsApi => {
                let list: Vec<Value> = runs::discover(&self.run_roots)
                    .iter()
                    .map(|run| runs::summary(run, runs::status(run).as_ref()))
                    .collect();
                self.send(
                    out,
                    request,
                    Response::json(&json!({"roots": self.run_roots, "runs": list})),
                )
            }
            Resolved::RunApi(id) => match runs::find(&self.run_roots, &id) {
                None => self.send(out, request, Response::text(404, "no such run")),
                Some(run) => {
                    let live = runs::status(&run);
                    let length = runs::ledger_len(&run);
                    let (ledger, offset) = runs::ledger_lines(&run, 0, length);
                    let body = json!({
                        "run": runs::summary(&run, live.as_ref()),
                        "status": live,
                        "ledger": ledger,
                        "ledger_offset": offset,
                    });
                    self.send(out, request, Response::json(&body))
                }
            },
            Resolved::RunEvents(id) => match runs::find(&self.run_roots, &id) {
                None => self.send(out, request, Response::text(404, "no such run")),
                Some(run) => {
                    if request.method == Method::Head {
                        http::write_event_stream_head(out)?;
                        return Ok(false);
                    }
                    let from = request
                        .query
                        .split('&')
                        .find_map(|pair| pair.strip_prefix("from="))
                        .and_then(|value| value.parse::<u64>().ok());
                    event_stream(out, &run, from)?;
                    Ok(false)
                }
            },
            Resolved::Data {
                site,
                index,
                mut params,
            } => {
                let route = &self.sites[site].data[index];
                if let Some((_, id)) = params.iter().find(|(name, _)| name == "run") {
                    match runs::find(&self.run_roots, id) {
                        Some(run) => params.push(("run_dir".into(), run.dir.display().to_string())),
                        None => return self.send(out, request, Response::text(404, "no such run")),
                    }
                }
                let roots = std::env::join_paths(&self.run_roots)
                    .map(|joined| joined.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let env = [("ERGODIS_SERVE_RUN_ROOTS", roots)];
                match data::produce(route, &self.sites[site].root, &params, &self.cache, &env) {
                    Err(failure) => self.send(
                        out,
                        request,
                        Response::text(failure.status, failure.message),
                    ),
                    Ok(body) => {
                        let content_type = route.content_type.clone();
                        let deterministic = params.is_empty() && route.deterministic();
                        if content_type.starts_with("text/html") {
                            let html = assets::rewrite_urls(
                                &String::from_utf8_lossy(&body),
                                &revision,
                                |url| self.revisionable(url),
                            );
                            let html = self.decorate_html(html, true, Some(site), &revision);
                            self.send_cached(out, request, &content_type, html.into_bytes(), false)
                        } else if deterministic {
                            self.send_cached(out, request, &content_type, body, versioned)
                        } else {
                            let mut response = Response::new(200, &content_type, body);
                            response.header("Cache-Control", "no-store");
                            self.send(out, request, response)
                        }
                    }
                }
            }
            Resolved::Static { path: file, kind } => {
                let Ok(bytes) = std::fs::read(&file) else {
                    return self.send(out, request, Response::text(404, "not found"));
                };
                let content_type = http::content_type(&file);
                let mut body = bytes;
                if let Some(module) = self.prelude_for(path, &file, kind) {
                    let mut prefixed = format!("import '{module}';\n").into_bytes();
                    prefixed.extend_from_slice(&body);
                    body = prefixed;
                }
                let rewrite = kind != Kind::Runtime
                    && (matches!(kind, Kind::Html { .. }) || (versioned && is_script(&file)));
                if rewrite {
                    if let Ok(text) = std::str::from_utf8(&body) {
                        body = assets::rewrite_urls(text, &revision, |url| self.revisionable(url))
                            .into_bytes();
                    }
                }
                if let Kind::Html { shell, preload } = kind {
                    let html = String::from_utf8_lossy(&body).into_owned();
                    body = self
                        .decorate_html(html, shell, preload, &revision)
                        .into_bytes();
                }
                let immutable = versioned || kind == Kind::Immutable;
                self.send_cached(out, request, content_type, body, immutable)
            }
        }
    }

    /// Add the navigation shell and, for sites that declare one, the
    /// speculative preload manifest and its loader.
    fn decorate_html(
        &self,
        mut html: String,
        shell: bool,
        site: Option<usize>,
        revision: &str,
    ) -> String {
        if shell {
            html = assets::inject_head(&html, SHELL_SNIPPET);
        }
        if let Some((site, module)) = site.and_then(|site| {
            self.sites[site]
                .preload
                .as_deref()
                .map(|module| (site, module))
        }) {
            let list = serde_json::to_string(&self.preload_list(site, revision))
                .unwrap_or_default()
                .replace("</", "<\\/");
            html = assets::inject_body_end(
                &html,
                &format!(
                    r#"<script id="ergodis-preload-assets" type="application/json">{list}</script><script type="module" src="/_assets/{revision}{module}"></script>"#
                ),
            );
        }
        html
    }

    fn nav(&self) -> Value {
        let mut sections: Vec<(Section, Vec<Value>)> = [
            Section::Campaigns,
            Section::Demos,
            Section::Docs,
            Section::Examples,
            Section::Library,
        ]
        .into_iter()
        .filter(|section| !self.hidden_sections.contains(section))
        .map(|section| (section, Vec::new()))
        .collect();
        // A site may give a core page its own title and place, or replace it.
        let replaced = |route: &str| {
            self.redirect(route).is_some()
                || self
                    .sites
                    .iter()
                    .flat_map(|site| &site.pages)
                    .any(|page| page.route == route)
        };
        for (section, group, route, title, summary) in CORE_PAGES {
            if replaced(route) {
                continue;
            }
            if let Some((_, pages)) = sections.iter_mut().find(|(s, _)| *s == section) {
                pages.push(
                    json!({"route": route, "title": title, "summary": summary, "site": "core",
                    "group": (!group.is_empty()).then_some(group), "order": 50}),
                );
            }
        }
        let mut run_views = Vec::new();
        for site in &self.sites {
            for page in &site.pages {
                if page.route.contains("{run}") {
                    run_views.push(json!({"route": page.route, "title": page.title, "summary": page.summary, "site": site.name}));
                    continue;
                }
                if let Some(section) = page.section {
                    if let Some((_, pages)) = sections.iter_mut().find(|(s, _)| *s == section) {
                        pages.push(json!({"route": page.route, "title": page.title, "summary": page.summary, "site": site.name, "group": page.group, "order": page.order}));
                    }
                }
            }
        }
        // Startup refuses a problem titled by two sites, so each identifier
        // has at most one entry.
        let mut problems = serde_json::Map::new();
        for site in &self.sites {
            for (id, problem) in &site.problems {
                problems.insert(
                    id.clone(),
                    json!({"title": problem.title, "summary": problem.summary, "site": site.name}),
                );
            }
        }
        // A reader of the navigation may leave sections out, so every place is
        // named, whether or not a section here lists the page.
        let mut trails = Vec::new();
        for (route, trail) in self.sites.iter().flat_map(|site| &site.trails) {
            let core = CORE_PAGES
                .iter()
                .find(|page| page.2 == route)
                .map(|page| page.3);
            let own = || {
                let mut pages = self.sites.iter().flat_map(|site| &site.pages);
                pages
                    .find(|page| page.route == *route)
                    .map(|page| page.title.as_str())
            };
            if let Some(title) = own().or(core) {
                trails.push(json!({"route": route, "title": title,
                    "section": trail.section.as_str(), "group": trail.group}));
            }
        }
        // Lower order first; equal orders keep declaration order.
        for (_, pages) in &mut sections {
            pages.sort_by_key(|page| page["order"].as_i64().unwrap_or(100));
        }
        let titles = |section: Section| match section {
            Section::Campaigns => "Campaigns",
            Section::Library => "Library",
            Section::Examples => "Examples",
            Section::Demos => "Demos",
            Section::Docs => "Docs",
        };
        json!({
            "sections": sections
                .into_iter()
                .filter(|(_, pages)| !pages.is_empty())
                .map(|(section, pages)| json!({"id": section.as_str(), "title": titles(section), "pages": pages}))
                .collect::<Vec<_>>(),
            "run_views": run_views,
            "trails": trails,
            "problems": problems,
            "sites": self.sites.iter().map(|site| json!({"name": site.name, "title": site.title})).collect::<Vec<_>>(),
            "warnings": self.warnings(),
            "revision": self.revision(),
        })
    }

    fn send(
        &self,
        out: &mut TcpStream,
        request: &Request,
        response: Response,
    ) -> std::io::Result<bool> {
        http::write_response(
            out,
            &response,
            request.method == Method::Head,
            request.keep_alive,
        )?;
        Ok(true)
    }

    fn send_cached(
        &self,
        out: &mut TcpStream,
        request: &Request,
        content_type: &str,
        body: Vec<u8>,
        immutable: bool,
    ) -> std::io::Result<bool> {
        let etag = format!("\"{}\"", assets::hex(&Sha256::digest(&body)));
        let cache = if immutable {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        if request.header("if-none-match") == Some(etag.as_str()) {
            let mut response = Response::new(304, content_type, Vec::new());
            response.headers.clear();
            response.header("ETag", etag).header("Cache-Control", cache);
            return self.send(out, request, response);
        }
        let mut response = Response::new(200, content_type, body);
        response.header("ETag", etag).header("Cache-Control", cache);
        self.send(out, request, response)
    }
}

fn send_event(out: &mut TcpStream, name: &str, data: &Value) -> std::io::Result<()> {
    out.write_all(format!("event: {name}\ndata: {data}\n\n").as_bytes())?;
    out.flush()
}

/// Stream a run's status and new ledger lines until the client disconnects.
fn event_stream(out: &mut TcpStream, run: &runs::Run, from: Option<u64>) -> std::io::Result<()> {
    http::write_event_stream_head(out)?;
    let length = runs::ledger_len(run);
    let (lines, mut offset) = runs::ledger_lines(run, from.unwrap_or(0).min(length), length);
    let mut last_status = runs::status(run);
    send_event(
        out,
        "snapshot",
        &json!({"run": runs::summary(run, last_status.as_ref()), "status": last_status, "ledger": lines, "ledger_offset": offset}),
    )?;
    let mut last_write = Instant::now();
    let mut ticks: u32 = 0;
    loop {
        std::thread::sleep(EVENT_POLL);
        ticks = ticks.wrapping_add(1);
        let length = runs::ledger_len(run);
        if length < offset {
            offset = 0;
        }
        if length > offset {
            let (lines, next) = runs::ledger_lines(run, offset, length);
            offset = next;
            if !lines.is_empty() {
                send_event(
                    out,
                    "ledger",
                    &json!({"lines": lines, "ledger_offset": offset}),
                )?;
                last_write = Instant::now();
            }
        }
        if ticks.is_multiple_of(2) {
            let status = runs::status(run);
            if status != last_status {
                send_event(
                    out,
                    "status",
                    &json!({"status": status, "live": status.is_some()}),
                )?;
                last_status = status;
                last_write = Instant::now();
            }
        }
        if last_write.elapsed() >= EVENT_HEARTBEAT {
            out.write_all(b": heartbeat\n\n")?;
            out.flush()?;
            last_write = Instant::now();
        }
    }
}
