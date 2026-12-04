//! Read-only view of native campaign runs.
//!
//! A run directory holds the control-plane `manifest.json` and an append-only
//! `ledger.jsonl`. Runs are discovered under the configured run roots; status
//! comes from the run's control socket through the read-only `status` verb.
//! Nothing here sends a verb that changes campaign state.

use ergodis_plan::control::{read_manifest, send_request, Manifest};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Largest status response requested from a run's control socket.
const STATUS_MAX_BYTES: usize = 64 * 1024;
/// Largest ledger suffix read for one view or one event batch.
pub const LEDGER_TAIL_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug)]
pub struct Run {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// Discover runs. Each root is a run directory itself or holds run
/// directories up to two levels down. A run's identifier is its path relative
/// to the root with `/` replaced by `.` (the root's own name when the root is
/// a run), which stays stable across daemon restarts.
pub fn discover(roots: &[PathBuf]) -> Vec<Run> {
    let mut runs = Vec::new();
    for root in roots {
        if let Some(run) = load(root, root.file_name().and_then(|name| name.to_str())) {
            runs.push(run);
            continue;
        }
        for child in subdirectories(root) {
            let Some(child_name) = child
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            if let Some(run) = load(&child, Some(&child_name)) {
                runs.push(run);
                continue;
            }
            for grandchild in subdirectories(&child) {
                let Some(name) = grandchild.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if let Some(run) = load(&grandchild, Some(&format!("{child_name}.{name}"))) {
                    runs.push(run);
                }
            }
        }
    }
    runs.sort_by(|a, b| a.id.cmp(&b.id));
    runs.dedup_by(|a, b| a.id == b.id);
    runs
}

fn subdirectories(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs
}

fn load(dir: &Path, name: Option<&str>) -> Option<Run> {
    if !dir.join("manifest.json").is_file() {
        return None;
    }
    let manifest = read_manifest(dir).ok()?;
    let id: String = name?
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    crate::site::is_slug(&id).then(|| Run {
        id,
        dir: dir.to_path_buf(),
        manifest,
    })
}

pub fn find(roots: &[PathBuf], id: &str) -> Option<Run> {
    discover(roots).into_iter().find(|run| run.id == id)
}

/// Query the run's controller. `None` means no live controller answered.
pub fn status(run: &Run) -> Option<Value> {
    let response = send_request(&run.manifest, "status", json!({}), STATUS_MAX_BYTES).ok()?;
    response.ok.then(|| {
        json!({
            "epoch": response.epoch,
            "result": response.result,
        })
    })
}

pub fn ledger_len(run: &Run) -> u64 {
    std::fs::metadata(run.dir.join("ledger.jsonl"))
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

/// Read complete ledger lines in `[from, to)`, bounded to the last
/// [`LEDGER_TAIL_BYTES`]. A partially written final line is left for the next
/// read; the returned offset is where that read should start.
pub fn ledger_lines(run: &Run, from: u64, to: u64) -> (Vec<Value>, u64) {
    if from >= to {
        return (Vec::new(), from);
    }
    let start = from.max(to.saturating_sub(LEDGER_TAIL_BYTES));
    let Ok(mut file) = File::open(run.dir.join("ledger.jsonl")) else {
        return (Vec::new(), from);
    };
    // Drop the first raw segment only when the tail starts inside a line,
    // including on its closing newline; then remove empty segments.
    let skip_first = if start > from {
        let mut previous = [0];
        if file.seek(SeekFrom::Start(start - 1)).is_err() || file.read_exact(&mut previous).is_err()
        {
            return (Vec::new(), from);
        }
        previous[0] != b'\n'
    } else {
        false
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return (Vec::new(), from);
    }
    let mut bytes = Vec::with_capacity((to - start) as usize);
    if file.take(to - start).read_to_end(&mut bytes).is_err() {
        return (Vec::new(), from);
    }
    let Some(last_newline) = bytes.iter().rposition(|&byte| byte == b'\n') else {
        return (Vec::new(), start);
    };
    let complete = &bytes[..=last_newline];
    let mut lines: Vec<Value> = complete
        .split(|&byte| byte == b'\n')
        .skip(usize::from(skip_first))
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_slice(line)
                .unwrap_or_else(|_| json!({"unparsed": String::from_utf8_lossy(line)}))
        })
        .collect();
    if lines.len() > 200 {
        lines.drain(..lines.len() - 200);
    }
    (lines, start + last_newline as u64 + 1)
}

pub fn summary(run: &Run, live: Option<&Value>) -> Value {
    json!({
        "id": run.id,
        "run_id": run.manifest.run_id,
        "problem": run.manifest.problem,
        "code_commit": run.manifest.code_commit,
        "pid": run.manifest.pid,
        "dir": run.dir,
        "live": live.is_some(),
        "ledger_bytes": ledger_len(run),
    })
}
