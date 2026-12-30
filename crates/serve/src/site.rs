//! Site extension manifests.
//!
//! A site is a directory holding `site.json`. It adds static mounts, pages,
//! provider modules, threaded runtimes and data routes to the server without
//! the server knowing anything about the site's content. Relative paths
//! resolve against the site directory; a leading `~/` resolves against
//! `$HOME`.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const SITE_SCHEMA: &str = "ergodis-site-v1";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    schema: String,
    name: String,
    title: String,
    #[serde(default)]
    mounts: Vec<MountFile>,
    #[serde(default)]
    pages: Vec<PageFile>,
    #[serde(default)]
    modules: Option<ModulesFile>,
    #[serde(default)]
    runtimes: Vec<RuntimeFile>,
    #[serde(default)]
    data: Vec<DataFile>,
    #[serde(default)]
    preload: Option<PreloadFile>,
    #[serde(default)]
    lan_prelude: Option<PreludeFile>,
    #[serde(default)]
    setup: Option<String>,
    #[serde(default)]
    problems: BTreeMap<String, ProblemFile>,
    #[serde(default)]
    trails: BTreeMap<String, Trail>,
    #[serde(default)]
    redirects: BTreeMap<String, String>,
}

/// Where a page belongs when no shown section lists it, for its breadcrumbs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trail {
    pub section: Section,
    #[serde(default)]
    pub group: Option<String>,
}

/// Display text for a native run's problem identifier.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProblemFile {
    title: String,
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MountFile {
    prefix: String,
    dir: String,
    #[serde(default)]
    files: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageFile {
    route: String,
    title: String,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    section: Option<Section>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default = "default_order")]
    order: i32,
    #[serde(default = "default_true")]
    shell: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModulesFile {
    dir: String,
    families: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeFile {
    family: String,
    dir: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DataFile {
    route: String,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    command: Option<Vec<String>>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    max_bytes: Option<usize>,
    #[serde(default)]
    ttl_ms: Option<u64>,
    #[serde(default)]
    inputs: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreloadFile {
    module: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreludeFile {
    module: String,
    #[serde(default)]
    exclude: Vec<String>,
}

/// Site pages sort after the core's own pages unless they ask otherwise.
fn default_order() -> i32 {
    100
}

fn default_true() -> bool {
    true
}

/// Navigation section a page appears in.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Campaigns,
    Library,
    Examples,
    Demos,
    Docs,
}

impl Section {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Campaigns => "campaigns",
            Self::Library => "library",
            Self::Examples => "examples",
            Self::Demos => "demos",
            Self::Docs => "docs",
        }
    }
}

#[derive(Debug)]
pub struct Mount {
    pub prefix: String,
    pub dir: PathBuf,
    /// When present, only these relative paths are served.
    pub files: Option<BTreeSet<String>>,
}

#[derive(Debug, Clone)]
pub struct Page {
    pub route: String,
    pub title: String,
    pub file: Option<PathBuf>,
    pub section: Option<Section>,
    pub summary: String,
    /// Heading the page is listed under within its section.
    pub group: Option<String>,
    /// Position within its section: lower first; the core's pages use 50.
    pub order: i32,
    pub shell: bool,
}

#[derive(Debug)]
pub struct Modules {
    pub dir: PathBuf,
    pub families: Vec<String>,
}

#[derive(Debug)]
pub struct Runtime {
    pub family: String,
    pub dir: PathBuf,
}

#[derive(Debug)]
pub enum DataSource {
    File(PathBuf),
    Command(Vec<String>),
}

#[derive(Debug)]
pub struct DataRoute {
    pub route: Route,
    pub source: DataSource,
    pub content_type: String,
    pub timeout_ms: u64,
    pub max_bytes: usize,
    pub ttl_ms: u64,
    pub inputs: Vec<PathBuf>,
}

impl DataRoute {
    /// Whether the body depends only on declared files: a file route, or a
    /// command route with inputs and no time-to-live. Such routes take part
    /// in the asset revision and may be cached immutably under it.
    pub fn deterministic(&self) -> bool {
        match self.source {
            DataSource::File(_) => true,
            DataSource::Command(_) => !self.inputs.is_empty() && self.ttl_ms == 0,
        }
    }
}

#[derive(Debug)]
pub struct Prelude {
    pub module: String,
    pub exclude: Vec<String>,
}

#[derive(Debug)]
pub struct Site {
    pub name: String,
    pub title: String,
    pub root: PathBuf,
    pub manifest: PathBuf,
    pub mounts: Vec<Mount>,
    pub pages: Vec<Page>,
    pub modules: Option<Modules>,
    pub runtimes: Vec<Runtime>,
    pub data: Vec<DataRoute>,
    pub preload: Option<String>,
    pub lan_prelude: Option<Prelude>,
    /// How to build missing site assets, appended to setup warnings.
    pub setup: Option<String>,
    /// Display titles for native run problem identifiers.
    pub problems: BTreeMap<String, Problem>,
    /// Places for pages outside the shown sections, by route.
    pub trails: BTreeMap<String, Trail>,
    /// Where each replaced address leads: old route to new route, which may
    /// name a part of the new page with a fragment.
    pub redirects: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct Problem {
    pub title: String,
    pub summary: Option<String>,
}

pub const DEFAULT_COMMAND_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_COMMAND_MAX_BYTES: usize = 32 * 1024 * 1024;

/// A route pattern: literal segments and whole-segment `{name}` parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub text: String,
    segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Literal(String),
    Param(String),
}

impl Route {
    pub fn parse(text: &str) -> Result<Self> {
        if !text.starts_with('/') || text.contains("//") || text.contains('?') {
            bail!("route {text:?} must be an absolute path without a query");
        }
        let mut segments = Vec::new();
        for segment in text[1..].split('/') {
            if segment == "." || segment == ".." {
                bail!("route {text:?} contains a traversal segment");
            }
            if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    bail!("route {text:?} has an invalid parameter name");
                }
                segments.push(Segment::Param(name.to_owned()));
            } else if segment.contains(['{', '}']) {
                bail!("route {text:?} parameters must fill a whole segment");
            } else {
                segments.push(Segment::Literal(segment.to_owned()));
            }
        }
        Ok(Self {
            text: text.to_owned(),
            segments,
        })
    }

    pub fn has_params(&self) -> bool {
        self.segments
            .iter()
            .any(|segment| matches!(segment, Segment::Param(_)))
    }

    /// Match a request path, returning parameter bindings. Parameter values
    /// are restricted to a safe slug alphabet.
    pub fn matches(&self, path: &str) -> Option<Vec<(String, String)>> {
        let parts: Vec<&str> = path.strip_prefix('/')?.split('/').collect();
        if parts.len() != self.segments.len() {
            return None;
        }
        let mut params = Vec::new();
        for (segment, part) in self.segments.iter().zip(parts) {
            match segment {
                Segment::Literal(literal) if literal == part => {}
                Segment::Literal(_) => return None,
                Segment::Param(name) => {
                    if !is_slug(part) {
                        return None;
                    }
                    params.push((name.clone(), part.to_owned()));
                }
            }
        }
        Some(params)
    }
}

pub fn is_slug(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && !text.starts_with('.')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Resolve a manifest path. A leading `${NAME:-default}` takes the value of
/// environment variable `NAME`, or `default` when it is unset or empty; a
/// leading `~/` then resolves against `$HOME`, and a relative path against
/// the site directory.
pub fn expand_path(root: &Path, text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix("${") {
        if let Some((inner, tail)) = rest.split_once('}') {
            let (name, default) = inner.split_once(":-").unwrap_or((inner, ""));
            let value = std::env::var(name)
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default.to_owned());
            return expand_path(root, &format!("{value}{tail}"));
        }
    }
    if let Some(rest) = text.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    root.join(text)
}

fn checked_prefix(prefix: &str) -> Result<String> {
    let valid = prefix == "/"
        || (prefix.len() > 2
            && prefix.starts_with('/')
            && prefix.ends_with('/')
            && prefix[1..prefix.len() - 1]
                .split('/')
                .all(|segment| !segment.is_empty() && segment != "." && segment != ".."));
    if !valid {
        bail!("mount prefix {prefix:?} must start and end with '/' and contain no traversal");
    }
    Ok(prefix.to_owned())
}

fn checked_relative(text: &str) -> Result<String> {
    if text.is_empty()
        || text.starts_with('/')
        || text
            .split('/')
            .any(|segment| segment.is_empty() || segment == ".." || segment == ".")
    {
        bail!("mount file {text:?} must be a relative path without traversal");
    }
    Ok(text.to_owned())
}

impl Site {
    pub fn load(dir: &Path) -> Result<Self> {
        let root = dir
            .canonicalize()
            .with_context(|| format!("site directory {}", dir.display()))?;
        let manifest = root.join("site.json");
        let text = std::fs::read_to_string(&manifest)
            .with_context(|| format!("reading {}", manifest.display()))?;
        let file: ManifestFile = serde_json::from_str(&text)
            .with_context(|| format!("parsing {}", manifest.display()))?;
        if file.schema != SITE_SCHEMA {
            bail!(
                "{}: schema must be {SITE_SCHEMA:?}, found {:?}",
                manifest.display(),
                file.schema
            );
        }
        if !is_slug(&file.name) {
            bail!("{}: site name must be a slug", manifest.display());
        }
        let mut mounts = Vec::new();
        for mount in file.mounts {
            let files = mount
                .files
                .map(|files| files.iter().map(|f| checked_relative(f)).collect())
                .transpose()?;
            mounts.push(Mount {
                prefix: checked_prefix(&mount.prefix)?,
                dir: expand_path(&root, &mount.dir),
                files,
            });
        }
        let mut pages = Vec::new();
        for page in file.pages {
            Route::parse(&page.route)?;
            pages.push(Page {
                route: page.route,
                title: page.title,
                file: page.file.map(|file| expand_path(&root, &file)),
                section: page.section,
                group: page.group,
                order: page.order,
                summary: page.summary,
                shell: page.shell,
            });
        }
        for (from, to) in &file.redirects {
            for route in [from, to] {
                let parsed =
                    Route::parse(route).with_context(|| format!("redirect {from:?} to {to:?}"))?;
                if parsed.has_params() || !route.bytes().all(|b| b.is_ascii_graphic()) {
                    bail!("redirect {from:?} to {to:?} must name two fixed addresses");
                }
            }
        }
        let mut problems = BTreeMap::new();
        for (id, problem) in file.problems {
            if id.is_empty() || problem.title.trim().is_empty() {
                bail!(
                    "{}: problem titles need a non-empty identifier and title",
                    manifest.display()
                );
            }
            problems.insert(
                id,
                Problem {
                    title: problem.title,
                    summary: problem.summary,
                },
            );
        }
        let modules = match file.modules {
            Some(modules) => {
                for family in &modules.families {
                    if !is_slug(family) {
                        bail!("module family {family:?} must be a slug");
                    }
                }
                Some(Modules {
                    dir: expand_path(&root, &modules.dir),
                    families: modules.families,
                })
            }
            None => None,
        };
        let mut runtimes = Vec::new();
        for runtime in file.runtimes {
            if !is_slug(&runtime.family) {
                bail!("runtime family {:?} must be a slug", runtime.family);
            }
            runtimes.push(Runtime {
                family: runtime.family,
                dir: expand_path(&root, &runtime.dir),
            });
        }
        let mut data = Vec::new();
        for entry in file.data {
            let route = Route::parse(&entry.route)?;
            let source = match (entry.file, entry.command) {
                (Some(file), None) => {
                    if route.has_params() {
                        bail!("file data route {:?} cannot have parameters", entry.route);
                    }
                    DataSource::File(expand_path(&root, &file))
                }
                (None, Some(command)) if !command.is_empty() => DataSource::Command(command),
                _ => bail!(
                    "data route {:?} needs exactly one of file or command",
                    entry.route
                ),
            };
            let content_type = entry.content_type.unwrap_or_else(|| match &source {
                DataSource::File(path) => crate::http::content_type(path).to_owned(),
                DataSource::Command(_) => "application/json".to_owned(),
            });
            data.push(DataRoute {
                route,
                source,
                content_type,
                timeout_ms: entry.timeout_ms.unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS),
                max_bytes: entry.max_bytes.unwrap_or(DEFAULT_COMMAND_MAX_BYTES),
                ttl_ms: entry.ttl_ms.unwrap_or(0),
                inputs: entry
                    .inputs
                    .iter()
                    .map(|input| expand_path(&root, input))
                    .collect(),
            });
        }
        Ok(Self {
            name: file.name,
            title: file.title,
            manifest,
            mounts,
            pages,
            modules,
            runtimes,
            data,
            preload: file.preload.map(|preload| preload.module),
            lan_prelude: file.lan_prelude.map(|prelude| Prelude {
                module: prelude.module,
                exclude: prelude.exclude,
            }),
            setup: file.setup,
            problems,
            trails: file.trails,
            redirects: file.redirects,
            root,
        })
    }
}

#[cfg(test)]
mod tests;
