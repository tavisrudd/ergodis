//! `ergodis assign` and `schedule` in little memory.

use crate::cli::{input_file, within_address_space};
use serde_json::{json, Value};

/// Ten jobs with a hundred options on sixty-five capacities. That is more resources
/// than the count bound takes, so the frontier search runs alone. Its third layer
/// has up to a million states with 65 loads each.
fn wide_problem() -> (Vec<u64>, Vec<Vec<Vec<u64>>>) {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut load = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % 20 + 1
    };
    let mut option = || (0..65).map(|_| load()).collect::<Vec<_>>();
    let jobs = (0..10).map(|_| (0..100).map(|_| option()).collect());
    (vec![60; 65], jobs.collect())
}

/// `ergodis` with `arguments` on `document` in 90 MB of address space: its status and
/// its two outputs.
fn in_little_memory(arguments: &[&str], document: &Value) -> (Option<i32>, String, String) {
    let (_directory, path) = input_file("input.json", &document.to_string());
    let mut arguments: Vec<&std::ffi::OsStr> = arguments.iter().map(|a| a.as_ref()).collect();
    arguments.extend(["--input".as_ref(), path.as_os_str()]);
    let output = within_address_space(90_000, &arguments);
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn a_search_without_enough_memory_gives_its_best_plan() {
    let (capacities, jobs) = wide_problem();
    let document = json!({"capacities": capacities, "jobs": jobs});
    let (status, out, err) = in_little_memory(&["assign", "--error-format", "json"], &document);
    assert_eq!(status, Some(1), "{err}");
    let plan: Value = serde_json::from_str(&out).unwrap();
    let mut totals = vec![0; 65];
    let mut assigned = 0;
    for (job, choice) in jobs.iter().zip(plan["choices"].as_array().unwrap()) {
        if let Some(choice) = choice.as_u64() {
            assigned += 1;
            let loads = totals.iter_mut().zip(&job[choice as usize]);
            loads.for_each(|(total, load)| *total += load);
        }
    }
    assert!(totals.iter().all(|&total| total <= 60));
    assert_eq!(plan["total_loads"], json!(totals));
    assert_eq!(plan["assigned"], assigned);
    // The search had finished its first two layers.
    assert!(assigned >= 2 && plan["at_most"].as_u64().unwrap() >= assigned);
    let error: Value = serde_json::from_str(&err).unwrap();
    // Three quarters of what is left of the address space.
    let bytes = error["value"].as_u64().unwrap();
    assert!((1 << 20..90_000 * 1024 / 4 * 3).contains(&bytes));
    let diagnostic = &error["diagnostics"][0];
    assert_eq!(diagnostic["code"], "memory");
    let message = format!(
        "stopped before the search would use more than {bytes} bytes of memory, three quarters \
         of what was available; the best plan found assigns {assigned} of 10 jobs"
    );
    assert!(diagnostic["message"]
        .as_str()
        .unwrap()
        .starts_with(&message));
}

#[test]
fn a_schedule_without_enough_memory_says_so() {
    let (capacities, families) = wide_problem();
    let document = json!({"capacities": capacities, "families": families});
    let (status, out, err) = in_little_memory(&["schedule"], &document);
    let refusal: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((status, &refusal["refused"]), (Some(1), &json!("memory")));
    assert!(refusal["limit"].as_u64().unwrap() < 90_000 * 1024 / 4 * 3);
    assert_eq!(
        err,
        "Error: the schedule search stopped for want of memory\n"
    );
}
