use super::*;

const MIB: u64 = 1 << 20;

/// The available bytes of a system with 1 GiB free and `files`.
fn with(files: &[(&str, &str)]) -> Option<u64> {
    available_in(&|path| {
        let given = files.iter().find(|f| f.0 == path).map(|f| f.1);
        let meminfo = "MemTotal: 4194304 kB\nMemFree: 1 kB\nMemAvailable:    1048576 kB\n";
        given
            .or((path == "/proc/meminfo").then_some(meminfo))
            .map(str::to_owned)
    })
}

/// `/proc/self/limits` with the soft address-space limit `soft`.
fn limits(soft: &str) -> String {
    format!(
        "Limit                     Soft Limit           Hard Limit           Units     \n\
         Max cpu time              unlimited            unlimited            seconds   \n\
         Max address space         {soft:<20} unlimited            bytes     \n"
    )
}

#[test]
fn free_memory_is_the_answer_without_limits() {
    assert_eq!(with(&[]), Some(1024 * MIB));
    assert_eq!(with(&[("/proc/meminfo", "MemTotal: 1 kB\n")]), None);
    assert_eq!(available_in(&|_| None), None);
}

#[test]
fn the_least_room_of_a_group_and_its_parents_counts() {
    let group = ("/proc/self/cgroup", "0::/a.slice/b.scope\n");
    let inner = [
        ("/sys/fs/cgroup/a.slice/b.scope/memory.max", "419430400\n"),
        (
            "/sys/fs/cgroup/a.slice/b.scope/memory.current",
            "104857600\n",
        ),
    ];
    assert_eq!(with(&[group, inner[0], inner[1]]), Some(300 * MIB));
    // A parent with less room.
    let outer = [
        ("/sys/fs/cgroup/a.slice/memory.max", "524288000\n"),
        ("/sys/fs/cgroup/a.slice/memory.current", "314572800\n"),
    ];
    assert_eq!(
        with(&[group, inner[0], inner[1], outer[0], outer[1]]),
        Some(200 * MIB)
    );
    // The same parent above a group without a limit of its own.
    let open = ("/sys/fs/cgroup/a.slice/b.scope/memory.max", "max\n");
    assert_eq!(with(&[group, open, outer[0], outer[1]]), Some(200 * MIB));
    // A group over its limit has no room.
    let over = ("/sys/fs/cgroup/a.slice/memory.current", "524288001\n");
    assert_eq!(with(&[group, outer[0], over]), Some(0));
    // More room than there is free memory changes nothing.
    let wide = ("/sys/fs/cgroup/a.slice/memory.max", "1099511627776\n");
    assert_eq!(with(&[group, wide, outer[1]]), Some(1024 * MIB));
}

#[test]
fn file_cache_that_the_system_gives_back_is_not_used_memory() {
    let group = ("/proc/self/cgroup", "0::/a.slice/b.scope\n");
    // 150 MiB, of which 140 are in use: 100 and 20 of file cache, 5 of shared
    // memory, which `file` counts and the two lists do not, and 3 that are locked.
    let stat = "anon 1\nfile 131072000\nshmem 5242880\nfile_dirty 1048576\n\
                inactive_anon 5242880\nactive_anon 0\ninactive_file 104857600\n\
                active_file 20971520\nunevictable 3145728\nslab_reclaimable 7\n";
    for at in [
        "/sys/fs/cgroup/a.slice/b.scope",
        "/sys/fs/cgroup/a.slice",
        "/sys/fs/cgroup",
    ] {
        let file = |name| format!("{at}/{name}");
        let (max, current) = (file("memory.max"), file("memory.current"));
        let limit = [(&max[..], "157286400\n"), (&current[..], "146800640\n")];
        assert_eq!(
            with(&[group, limit[0], limit[1], (&file("memory.stat"), stat)]),
            Some(130 * MIB)
        );
        // What the file does not say counts as used.
        assert_eq!(with(&[group, limit[0], limit[1]]), Some(10 * MIB));
        let partly = [
            group,
            limit[0],
            limit[1],
            (&file("memory.stat"), "active_file 20971520\n"),
        ];
        assert_eq!(with(&partly), Some(30 * MIB));
        // Lists read after the total can pass it; the limit is all there is.
        let more = "inactive_file 104857600\nactive_file 104857600\n";
        assert_eq!(
            with(&[group, limit[0], limit[1], (&file("memory.stat"), more)]),
            Some(150 * MIB)
        );
    }
}

#[test]
fn the_cache_of_a_group_is_read_only_when_it_can_matter() {
    // 2 GiB of room beside 1 GiB of free memory.
    let files = |path: &str| {
        Some(match path {
            "/proc/meminfo" => "MemAvailable: 1048576 kB\n".to_owned(),
            "/proc/self/cgroup" => "0::/a\n".to_owned(),
            "/sys/fs/cgroup/a/memory.max" => "4294967296\n".to_owned(),
            "/sys/fs/cgroup/a/memory.current" => "2147483648\n".to_owned(),
            "/sys/fs/cgroup/a/memory.stat" => panic!("read"),
            _ => return None,
        })
    };
    assert_eq!(available_in(&files), Some(1024 * MIB));
}

#[test]
fn a_name_that_is_not_utf8_hides_no_limit() {
    let file = std::env::temp_dir().join(format!("ergodis-memory-{}", std::process::id()));
    std::fs::write(&file, b"7 (caf\xe9) S 1\n").unwrap();
    let text = start_of(file.to_str().unwrap());
    std::fs::remove_file(&file).unwrap();
    assert_eq!(text.as_deref(), Some("7 (caf\u{fffd}) S 1\n"));
}

#[test]
fn the_root_that_a_container_sees_counts() {
    let files = [
        ("/proc/self/cgroup", "0::/\n"),
        ("/sys/fs/cgroup/memory.max", "209715200\n"),
        ("/sys/fs/cgroup/memory.current", "104857600\n"),
    ];
    assert_eq!(with(&files), Some(100 * MIB));
}

#[test]
fn the_address_space_left_counts() {
    // A process of 100 MiB whose name holds a bracket and spaces.
    let stat = "7 (a) b (c) S 1 7 7 0 -1 4194304 90 0 0 0 0 0 0 0 20 0 1 0 5 104857600 250 1 2\n";
    let stat = ("/proc/self/stat", stat);
    let some = limits("524288000");
    assert_eq!(with(&[("/proc/self/limits", &some), stat]), Some(400 * MIB));
    let none = limits("unlimited");
    assert_eq!(
        with(&[("/proc/self/limits", &none), stat]),
        Some(1024 * MIB)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn this_system_reports_its_memory_and_limits() {
    let read = |path| start_of(path).unwrap_or_else(|| panic!("{path}"));
    assert!(read("/proc/meminfo").contains("\nMemAvailable:"));
    assert!(read("/proc/self/limits").contains("\nMax address space"));
    let stat = read("/proc/self/stat");
    let fields = stat.rsplit_once(')').unwrap().1.split_whitespace();
    let mapped: u64 = fields.clone().nth(20).unwrap().parse().unwrap();
    // The resident pages, the field after the size, are part of what is mapped.
    let resident: u64 = fields.clone().nth(21).unwrap().parse().unwrap();
    assert!(resident * 4096 <= mapped, "{stat}");
    assert!(available_bytes().unwrap() > 0);
}
