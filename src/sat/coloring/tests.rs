use super::*;
use crate::sat::tests::assert_refused;
fn recover(input: &[u8], limits: Limits) -> Result<Option<Certificate>, StructuredSatError> {
    let cnf = Cnf::parse(input, limits.source_bytes)?;
    super::recover(&cnf, limits)
}
fn verify(input: &[u8], proof: &Certificate, limits: Limits) -> Result<(), StructuredSatError> {
    let cnf = Cnf::parse(input, limits.source_bytes)?;
    super::verify(&cnf, proof, limits)
}

fn check_dense(input: &[u8], artifact: &[u8], limits: Limits) -> Result<(), StructuredSatError> {
    let cnf = Cnf::parse(input, limits.source_bytes)?;
    dense::check(&cnf, artifact, limits)
}
fn formula(vertices: usize, colors: usize, edges: &[(usize, usize)]) -> Vec<u8> {
    let mut s = format!(
        "p cnf {} {}\n",
        vertices * colors,
        vertices + edges.len() * colors
    );
    for v in 0..vertices {
        for c in 0..colors {
            s.push_str(&format!("{} ", v * colors + c + 1));
        }
        s.push_str("0\n");
    }
    for &(a, b) in edges {
        for c in 0..colors {
            s.push_str(&format!(
                "-{} -{} 0\n",
                a * colors + c + 1,
                b * colors + c + 1
            ));
        }
    }
    s.into_bytes()
}
#[test]
fn signed_map_replays_and_changed_fields_fail() {
    let source = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let c = recover(&source, Limits::default()).unwrap().unwrap();
    verify(&source, &c, Limits::default()).unwrap();
    let mut bytes = Vec::new();
    dense::write(&ergodis_sat::cnf::Source::new(&source), &c, &mut bytes).unwrap();
    check_dense(&source, &bytes, Limits::default()).unwrap();
    let mut replacements = 0;
    for index in 0..c.atoms.len() {
        for literal in -12..=12 {
            if literal == 0 || literal == c.atoms[index].selected_literal {
                continue;
            }
            let mut bad = c.clone();
            bad.atoms[index].selected_literal = literal;
            assert!(verify(&source, &bad, Limits::default()).is_err());
            replacements += 1;
        }
        for vertex in 0..4 {
            if vertex == c.atoms[index].vertex {
                continue;
            }
            let mut bad = c.clone();
            bad.atoms[index].vertex = vertex;
            assert!(verify(&source, &bad, Limits::default()).is_err());
            replacements += 1;
        }
        for color in 0..3 {
            if color == c.atoms[index].color {
                continue;
            }
            let mut bad = c.clone();
            bad.atoms[index].color = color;
            assert!(verify(&source, &bad, Limits::default()).is_err());
            replacements += 1;
        }
    }
    assert_eq!(replacements, 336);
    bytes.push(0);
    assert!(check_dense(&source, &bytes, Limits::default()).is_err());
}
#[test]
fn inequivalent_color_partitions_refuse_despite_an_obstruction() {
    let source = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let mut text = String::from_utf8(source)
        .unwrap()
        .replacen("p cnf 12 22", "p cnf 17 27", 1);
    text.push_str("13 14 0\n15 0\n16 17 0\n-13 -15 0\n-15 -16 0\n");
    assert!(recover(text.as_bytes(), Limits::default()).is_err());
    let mut atoms = Vec::new();
    for id in 1..=12 {
        atoms.push(Atom {
            selected_literal: id,
            vertex: ((id - 1) / 3) as u32,
            color: ((id - 1) % 3) as u32,
        });
    }
    for (id, vertex, color) in [(13, 4, 0), (14, 4, 1), (15, 5, 0), (16, 6, 0), (17, 6, 2)] {
        atoms.push(Atom {
            selected_literal: id,
            vertex,
            color,
        });
    }
    let proof = Certificate {
        variables: 17,
        clauses: 27,
        colors: 3,
        domains: vec![0, 1, 2, 3, 22, 23, 24],
        atoms,
        clique: vec![0, 1, 2, 3],
    };
    assert!(verify(text.as_bytes(), &proof, Limits::default()).is_err());
}
#[test]
fn source_recovery_kernels_reuse_scratch() {
    let bytes = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    let s = Source::read(&cnf, Limits::default()).unwrap();
    let mut p = recovery::Phases::new(&s);
    for _ in 0..3 {
        let (r, a) = ergodis_test_alloc::measure_allocations(|| p.run(&s));
        r.unwrap();
        assert_eq!(a.allocations + a.reallocations, 0);
    }
    let c = p.certificate(&s).unwrap();
    let mut l = layout::Layout::new(&s, &c, Limits::default()).unwrap();
    for _ in 0..3 {
        let (r, a) = ergodis_test_alloc::measure_allocations(|| l.run::<false>(&s, &c));
        r.unwrap();
        assert_eq!(a.allocations + a.reallocations, 0);
    }
}
#[test]
fn complete_search_survives_every_vertex_order() {
    let bytes = formula(
        7,
        3,
        &[
            (0, 1),
            (0, 2),
            (0, 3),
            (1, 2),
            (1, 3),
            (2, 3),
            (0, 4),
            (1, 5),
            (2, 5),
            (3, 4),
            (4, 5),
            (4, 6),
            (5, 6),
        ],
    );
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    let s = Source::read(&cnf, Limits::default()).unwrap();
    let mut p = recovery::Phases::new(&s);
    p.run(&s).unwrap();
    let c = p.certificate(&s).unwrap();
    let mut l = layout::Layout::new(&s, &c, Limits::default()).unwrap();
    l.run::<false>(&s, &c).unwrap();
    let original = l.graph.adjacency.clone();
    let mut order = [0usize, 1, 2, 3, 4, 5, 6];
    let mut exact = search::Exact::new(&l.graph, Limits::default(), [0; 2]).unwrap();
    let mut permutations = 0;
    loop {
        for a in 0..7 {
            l.graph.adjacency[a] = 0;
            for b in 0..7 {
                l.graph.adjacency[a] |= ((original[order[a]] >> order[b]) & 1) << b;
            }
        }
        let (found, a) = ergodis_test_alloc::measure_allocations(|| exact.run(&l.graph));
        assert!(found);
        assert_eq!(a.allocations + a.reallocations, 0);
        permutations += 1;
        let Some(i) = (0..6).rev().find(|&i| order[i] < order[i + 1]) else {
            break;
        };
        let j = (i + 1..7).rev().find(|&j| order[j] > order[i]).unwrap();
        order.swap(i, j);
        order[i + 1..].reverse();
    }
    assert_eq!(permutations, 5040);
}

#[test]
fn signed_recovery_accepts_all_small_phases_after_id_reversal() {
    for k in 1..=3 {
        let vertices = k + 1;
        let mut edges = Vec::new();
        for a in 0..vertices {
            for b in a + 1..vertices {
                edges.push((a, b));
            }
        }
        let source = formula(vertices, k, &edges);
        let n = vertices * k;
        for phase in 0..1usize << n {
            let mut text = format!("p cnf {} {}\n", n, vertices + edges.len() * k);
            ergodis_sat_test_support::scan_dimacs_clauses::<StructuredSatError>(
                source.as_slice(),
                |row| {
                    for &v in row.iter() {
                        let atom = v.unsigned_abs() as usize;
                        let image = (n + 1 - atom) as i32
                            * if phase >> (atom - 1) & 1 == 0 { 1 } else { -1 };
                        text.push_str(&format!("{} ", image * v.signum()));
                    }
                    text.push_str("0\n");
                    Ok(())
                },
            )
            .unwrap();
            let proof = recover(text.as_bytes(), Limits::default())
                .unwrap()
                .unwrap();
            verify(text.as_bytes(), &proof, Limits::default()).unwrap();
        }
    }
}
#[test]
fn caps_refuse_before_allocating_recovery_scratch() {
    let bytes = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    let (result, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        Source::read(
            &cnf,
            Limits {
                work: 1,
                ..Limits::default()
            },
        )
    });
    assert_refused(result, Resource::Work, 1);
    assert_eq!(events.allocations + events.reallocations, 0);
}

#[test]
fn equal_shape_sat_controls_refuse_recognition_and_map_replay() {
    let bytes = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let proof = recover(&bytes, Limits::default()).unwrap().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    for replacement in ["-2 -4 0", "1 -4 0"] {
        let changed = text.replacen("-1 -4 0", replacement, 1);
        ergodis_sat_test_support::scan_dimacs_clauses::<StructuredSatError>(
            changed.as_bytes(),
            |row| {
                assert!(row
                    .iter()
                    .any(|&v| [1, 4, 9, 11].contains(&v.abs()) == (v > 0)));
                Ok(())
            },
        )
        .unwrap();
        assert!(recover(changed.as_bytes(), Limits::default()).is_err());
        assert!(verify(changed.as_bytes(), &proof, Limits::default()).is_err());
    }
}

#[test]
fn malformed_map_dimensions_domains_and_cliques_refuse() {
    let source = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let c = recover(&source, Limits::default()).unwrap().unwrap();
    for field in 0..10 {
        let mut bad = c.clone();
        match field {
            0 => bad.variables += 1,
            1 => bad.clauses += 1,
            2 => bad.colors += 1,
            3 => {
                bad.atoms.pop();
            }
            4 => bad.atoms.push(bad.atoms[0]),
            5 => bad.domains[1] = bad.domains[0],
            6 => bad.domains[0] = c.clauses,
            7 => bad.clique[1] = bad.clique[0],
            8 => bad.clique[0] = 4,
            _ => {
                bad.clique.pop();
            }
        }
        assert!(
            verify(&source, &bad, Limits::default()).is_err(),
            "field {field}"
        );
    }
    let mut artifact = Vec::new();
    dense::write(&ergodis_sat::cnf::Source::new(&source), &c, &mut artifact).unwrap();
    for length in [0, 4, artifact.len() - 1] {
        assert!(check_dense(&source, &artifact[..length], Limits::default()).is_err());
    }
    let mut wrong_source = source.clone();
    wrong_source[0] = b'c';
    assert!(check_dense(&wrong_source, &artifact, Limits::default()).is_err());
}

#[test]
fn exact_completion_reserves_its_whole_search_before_allocation() {
    let bytes = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    let s = Source::read(&cnf, Limits::default()).unwrap();
    let mut p = recovery::Phases::new(&s);
    p.run(&s).unwrap();
    let c = p.certificate(&s).unwrap();
    let mut l = layout::Layout::new(&s, &c, Limits::default()).unwrap();
    l.run::<false>(&s, &c).unwrap();
    for (limits, resource) in [
        (
            Limits {
                work: 1,
                ..Limits::default()
            },
            Resource::Work,
        ),
        (
            Limits {
                workspace_bytes: 1,
                ..Limits::default()
            },
            Resource::WorkspaceBytes,
        ),
    ] {
        let (r, a) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            search::Exact::new(&l.graph, limits, [0; 2])
        });
        assert_refused(r, resource, 1);
        assert_eq!(a.allocations + a.reallocations, 0);
    }
}

#[test]
fn shared_census_refuses_work_before_allocating_recovery_scratch() {
    let mut bytes = b"p cnf 2 100001\n".to_vec();
    for _ in 0..100001 {
        bytes.extend_from_slice(b"-1 -2 0\n");
    }
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    for work in [1, bytes.len() as u64 * 4 + 200] {
        let limits = Limits {
            work,
            ..Limits::default()
        };
        let (result, events) =
            ergodis_test_alloc::measure_current_thread_allocations(|| Source::read(&cnf, limits));
        assert_refused(result, Resource::Work, work);
        assert_eq!(events.allocations + events.reallocations, 0);
    }
}

#[test]
fn oversized_non_domain_literals_refuse_shape_before_capacity() {
    let mut bytes = b"p cnf 3 100001\n".to_vec();
    for _ in 0..100001 {
        bytes.extend_from_slice(b"1 2 3 0\n");
    }
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    for limits in [
        Limits::default(),
        Limits {
            work: 1,
            ..Limits::default()
        },
    ] {
        let (result, events) =
            ergodis_test_alloc::measure_current_thread_allocations(|| Source::read(&cnf, limits));
        assert!(matches!(result, Err(StructuredSatError::Encoding)));
        assert_eq!(events.allocations + events.reallocations, 0);
    }
    assert!(matches!(
        certify(&cnf, Limits::default()),
        Err(StructuredSatError::Encoding)
    ));
}

#[test]
fn each_recovery_stage_reports_the_callers_limit_or_its_ceiling() {
    let bytes = formula(4, 3, &[(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]);
    let cnf = Cnf::parse(&bytes, MAX_BYTES).unwrap();
    let source_bytes = |source_bytes| Limits {
        source_bytes,
        ..Limits::default()
    };
    assert!(Source::read(&cnf, source_bytes(bytes.len())).is_ok());
    let limit = bytes.len() - 1;
    let result = Source::read(&cnf, source_bytes(limit));
    assert_refused(result, Resource::InputBytes, limit as u64);
    let empty = Cnf::parse(b"p cnf 0 0\n", MAX_BYTES).unwrap();
    assert!(matches!(
        Source::read(&empty, Limits::default()),
        Err(StructuredSatError::Refused(Refusal::NotApplicable(
            Shape::Encoding
        )))
    ));

    // Two vertices and two colors: one subset, 36 bytes and 76 work units.
    let graph = |vertices, colors| DirectColoringGraph {
        variables: 0,
        clauses: 0,
        vertices,
        colors,
        words: vertices.div_ceil(64),
        adjacency: Box::new([]),
    };
    let small = Limits {
        work: 1000,
        workspace_bytes: 100,
        ..Limits::default()
    };
    assert!(search::Exact::new(&graph(2, 2), small, [924, 64]).is_ok());
    let result = search::Exact::new(&graph(2, 2), small, [925, 0]);
    assert_refused(result, Resource::Work, 1000);
    let result = search::Exact::new(&graph(2, 2), small, [0, 65]);
    assert_refused(result, Resource::WorkspaceBytes, 100);
    // Subsets of up to eleven of 64 vertices pass an unbounded caller but not
    // the stage ceiling.
    let open = Limits {
        work: u64::MAX,
        workspace_bytes: usize::MAX,
        ..Limits::default()
    };
    let result = search::Exact::new(&graph(64, 10), open, [0; 2]);
    assert_refused(result, Resource::Work, 1 << 27);
}

#[test]
fn layout_refuses_an_edge_table_past_its_ceiling() {
    // One unit domain per vertex; the domains alone size the edge table.
    let layout = |vertices: usize| {
        let mut text = format!("p cnf {} {vertices}\n", vertices + 1);
        for vertex in 1..=vertices {
            text.push_str(&format!("{vertex} 0\n"));
        }
        let cnf = Cnf::parse(text.as_bytes(), MAX_BYTES).unwrap();
        let source = Source::read(&cnf, Limits::default()).unwrap();
        let certificate = Certificate {
            variables: vertices as u32 + 1,
            clauses: vertices as u32,
            colors: 1,
            domains: vec![0; vertices],
            atoms: Vec::new(),
            clique: Vec::new(),
        };
        layout::Layout::new(&source, &certificate, Limits::default()).map(drop)
    };
    // 4,096 vertices fit the 64 MiB edge table and exceed the work ceiling;
    // one more exceeds the table.
    assert_refused(layout(4096), Resource::Work, 1 << 27);
    assert_refused(layout(4097), Resource::WorkspaceBytes, 64 << 20);
}
