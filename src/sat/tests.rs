use super::*;
use ergodis_sat::cnf::scan_dimacs_clauses;
use std::fs::File;
use std::io::Write;

/// Assert a capacity refusal of exactly this resource and limit.
#[track_caller]
pub(crate) fn assert_refused<T>(
    result: Result<T, StructuredSatError>,
    resource: Resource,
    limit: u64,
) {
    let expected = StructuredSatError::Refused(Refusal::capacity(resource, limit));
    assert_eq!(
        result.err().map(|error| format!("{error:?}")),
        Some(format!("{expected:?}"))
    );
}
fn scan_dimacs(
    path: &std::path::Path,
    visit: impl FnMut(&mut [i32]) -> Result<(), StructuredSatError>,
) -> Result<(u32, u32), StructuredSatError> {
    let bytes = std::fs::read(path).unwrap();
    scan_dimacs_clauses(bytes.as_slice(), visit)
}
use ergodis_sat::cnf::scan_dimacs_clauses as scan_dimacs_reader;

fn certify_coloring_clique_unsat(
    path: &std::path::Path,
) -> Result<Option<ColoringCliqueCertificate>, StructuredSatError> {
    let bytes = std::fs::read(path).unwrap();
    let cnf = Cnf::parse(&bytes, ergodis_sat::cnf::SOURCE_CAP)?;
    super::certify_coloring_clique_unsat(&cnf)
}
#[test]
fn minimum_signed_literal_is_refused_without_panicking() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("minimum-literal.cnf");
    std::fs::write(&path, b"p cnf 1 2\n1 0\n-2147483648 -1 0\n").unwrap();
    let result = std::panic::catch_unwind(|| certify_coloring_clique_unsat(&path));
    assert!(result.is_ok(), "invalid literal must return an error");
    assert!(matches!(result.unwrap(), Err(StructuredSatError::Format)));
}

#[test]
fn literal_magnitude_is_checked_before_consuming_a_clause() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("literal.cnf");
    for literal in [i32::MIN, -2, 2, i32::MAX] {
        std::fs::write(&path, format!("p cnf 1 1\n{literal} 0\n")).unwrap();
        let mut consumed = false;
        let result = scan_dimacs(&path, |_| {
            consumed = true;
            Ok(())
        });
        assert!(
            matches!(result, Err(StructuredSatError::Format)),
            "{literal}"
        );
        assert!(!consumed);
    }
    for literal in [-1, 1] {
        std::fs::write(&path, format!("p cnf 1 1\n{literal} 0\n")).unwrap();
        let mut observed = Vec::new();
        assert_eq!(
            scan_dimacs(&path, |clause| {
                observed.extend_from_slice(clause);
                Ok(())
            })
            .unwrap(),
            (1, 1)
        );
        assert_eq!(observed, [literal]);
    }
}

/// Writable scratch directory for CNF fixtures: `$XDG_CACHE_HOME`, else
/// `$HOME/.cache`, else the system temporary directory. The chosen root is
/// always suffixed with `ergodis` and created if missing, so fixtures never
/// land outside a cache root or a temporary directory.
fn test_cache() -> std::path::PathBuf {
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    let dir = root.join("ergodis");
    match std::fs::create_dir_all(&dir) {
        Ok(()) => dir,
        Err(_) => {
            let fallback = std::env::temp_dir().join("ergodis");
            std::fs::create_dir_all(&fallback).expect("no writable cache or temporary location");
            fallback
        }
    }
}

#[test]
fn certifies_triangle_with_two_colors() {
    let cache = test_cache();
    let path = cache.join(format!(
        "ergodis-coloring-{}-{}.cnf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let mut file = File::create(&path).unwrap();
    writeln!(file, "p cnf 6 9").unwrap();
    writeln!(file, "1 0\n3 4 0\n5 6 0").unwrap();
    writeln!(file, "-1 -3 0\n-2 -4 0").unwrap();
    writeln!(file, "-1 -5 0\n-2 -6 0").unwrap();
    writeln!(file, "-3 -5 0\n-4 -6 0").unwrap();
    drop(file);
    let certificate = certify_coloring_clique_unsat(&path).unwrap().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(certificate.colors, 2);
    assert_eq!(certificate.vertices, 3);
    assert_eq!(&*certificate.clique_vertices, &[0, 1, 2]);
}

#[test]
fn rejects_non_coloring_clause_shapes() {
    let cache = test_cache();
    let path = cache.join(format!(
        "ergodis-non-coloring-{}-{}.cnf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let mut file = File::create(&path).unwrap();
    writeln!(file, "p cnf 3 1").unwrap();
    writeln!(file, "-1 2 -3 0").unwrap();
    drop(file);
    let error = certify_coloring_clique_unsat(&path).unwrap_err();
    std::fs::remove_file(path).unwrap();
    assert!(matches!(error, StructuredSatError::Encoding));
}

#[test]
fn accepts_direct_coloring_domains_wider_than_one_word() {
    let cache = test_cache();
    let path = cache.join(format!(
        "ergodis-wide-coloring-{}-{}.cnf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let mut file = File::create(&path).unwrap();
    writeln!(file, "p cnf 130 2").unwrap();
    for first in [1, 66] {
        for literal in first..first + 65 {
            write!(file, "{literal} ").unwrap();
        }
        writeln!(file, "0").unwrap();
    }
    drop(file);
    assert!(certify_coloring_clique_unsat(&path).unwrap().is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn certifies_clique_without_multipartite_graph() {
    let cache = test_cache();
    let path = cache.join(format!(
        "ergodis-clique-{}-{}.cnf",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let mut file = File::create(&path).unwrap();
    writeln!(file, "p cnf 15 26").unwrap();
    for vertex in 0..5 {
        writeln!(
            file,
            "{} {} {} 0",
            vertex * 3 + 1,
            vertex * 3 + 2,
            vertex * 3 + 3
        )
        .unwrap();
    }
    for (left, right) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3), (0, 4)] {
        for color in 0..3 {
            writeln!(
                file,
                "-{} -{} 0",
                left * 3 + color + 1,
                right * 3 + color + 1
            )
            .unwrap();
        }
    }
    drop(file);
    let certificate = certify_coloring_clique_unsat(&path).unwrap().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(certificate.colors, 3);
    assert_eq!(certificate.clique_vertices.len(), 4);
}

#[test]
fn coloring_rejects_empty_clause_without_indexing_it() {
    let mut empty_seen = false;
    assert_eq!(
        scan_dimacs_reader::<StructuredSatError>(&b"p cnf 1 1\n0\n"[..], |clause| {
            empty_seen = clause.is_empty();
            Ok(())
        })
        .unwrap(),
        (1, 1),
    );
    assert!(empty_seen);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("empty-clause.cnf");
    std::fs::write(&path, b"p cnf 1 2\n1 0\n0\n").unwrap();
    assert!(matches!(
        certify_coloring_clique_unsat(&path),
        Err(StructuredSatError::Encoding)
    ));
    std::fs::write(&path, b"p cnf 1 1\n1 0\n0\n").unwrap();
    assert!(matches!(
        certify_coloring_clique_unsat(&path),
        Err(StructuredSatError::Format)
    ));
}

#[test]
fn shared_refusals_keep_their_resource_and_limit_at_the_sat_boundary() {
    use ergodis_sat::budget::Budget;
    let refusal = Budget::new(7).charge(8).unwrap_err();
    assert!(
        matches!(StructuredSatError::from(refusal), StructuredSatError::Refused(actual) if actual == refusal)
    );
    assert_eq!(
        StructuredSatError::from(refusal).to_string(),
        "the structured recognizer exceeded its workspace capacity"
    );
    for refusal in [
        Refusal::capacity(Resource::ClauseWidth, 1024),
        Refusal::NotApplicable(Shape::Width),
    ] {
        let error = ergodis_sat::outcome::ParseError::Refused {
            refusal,
            dimensions: None,
        };
        let error = StructuredSatError::from(error);
        assert_eq!(
            error.to_string(),
            "the structured recognizer exceeded a fixed-width limit"
        );
        assert!(matches!(error, StructuredSatError::Refused(actual) if actual == refusal));
    }
    assert_refused(
        parse_direct_coloring(&Cnf::parse(&edge_table(4097), usize::MAX).unwrap()),
        Resource::WorkspaceBytes,
        64 << 20,
    );
    assert!(parse_direct_coloring(&Cnf::parse(&edge_table(4096), usize::MAX).unwrap()).is_ok());
}

/// One color per vertex and no edges: `vertices * (vertices - 1) / 2` edge words.
fn edge_table(vertices: usize) -> Vec<u8> {
    let mut text = format!("p cnf {vertices} {vertices}\n");
    for vertex in 1..=vertices {
        text.push_str(&format!("{vertex} 0\n"));
    }
    text.into_bytes()
}

#[test]
fn coloring_visits_refuse_tautologies_empty_and_shortened_clauses() {
    for bytes in [
        &b"p cnf 2 3\n1 -1 0\n0\n2 0\n"[..],
        b"p cnf 2 2\n1 2 0\n1 -1 0\n",
        b"p cnf 2 2\n1 2 0\n0\n",
        b"p cnf 2 2\n1 2 0\n-1 -2 -1 0\n",
    ] {
        let cnf = Cnf::parse(bytes, ergodis_sat::cnf::SOURCE_CAP).unwrap();
        let visited = visit_coloring_clauses(&cnf, |_| Ok(()));
        assert!(matches!(visited, Err(StructuredSatError::Encoding)));
        let direct = super::certify_coloring_clique_unsat(&cnf);
        assert!(matches!(direct, Err(StructuredSatError::Encoding)));
        let mapped = coloring::recover(&cnf, coloring::Limits::default());
        assert!(matches!(mapped, Err(StructuredSatError::Encoding)));
    }
    let cnf = Cnf::parse(b"p cnf 2 2\n2 1 0\n-1 -2 0\n", ergodis_sat::cnf::SOURCE_CAP).unwrap();
    let mut seen = Vec::new();
    let dimensions = visit_coloring_clauses(&cnf, |clause| {
        seen.push(clause.to_vec());
        Ok(())
    });
    assert_eq!(dimensions.unwrap(), cnf.dimensions());
    assert_eq!(seen, [[1, 2], [-1, -2]]);
}

#[test]
fn coloring_clause_visits_allocate_nothing_on_reentry() {
    let bytes =
        b"p cnf 6 9\n1 0\n3 4 0\n5 6 0\n-1 -3 0\n-2 -4 0\n-1 -5 0\n-2 -6 0\n-3 -5 0\n-4 -6 0\n";
    let cnf = Cnf::parse(bytes, ergodis_sat::cnf::SOURCE_CAP).unwrap();
    let (colors, vertices, color_words) = (2, 3, 2);
    let mut edge_colors = vec![0_u64; 3 * color_words];
    let mut domains = vec![0_u64; vertices * color_words];
    let mut seen = vec![0_u64; 1];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..32 {
            for buffer in [&mut edge_colors, &mut domains, &mut seen] {
                buffer.fill(0);
            }
            populate_single_word_coloring(
                &cnf,
                colors,
                vertices,
                &mut edge_colors,
                &mut domains,
                &mut seen,
            )
            .unwrap();
            for buffer in [&mut edge_colors, &mut domains, &mut seen] {
                buffer.fill(0);
            }
            populate_multiword_coloring(
                &cnf,
                colors,
                vertices,
                color_words,
                &mut edge_colors,
                &mut domains,
                &mut seen,
            )
            .unwrap();
            visit_coloring_clauses(&cnf, |_| Ok(())).unwrap();
        }
    });
    assert_eq!(events.allocations + events.reallocations, 0);
}

#[test]
fn integer_bucket_partition_uses_only_presized_scratch() {
    let mut values = [7_u32, 0, 7, 1, 3, 1, 0, 6];
    let mut ends = [0; 8];
    let mut cursors = [0; 8];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        for _ in 0..32 {
            values.reverse();
            bucket_by_key(&mut values, &mut ends, &mut cursors, |v| *v as usize);
        }
    });
    assert_eq!(values, [0, 0, 1, 1, 3, 6, 7, 7]);
    assert_eq!(ends, [2, 4, 4, 5, 5, 5, 6, 8]);
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic]
fn integer_bucket_partition_rejects_mismatched_scratch_lengths() {
    bucket_by_key(&mut [] as &mut [u32], &mut [], &mut [0], |_| 0);
}
