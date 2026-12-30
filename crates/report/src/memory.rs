//! The memory this process may still use, as the system reports it. For the solvers
//! of this workspace, whose reports name the limits that follow from it; it is no part
//! of the crate's interface.

use std::io::Read;

/// The least of the free memory, the room under the limits of the process's
/// cgroup and of each group above it, and the address space left; `None` on a
/// system that does not report its free memory, such as macOS or WebAssembly.
/// Read outside any search.
pub fn available_bytes() -> Option<u64> {
    available_in(&start_of)
}

/// Most of `available` bytes that one search takes: three quarters. The rest is for what
/// a search does not count, and for other processes.
pub fn most_to_take(available: u64) -> u64 {
    available / 4 * 3
}

/// The first 4096 bytes of the file at `path`, taken by one read. The kernel
/// gives at least that much of these files at once, and what is looked for
/// stands before their ends. Growing a string to the end of each takes more
/// instructions, which would show in the time of small scripts.
fn start_of(path: &str) -> Option<String> {
    let mut text = vec![0; 4096];
    let read = std::fs::File::open(path).ok()?.read(&mut text).ok()?;
    text.truncate(read);
    // The name of a process or a group can hold any bytes, and a character can be
    // cut at the end. The numbers beside it still count.
    Some(String::from_utf8(text).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into()))
}

/// [`available_bytes`] on the system whose files `read` gives.
fn available_in(read: &dyn Fn(&str) -> Option<String>) -> Option<u64> {
    let meminfo = read("/proc/meminfo")?;
    let mut free = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<u64>()
        .ok()?
        .saturating_mul(1024);
    free = cgroup_room(read, free);
    if let Some(room) = address_room(read) {
        free = free.min(room);
    }
    Some(free)
}

/// The least of `free` and the room under the `memory.max` of the process's
/// cgroup v2 and of the groups above it, up to the root that the process sees.
/// The file cache of a group counts as room, as it does in `MemAvailable`: the
/// system gives it back when a process of the group asks for memory.
fn cgroup_room(read: &dyn Fn(&str) -> Option<String>, free: u64) -> u64 {
    let groups = read("/proc/self/cgroup").unwrap_or_default();
    let Some(group) = groups.lines().find_map(|l| l.strip_prefix("0::")) else {
        return free;
    };
    let mut group = group.trim_end_matches('/');
    let mut least = free;
    loop {
        let file = |name: &str| read(&format!("/sys/fs/cgroup{group}/{name}"));
        let bytes = |name: &str| -> Option<u64> { file(name)?.trim().parse().ok() };
        // A group without a limit says `max`.
        if let Some(max) = bytes("memory.max") {
            if let Some(used) = bytes("memory.current") {
                // The cache only adds room, so it can matter only here.
                if max.saturating_sub(used) < least {
                    let cache = file("memory.stat").map_or(0, |stat| file_cache(&stat));
                    let room = max.saturating_sub(used.saturating_sub(cache));
                    least = least.min(room);
                }
            }
        }
        let Some(parent) = group.rfind('/') else {
            return least;
        };
        group = &group[..parent];
    }
}

/// The bytes of file cache that a `memory.stat` reports as reclaimable: its two
/// lists of file pages. They hold neither shared memory nor locked pages, which
/// stay used and which the line `file` counts too.
fn file_cache(stat: &str) -> u64 {
    ["inactive_file ", "active_file "]
        .iter()
        .filter_map(|name| stat.lines().find_map(|l| l.strip_prefix(name)))
        .filter_map(|bytes| bytes.trim().parse::<u64>().ok())
        .fold(0, u64::saturating_add)
}

/// The soft limit on the address space less what is mapped, when there is a
/// limit.
fn address_room(read: &dyn Fn(&str) -> Option<String>) -> Option<u64> {
    let limits = read("/proc/self/limits")?;
    let soft = limits
        .lines()
        .find_map(|l| l.strip_prefix("Max address space"))?
        .split_whitespace()
        .next()?;
    // Without a limit it says `unlimited`.
    let limit: u64 = soft.parse().ok()?;
    // The size is field 23; the name before field 3 can hold any character.
    let stat = read("/proc/self/stat")?;
    let (_, fields) = stat.rsplit_once(')')?;
    let mapped: u64 = fields.split_whitespace().nth(20)?.parse().ok()?;
    Some(limit.saturating_sub(mapped))
}

#[cfg(test)]
mod tests;
