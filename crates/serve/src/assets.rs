//! Asset revisions, URL rewriting and HTML injection.
//!
//! The asset revision is a digest of the identity (inode, size, modification
//! time) of every served static input. Pages reference static assets through
//! `/_assets/<revision>/<path>`, which the server answers with immutable
//! caching while the revision is current and with 409 once any input has
//! changed, so a page never combines assets from two builds.

use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Hex digits of the revision digest used in asset URLs.
pub const REVISION_LEN: usize = 20;
/// Bound on files visited when walking a whole-directory mount.
pub const WALK_LIMIT: usize = 50_000;

pub fn stat_signature<'a>(paths: impl IntoIterator<Item = &'a Path>) -> String {
    let mut digest = Sha256::new();
    for path in paths {
        match std::fs::metadata(path) {
            Ok(metadata) => digest.update(
                format!(
                    "{}:{}:{}:{}.{}\n",
                    path.display(),
                    metadata.ino(),
                    metadata.len(),
                    metadata.mtime(),
                    metadata.mtime_nsec()
                )
                .as_bytes(),
            ),
            Err(_) => digest.update(format!("{}:missing\n", path.display()).as_bytes()),
        }
    }
    hex(&digest.finalize())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Every regular file below `dir`, in sorted order, bounded by [`WALK_LIMIT`].
pub fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if files.len() < WALK_LIMIT {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    files
}

/// Rewrite quoted absolute URLs that `revisioned` accepts to the revision
/// namespace. Relative URLs inherit the namespace from their importer.
pub fn rewrite_urls(text: &str, revision: &str, revisioned: impl Fn(&str) -> bool) -> String {
    let prefix = format!("/_assets/{revision}");
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 256);
    let mut copied = 0;
    let mut index = 0;
    while index + 1 < bytes.len() {
        let quote = bytes[index];
        if matches!(quote, b'"' | b'\'' | b'`') && bytes[index + 1] == b'/' {
            let start = index + 1;
            let end = text[start..]
                .find(|c: char| c == quote as char || c.is_whitespace() || c == '<' || c == '>')
                .map_or(text.len(), |offset| start + offset);
            let url = &text[start..end];
            let path = url.split(['?', '#']).next().unwrap_or(url);
            if !url.starts_with("//") && !url.starts_with("/_assets/") && revisioned(path) {
                out.push_str(&text[copied..start]);
                out.push_str(&prefix);
                copied = start;
            }
            index = end;
        } else {
            index += 1;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Insert `snippet` into the document head: before `</head>`, else after the
/// `<head>`, `<html>` or doctype opening, so the document never loses its
/// doctype (which would put it in quirks mode).
pub fn inject_head(html: &str, snippet: &str) -> String {
    if let Some(at) = html.find("</head>") {
        return format!("{}{snippet}{}", &html[..at], &html[at..]);
    }
    let lower = html.to_ascii_lowercase();
    for opening in ["<head", "<html", "<!doctype"] {
        if let Some(start) = lower.find(opening) {
            if let Some(end) = html[start..].find('>') {
                let at = start + end + 1;
                return format!("{}{snippet}{}", &html[..at], &html[at..]);
            }
        }
    }
    format!("{snippet}{html}")
}

/// Insert `snippet` before the last `</body>`, or at the end of the document.
pub fn inject_body_end(html: &str, snippet: &str) -> String {
    match html.rfind("</body>") {
        Some(at) => format!("{}{snippet}{}", &html[..at], &html[at..]),
        None => format!("{html}{snippet}"),
    }
}

#[cfg(test)]
mod tests;
