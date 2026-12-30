use super::*;
use crate::outcome::{Dimensions, Shape};

#[test]
fn visitor_preserves_original_clauses_and_header_counts() {
    for (input, header, expected) in [
        ("p cnf 0 0\n".to_owned(), (0, 0), vec![]),
        ("p cnf 1 1\n0\n".to_owned(), (1, 1), vec![vec![]]),
        (
            "p cnf 3 2\n1\n-2 0 3 0".to_owned(),
            (3, 2),
            vec![vec![1, -2], vec![3]],
        ),
        (
            " \tc comment\r\n\tp cnf +1 +1\r\n+1 +0\r\n".to_owned(),
            (1, 1),
            vec![vec![1]],
        ),
        (
            format!("c {}\np cnf 1 1\n1 0", "x".repeat(8192)),
            (1, 1),
            vec![vec![1]],
        ),
        (
            format!("p cnf 1 1\n{}1 {}0", "0".repeat(4096), "0".repeat(4096)),
            (1, 1),
            vec![vec![1]],
        ),
        (
            "p cnf 3 1\n3 1 3 -2 0".to_owned(),
            (3, 1),
            vec![vec![3, 1, 3, -2]],
        ),
    ] {
        let mut actual = Vec::new();
        let result = scan_dimacs_clauses::<ParseError>(input.as_bytes(), |clause| {
            actual.push(clause.to_vec());
            Ok(())
        });
        assert_eq!(result.unwrap(), header, "{input}");
        assert_eq!(actual, expected, "{input}");
    }
}

#[test]
fn visitor_rejects_malformed_input_and_excess_width() {
    for input in [
        "p cnf 1 0\n1 0".to_owned(),
        "p cnf 1 1\n2 0".to_owned(),
        "p cnf 1 1\n1".to_owned(),
        "p cnf 1 1\nx 0".to_owned(),
        "p cnf 4294967296 0\n".to_owned(),
        "p cnf 1 1\n-2147483648 0".to_owned(),
        "p cnf 1 1\n1\u{2003}0".to_owned(),
    ] {
        assert!(
            matches!(
                scan_dimacs_clauses::<ParseError>(input.as_bytes(), |_| Ok(())),
                Err(ParseError::SYNTAX)
            ),
            "{input}"
        );
    }
    let input = format!("p cnf 1 1\n{}0", "1 ".repeat(1025));
    assert!(matches!(
        scan_dimacs_clauses::<ParseError>(input.as_bytes(), |_| Ok(())),
        Err(ParseError::Refused {
            refusal: Refusal::NotApplicable(Shape::Width),
            dimensions: None
        })
    ));
    let text = Cnf::parse(input.as_bytes(), SOURCE_CAP).err().unwrap();
    assert_eq!(
        text.to_string(),
        "not applicable: a clause or word is too wide"
    );
}

#[test]
fn literal_magnitude_is_checked_before_consuming_a_clause() {
    for literal in [i32::MIN, -2, 2, i32::MAX] {
        let input = format!("p cnf 1 1\n{literal} 0\n");
        let mut consumed = false;
        let result = scan_dimacs_clauses::<ParseError>(input.as_bytes(), |_| {
            consumed = true;
            Ok(())
        });
        assert!(matches!(result, Err(ParseError::SYNTAX)), "{literal}");
        assert!(!consumed);
    }
    for literal in [-1, 1] {
        let input = format!("p cnf 1 1\n{literal} 0\n");
        let mut observed = Vec::new();
        let result = scan_dimacs_clauses::<ParseError>(input.as_bytes(), |clause| {
            observed.extend_from_slice(clause);
            Ok(())
        });
        assert_eq!(result, Ok((1, 1)));
        assert_eq!(observed, [literal]);
    }
}

#[test]
fn visitor_errors_stop_before_the_next_clause() {
    let mut visits = 0;
    let result = scan_dimacs_clauses::<ParseError>(&b"p cnf 1 2\n1 0 -1 0"[..], |_| {
        visits += 1;
        Err(ParseError::SYNTAX)
    });
    assert!(matches!(result, Err(ParseError::SYNTAX)));
    assert_eq!(visits, 1);
}

#[test]
fn normalization_sorts_deduplicates_and_detects_tautologies() {
    for (mut literals, expected) in [
        (vec![], Some(vec![])),
        (vec![3, 1, 3, -2], Some(vec![1, -2, 3])),
        (vec![2, -2, 1], None),
        (vec![-3, -3, 1], Some(vec![1, -3])),
    ] {
        assert_eq!(normalize_clause(&mut literals), expected.as_deref());
    }
    let mut clauses = Vec::new();
    let header =
        scan_dimacs_clauses::<ParseError>(&b"p cnf 3 2\n3 1 3 -2 0 2 -2 0"[..], |clause| {
            clauses.push(normalize_clause(clause).map(<[i32]>::to_vec));
            Ok(())
        })
        .unwrap();
    assert_eq!(header, (3, 2));
    assert_eq!(clauses, vec![Some(vec![1, -2, 3]), None]);
}

fn normalization_oracle(literals: &[i32]) -> Option<Vec<i32>> {
    let mut variables = std::collections::BTreeMap::new();
    for &literal in literals {
        if variables
            .insert(literal.unsigned_abs(), literal)
            .is_some_and(|previous| previous != literal)
        {
            return None;
        }
    }
    Some(variables.into_values().collect())
}

#[test]
fn short_normalization_matches_independent_variable_map() {
    let alphabet = [-i32::MAX, -3, -2, -1, 1, 2, 3, i32::MAX];
    for length in 0_u32..=4 {
        for mut code in 0..alphabet.len().pow(length) {
            let mut input = Vec::with_capacity(length as usize);
            for _ in 0..length {
                input.push(alphabet[code % alphabet.len()]);
                code /= alphabet.len();
            }
            let expected = normalization_oracle(&input);
            let original = input.clone();
            assert_eq!(
                normalize_clause(&mut input),
                expected.as_deref(),
                "{original:?}"
            );
        }
    }
    for length in 5_usize..=32 {
        let mut unique: Vec<_> = (1..=length)
            .rev()
            .map(|v| if v % 2 == 0 { -(v as i32) } else { v as i32 })
            .collect();
        let expected = normalization_oracle(&unique);
        assert_eq!(normalize_clause(&mut unique), expected.as_deref());
        let mut input: Vec<_> = (0..length)
            .map(|i| alphabet[(i * 5) % alphabet.len()])
            .collect();
        let expected = normalization_oracle(&input);
        assert_eq!(normalize_clause(&mut input), expected.as_deref());
    }
}

// Width 5 is the first width that leaves the fixed networks for the library sort.
// Each width from 2 gets a unique clause, a duplicate without a tautology and a tautology.
#[test]
fn normalization_matches_the_variable_map_at_each_path_boundary_width() {
    let mut clauses = Vec::new();
    for width in [0_u32, 1, 2, 3, 4, 5, 6, 1024] {
        let mut kinds = std::collections::BTreeSet::new();
        for (range, tied) in [
            (1 << 20, false),
            (width, true),
            (width + 2, false),
            (width, false),
        ] {
            let clause: Vec<_> = (0..width)
                .map(|k| {
                    let hash = k.wrapping_add(range).wrapping_mul(0x9e37_79b9) >> 7;
                    let variable = (hash % range + 1) as i32;
                    let sign = if tied { variable } else { (hash >> 20) as i32 };
                    if sign % 2 == 1 {
                        -variable
                    } else {
                        variable
                    }
                })
                .collect();
            let expected = normalization_oracle(&clause);
            kinds.insert(
                expected
                    .as_ref()
                    .map(|literals| literals.len() == clause.len()),
            );
            let mut literals = clause.clone();
            assert_eq!(
                normalize_clause(&mut literals),
                expected.as_deref(),
                "{clause:?}"
            );
            clauses.push((clause, expected));
        }
        assert_eq!(kinds.len(), if width <= 1 { 1 } else { 3 }, "{width}");
    }
    let mut source = format!("p cnf {} {}\n", 1 << 20, clauses.len());
    for (clause, _) in &clauses {
        for literal in clause {
            source += &format!("{literal} ");
        }
        source += "0\n";
    }
    let cnf = Cnf::parse(source.as_bytes(), source.len()).unwrap();
    let mut raw_widths = [0; 5];
    let mut normalized_widths = [0; 5];
    let mut normalized_literals = 0;
    let mut tautologies = 0;
    let mut shortened = 0;
    for (ordinal, (clause, expected)) in clauses.iter().enumerate() {
        assert_eq!(cnf.normalized(ordinal), expected.as_deref(), "{clause:?}");
        raw_widths[clause.len().min(4)] += 1;
        if let Some(literals) = expected {
            normalized_widths[literals.len().min(4)] += 1;
            normalized_literals += literals.len() as u64;
            shortened += u32::from(literals.len() != clause.len());
        } else {
            tautologies += 1;
        }
    }
    assert_eq!(cnf.stats().raw_widths, raw_widths);
    assert_eq!(cnf.stats().normalized_widths, normalized_widths);
    assert_eq!(cnf.stats().normalized_literals, normalized_literals);
    assert_eq!(cnf.stats().tautologies, tautologies);
    assert_eq!(cnf.stats().shortened, shortened);
}

#[test]
fn short_normalization_repeatedly_allocates_nothing() {
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..64 {
            for mut clause in [
                [3, -1, 2, 3],
                [2, -2, 1, 3],
                [-i32::MAX, 2, -1, 1],
                [4, -1, 2, -3],
                [1, -2, 3, -4],
            ] {
                std::hint::black_box(normalize_clause(std::hint::black_box(&mut clause)));
            }
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
}

#[test]
fn materialized_clauses_preserve_raw_facts_and_original_ordinals() {
    let bytes = b"cfoo\xff\np cnf 3 5\n2 1 1 0\n3 -3 0\n0\n1 0\n1 0\n";
    let cnf = Cnf::parse(bytes, bytes.len()).unwrap();
    assert_eq!(
        cnf.dimensions(),
        Dimensions {
            variables: 3,
            clauses: 5
        }
    );
    let view = cnf.view();
    let expected: [Option<&[i32]>; 5] = [Some(&[1, 2]), None, Some(&[]), Some(&[1]), Some(&[1])];
    assert!(view.clauses().eq(expected));
    assert_eq!(cnf.normalized(1), None);
    assert_eq!(cnf.normalized(2), Some([].as_slice()));
    assert!(cnf.normalized(usize::MAX).is_none());
    for ordinal in [0, 1, 2, 3, 4, 5, usize::MAX] {
        assert_eq!(view.normalized(ordinal), cnf.normalized(ordinal));
        assert_eq!(
            view.non_empty(ordinal),
            cnf.normalized(ordinal).filter(|c| !c.is_empty())
        );
    }
    let copied = view;
    assert_eq!(copied.normalized(0), Some([1, 2].as_slice()));
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..64 {
            let copied = std::hint::black_box(view);
            for ordinal in [0, 1, 2, 5, usize::MAX] {
                std::hint::black_box(copied.normalized(std::hint::black_box(ordinal)));
                std::hint::black_box(copied.non_empty(std::hint::black_box(ordinal)));
            }
        }
    });
    assert_eq!(events.allocations + events.reallocations, 0);
    let stats = cnf.stats();
    assert_eq!(stats.raw_literals, 7);
    assert_eq!(stats.normalized_literals, 4);
    assert_eq!(stats.raw_widths, [1, 2, 1, 1, 0]);
    assert_eq!(stats.normalized_widths, [1, 2, 1, 0, 0]);
    assert_eq!(stats.raw_width_square_sum, 15);
    assert_eq!((stats.tautologies, stats.shortened), (1, 1));
    assert!(!stats.source_is_ascii);
    assert!(stats.non_token_comments);
    assert_eq!(
        *cnf.source().identity(),
        <[u8; 32]>::from(sha2::Sha256::digest(bytes))
    );
}

#[test]
fn pool_bounds_do_not_turn_an_incomplete_source_into_capacity() {
    let result = Cnf::parse(b"p cnf 3 2\n1 2 3 0\n", super::SOURCE_CAP);
    assert!(matches!(
        result,
        Err(ParseError::Malformed {
            dimensions: Some(Dimensions {
                variables: 3,
                clauses: 2
            })
        })
    ));
}

#[test]
fn hostile_header_claims_are_rejected_before_reservation() {
    let (result, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        Cnf::parse(b"p cnf 0 4294967295\n", super::SOURCE_CAP)
    });
    assert!(matches!(
        result,
        Err(ParseError::Malformed { dimensions: _ })
    ));
    assert_eq!(events.allocations + events.reallocations, 0);
}

#[test]
fn header_claims_fit_at_two_body_bytes_per_clause_without_a_clause_refusal() {
    // Three terminators fit five body bytes, since the last needs no separator.
    let cnf = Cnf::parse(b"p cnf 0 3\n0\n0\n0", SOURCE_CAP).unwrap();
    assert_eq!(cnf.dimensions().clauses, 3);
    for (input, clauses) in [
        (&b"p cnf 0 4\n0\n0\n0"[..], 4),
        (b"p cnf 0 4294967295\n0\n", u32::MAX),
    ] {
        let error = Cnf::parse(input, SOURCE_CAP).err().unwrap();
        let dimensions = Some(Dimensions {
            variables: 0,
            clauses,
        });
        assert_eq!(error, ParseError::Malformed { dimensions });
        assert_eq!(error.to_string(), "malformed DIMACS");
    }
}

#[test]
fn materialization_never_allocates_inside_the_body_scanner() {
    let bytes = b"c preface\np cnf 3 4\n1 2 2 0\n2 -2 0\n0\n3 0\n";
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..32 {
            std::hint::black_box(Cnf::parse(bytes, bytes.len()).unwrap());
        }
    });
    assert_eq!(events.allocations + events.reallocations, 0);
}

#[test]
fn lexical_facts_include_comments_and_keep_eof_token_boundaries() {
    for (bytes, ascii, non_token) in [
        (&b"c\np cnf 1 1\n1 0\nc"[..], true, false),
        (&b"cfoo\np cnf 1 1\n1 0\n"[..], true, true),
        (&b"p cnf 1 1\n1 0\nc \xff"[..], false, false),
    ] {
        let cnf = Cnf::parse(bytes, bytes.len()).unwrap();
        assert_eq!(
            (cnf.stats().source_is_ascii, cnf.stats().non_token_comments),
            (ascii, non_token)
        );
    }
}

#[test]
fn body_errors_carry_header_dimensions_through_both_entries() {
    let width = Refusal::NotApplicable(Shape::Width);
    let refused_suffix = format!("p cnf 1 2\n{}0\nx 0\n", "1 ".repeat(1025));
    for (input, dimensions, expected) in [
        // Too short for the claimed terminators: scanned without reservation.
        (&b"p cnf 2 3\n1 0\n"[..], (2, 3), ParseError::SYNTAX),
        (&b"p cnf 2 2\n1 0\nx 0\n"[..], (2, 2), ParseError::SYNTAX),
        // The width refusal precedes the later syntax error in the suffix.
        (refused_suffix.as_bytes(), (1, 2), ParseError::from(width)),
    ] {
        let expected = expected.with_dimensions(Dimensions {
            variables: dimensions.0,
            clauses: dimensions.1,
        });
        let parsed = Cnf::parse(input, input.len()).err();
        let visited = Cnf::parse_with(input, input.len(), |_, _| Ok::<_, ParseError>(())).err();
        assert_eq!(parsed, Some(expected));
        assert_eq!(visited, Some(expected));
    }
}

#[test]
fn caller_admission_errors_pass_unchanged_before_a_suffix_syntax_error() {
    let refusal = ParseError::from(Refusal::capacity(Resource::Work, 1));
    // A body too short for its header, then one that fits it.
    for input in [&b"p cnf 1 5\n1 0\nx 0\n"[..], &b"p cnf 1 2\n1 0\nx 0\n"[..]] {
        let result = Cnf::parse_with(input, input.len(), |_, _| Err(refusal));
        assert_eq!(result.err(), Some(refusal));
    }
}

#[test]
fn admission_sees_raw_and_normalized_widths_through_both_scans() {
    let expected = [(3, Some(2)), (2, None), (0, Some(0)), (3, Some(3))];
    // A body that fits its header, then one too short for its claimed clause count.
    for input in [
        &b"p cnf 3 4\n1 1 2 0\n3 -3 0\n0\n1 2 3 0\n"[..],
        &b"p cnf 3 14\n1 1 2 0\n3 -3 0\n0\n1 2 3 0\n"[..],
    ] {
        let mut widths = Vec::new();
        let _ = Cnf::parse_with(input, input.len(), |raw, normalized| {
            widths.push((raw, normalized));
            Ok::<_, ParseError>(())
        });
        assert_eq!(widths, expected);
    }
}

#[test]
fn identity_is_computed_once_in_the_cell_source_new_boxes() {
    let bytes = b"p cnf 1 1\n1 0\n";
    let (source, events) =
        ergodis_test_alloc::measure_current_thread_allocations(|| Source::new(bytes));
    assert_eq!(events.allocations, 1);
    let first: *const [u8; 32] = source.identity();
    let (second, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        source.identity() as *const [u8; 32]
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    assert!(std::ptr::eq(first, second));
    assert_eq!(
        *source.identity(),
        <[u8; 32]>::from(sha2::Sha256::digest(bytes))
    );
}

#[test]
fn clause_lookups_keep_tautologies_empty_and_shortened_clauses_apart() {
    let (tautology, empty, shortened) = (None, Some(&[][..]), Some(&[1, 2][..]));
    // Each kind of clause ends one of the formulas, so the last ordinal covers all three.
    for (bytes, expected) in [
        (
            &b"p cnf 3 4\n2 1 1 0\n3 0\n0\n3 -3 0\n"[..],
            [shortened, Some(&[3][..]), empty, tautology],
        ),
        (
            &b"p cnf 3 4\n3 -3 0\n3 0\n2 1 1 0\n0\n"[..],
            [tautology, Some(&[3]), shortened, empty],
        ),
        (
            &b"p cnf 3 4\n0\n3 -3 0\n3 0\n2 1 1 0\n"[..],
            [empty, tautology, Some(&[3]), shortened],
        ),
    ] {
        let cnf = Cnf::parse(bytes, bytes.len()).unwrap();
        assert_eq!((cnf.stats().tautologies, cnf.stats().shortened), (1, 1));
        let view = cnf.view();
        assert_eq!(view.clauses().len(), 4);
        assert!(view.clauses().eq(expected));
        let widths = expected.map(|clause| clause.map(|literals| literals.len() as u32));
        assert!(view.widths().eq(widths));
        for (ordinal, clause) in expected.into_iter().enumerate() {
            assert_eq!(view.normalized(ordinal), clause);
            assert_eq!(cnf.normalized(ordinal), clause);
            if let Some(literals) = clause {
                assert_eq!(view.clause(ordinal), literals);
            }
        }
        assert_eq!(view.normalized(4), None);
        assert_eq!(cnf.normalized(4), None);
        assert!(std::panic::catch_unwind(|| view.clause(4)).is_err());
    }
}
