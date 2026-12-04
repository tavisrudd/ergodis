//! Site data routes: files and bounded commands.
//!
//! A command route runs its argument vector directly, without a shell, in the
//! site directory with standard input closed. Route parameters replace
//! `{name}` placeholders inside arguments. Output is bounded, the process is
//! killed at its deadline, and failures become structured HTTP errors.

use crate::assets::stat_signature;
use crate::site::{DataRoute, DataSource};
use std::collections::HashMap;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const STDERR_BOUND: u64 = 16 * 1024;

pub struct Failure {
    pub status: u16,
    pub message: String,
}

fn fail(status: u16, message: impl Into<String>) -> Failure {
    Failure {
        status,
        message: message.into(),
    }
}

struct Cached {
    at: Instant,
    signature: String,
    body: Vec<u8>,
}

#[derive(Default)]
pub struct Cache {
    entries: Mutex<HashMap<String, Cached>>,
}

impl Cache {
    fn get(&self, key: &str, route: &DataRoute, signature: &str) -> Option<Vec<u8>> {
        let entries = self.entries.lock().ok()?;
        let entry = entries.get(key)?;
        let fresh_by_ttl =
            route.ttl_ms > 0 && entry.at.elapsed().as_millis() < route.ttl_ms as u128;
        let fresh_by_inputs = !route.inputs.is_empty() && entry.signature == signature;
        (fresh_by_ttl || fresh_by_inputs).then(|| entry.body.clone())
    }

    fn put(&self, key: String, signature: String, body: &[u8]) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(
                key,
                Cached {
                    at: Instant::now(),
                    signature,
                    body: body.to_vec(),
                },
            );
        }
    }
}

/// Produce a data route's body for the given parameter bindings.
pub fn produce(
    route: &DataRoute,
    site_root: &Path,
    params: &[(String, String)],
    cache: &Cache,
    env: &[(&str, String)],
) -> Result<Vec<u8>, Failure> {
    match &route.source {
        DataSource::File(path) => {
            std::fs::read(path).map_err(|error| fail(404, format!("{}: {error}", route.route.text)))
        }
        DataSource::Command(argv) => {
            let key = std::iter::once(route.route.text.as_str())
                .chain(params.iter().map(|(_, value)| value.as_str()))
                .collect::<Vec<_>>()
                .join("\u{0}");
            let signature = stat_signature(route.inputs.iter().map(PathBuf::as_path));
            if let Some(body) = cache.get(&key, route, &signature) {
                return Ok(body);
            }
            let argv: Vec<String> = argv
                .iter()
                .map(|argument| substitute(argument, params))
                .collect();
            let body = run(&argv, site_root, env, route.timeout_ms, route.max_bytes)?;
            if route.ttl_ms > 0 || !route.inputs.is_empty() {
                cache.put(key, signature, &body);
            }
            Ok(body)
        }
    }
}

fn substitute(argument: &str, params: &[(String, String)]) -> String {
    let mut result = argument.to_owned();
    for (name, value) in params {
        result = result.replace(&format!("{{{name}}}"), value);
    }
    result
}

#[cfg(unix)]
fn kill_process_group(child: &std::process::Child) {
    const SIGKILL: std::ffi::c_int = 9;
    unsafe extern "C" {
        fn kill(pid: i32, signal: std::ffi::c_int) -> std::ffi::c_int;
    }
    if let Ok(group) = i32::try_from(child.id()) {
        if group > 0 {
            // SAFETY: POSIX kill takes integer arguments; the child was placed
            // in its own process group with this positive identifier.
            unsafe { kill(-group, SIGKILL) };
        }
    }
}

fn run(
    argv: &[String],
    cwd: &Path,
    env: &[(&str, String)],
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<Vec<u8>, Failure> {
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in env {
        command.env(name, value);
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| fail(502, format!("cannot start {}: {error}", argv[0])))?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let out_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = (&mut stdout)
            .take((max_bytes as u64).saturating_add(1))
            .read_to_end(&mut bytes);
        // Drain the rest so the child never blocks on a full pipe.
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        result.map(|_| bytes)
    });
    let err_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut stderr).take(STDERR_BOUND).read_to_end(&mut bytes);
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        bytes
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    #[cfg(unix)]
    let drain_deadline = deadline + Duration::from_millis(25);
    let status = loop {
        #[cfg(unix)]
        let complete = out_reader.is_finished() && err_reader.is_finished();
        #[cfg(not(unix))]
        let complete = true;
        // Do not reap while readers are unfinished: the unreaped group leader
        // reserves its identifier until timeout cleanup has signalled the group.
        if complete {
            // Closed pipes do not imply exit; a command can close them early.
            if let Some(status) = child
                .try_wait()
                .map_err(|error| fail(502, format!("waiting for {}: {error}", argv[0])))?
            {
                break status;
            }
        }
        if Instant::now() >= deadline {
            // Allow a short bounded drain for EOF and reader scheduling at exit,
            // including when the command finished just before the deadline.
            #[cfg(unix)]
            if !complete && Instant::now() < drain_deadline {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            #[cfg(unix)]
            kill_process_group(&child);
            let _ = child.kill();
            let _ = child.wait();
            // A descendant using setsid can escape the group and retain pipes.
            // Readers own their read ends, so detaching can leave threads and
            // descriptors alive until those descendants close the pipes.
            #[cfg(not(unix))]
            {
                let _ = out_reader.join();
                let _ = err_reader.join();
            }
            return Err(fail(
                504,
                format!("{} exceeded its {timeout_ms} ms deadline", argv[0]),
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let stdout = out_reader
        .join()
        .map_err(|_| fail(502, "stdout reader panicked"))?
        .map_err(|error| fail(502, format!("reading {} output: {error}", argv[0])))?;
    let stderr = err_reader.join().unwrap_or_default();
    if stdout.len() > max_bytes {
        return Err(fail(
            502,
            format!("{} output exceeds its {max_bytes} byte bound", argv[0]),
        ));
    }
    if !status.success() {
        return Err(fail(
            502,
            format!(
                "{} failed ({status}): {}",
                argv[0],
                String::from_utf8_lossy(&stderr).trim()
            ),
        ));
    }
    Ok(stdout)
}
