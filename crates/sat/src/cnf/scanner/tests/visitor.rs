use super::tests::{run_dimacs_byte_reference, scan_kernel};
use super::*;
use crate::outcome::Resource;

#[derive(Clone, Copy, Debug)]
enum Backend {
    Byte,
    Dispatched,
    Portable,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Avx512,
    #[cfg(target_arch = "x86_64")]
    Vbmi,
}

fn callback_error(kind: u8) -> ParseError {
    match kind {
        0 => ParseError::SYNTAX,
        1 => ParseError::Refused {
            refusal: Refusal::Capacity {
                resource: Resource::ClauseWidth,
                limit: 1024,
            },
            dimensions: None,
        },
        2 => ParseError::Refused {
            refusal: Refusal::Capacity {
                resource: Resource::WorkspaceBytes,
                limit: 0,
            },
            dimensions: None,
        },
        3 => ParseError::Refused {
            refusal: Refusal::NotApplicable(crate::outcome::Shape::Encoding),
            dimensions: None,
        },
        4 => ParseError::SYNTAX,
        5 => ParseError::Refused {
            refusal: Refusal::NotApplicable(crate::outcome::Shape::NoWitness),
            dimensions: None,
        },
        _ => unreachable!(),
    }
}

type VisitorTrace = (Vec<Vec<i32>>, Result<(u32, u32), String>);

fn trace(input: &[u8], backend: Backend, failure: Option<(usize, u8)>) -> VisitorTrace {
    let mut stream = Vec::new();
    let mut visit = |clause: &mut [i32]| {
        let ordinal = stream.len();
        stream.push(clause.to_vec());
        clause.reverse();
        match failure {
            Some((at, kind)) if at == ordinal => Err(callback_error(kind)),
            _ => Ok(()),
        }
    };
    let result = match backend {
        Backend::Byte => run_dimacs_byte_reference([input], &mut visit),
        Backend::Dispatched => scan_dimacs_clauses::<ParseError>(input, &mut visit),
        Backend::Portable => scan_kernel(0, false, input, &mut visit),
        #[cfg(target_arch = "x86_64")]
        Backend::Avx2 => scan_kernel(32, false, input, &mut visit),
        #[cfg(target_arch = "x86_64")]
        Backend::Avx512 => scan_kernel(64, false, input, &mut visit),
        #[cfg(target_arch = "x86_64")]
        Backend::Vbmi => scan_kernel(64, true, input, &mut visit),
    };
    (
        stream,
        result.map_err(|error| format!("{error:?}: {error}")),
    )
}

fn backends() -> Vec<Backend> {
    let mut backends = vec![Backend::Dispatched, Backend::Portable];
    #[cfg(target_arch = "x86_64")]
    for width in super::tests::available_dimacs_vector_widths() {
        backends.push(match width {
            32 => Backend::Avx2,
            64 => Backend::Avx512,
            _ => unreachable!(),
        });
    }
    #[cfg(target_arch = "x86_64")]
    if super::tests::dimacs_vector_available(64, true) {
        backends.push(Backend::Vbmi);
    } else {
        eprintln!("skipping forced VBMI DIMACS scanner: required CPU features unavailable");
    }
    backends
}

fn check(input: &[u8], failures: &[Option<(usize, u8)>], backends: &[Backend]) {
    for &failure in failures {
        let expected = trace(input, Backend::Byte, failure);
        for &backend in backends {
            assert_eq!(
                trace(input, backend, failure),
                expected,
                "{backend:?}, callback {failure:?}, input {input:?}"
            );
        }
    }
}

#[test]
fn every_backend_preserves_visitor_calls_and_injected_errors() {
    let backends = backends();
    let mut failures = vec![None];
    for ordinal in 0..3 {
        for kind in 0..6 {
            failures.push(Some((ordinal, kind)));
        }
    }
    for input in [
        &b"p cnf 3 3\n1 -2 0\n0\n+3 -0"[..],
        b"p cnf 3 3\n1 0\n2 0\nx 0\n",
        b"p cnf 3 3\n1 0\n2 0\np cnf 3 1\n3 0\n",
        b"p cnf 3 2\n1 0\n2 0\n3 0\n",
        b"p cnf 3 3\n1 0\n2 0\n3",
        b"p cnf 3 3\n1 0\n2 0\n2147483648 0\n",
        b"p cnf 3 3\n1 0\n2 0\n4 0\n",
        b"\r\x0c\tc ignored 999 - +\np cnf 3 3\n1 0\n\r\x0c\tc 000 -42\n2 0\n3 0",
        b"p cnf +3 +3\r\n1 0\r\n\r\x0c\t\nc 999 + -\n2 0\n+0003 0",
        b"p cnf 3 1\n1\x0b0\n",
        b"p cnf -0 0\n",
        b"p cnf 3 1 extra\n1 0\n",
    ] {
        check(input, &failures, &backends);
    }
    // A later width failure must not bypass an earlier failing callback.
    let wide = format!("p cnf 1 2\n1 0\n{}0\n", "1 ".repeat(1025));
    check(wide.as_bytes(), &[None, Some((0, 3))], &backends);
}

#[test]
fn comments_and_padded_numbers_cross_tile_boundaries() {
    let backends = backends();
    let input = format!(
        "p cnf 3 3\n1 0\n\r\x0c\tc {}\n2 0\n+{}3 -0",
        "9-+01 ".repeat(690),
        "0".repeat(40)
    );
    check(
        input.as_bytes(),
        &[None, Some((0, 3)), Some((1, 5))],
        &backends,
    );
    for whitespace in ['\r', '\u{000c}', '\t'] {
        let padding = whitespace.to_string().repeat(129);
        let input = format!("p cnf 2 2\n1 0\n{padding}c 42 - +\n2 0");
        check(input.as_bytes(), &[None, Some((0, 2))], &backends);
        let input = format!("p cnf 2 2\n1 0{padding}c 42\n2 0");
        check(input.as_bytes(), &[None], &backends);
    }
}

#[test]
fn header_remainder_can_start_with_whitespace_before_a_comment() {
    let backends = backends();
    for whitespace in ['\r', '\u{000c}', '\t'] {
        let input = format!("p cnf 1 1\n{whitespace}{whitespace}c 42 + -\n1 0");
        let expected = trace(input.as_bytes(), Backend::Byte, None);
        assert_eq!(expected.0, [vec![1]]);
        assert_eq!(expected.1, Ok((1, 1)));
        for &backend in &backends {
            assert_eq!(
                trace(input.as_bytes(), backend, None),
                expected,
                "whitespace {whitespace:?}, {backend:?}"
            );
        }
    }
}

#[test]
fn eight_word_groups_preserve_every_terminator_and_exception_lane() {
    let backends = backends();
    for zeroes in 0_u32..256 {
        let mut body = String::new();
        for lane in 0..8 {
            if zeroes & (1 << lane) != 0 {
                body.push_str("0 ");
            } else {
                body.push_str(&format!(
                    "{}{} ",
                    if lane % 2 == 0 { "+" } else { "-" },
                    &"12345678"[..lane + 1]
                ));
            }
        }
        body.push_str("1 0\n");
        body.push_str(&" ".repeat(80));
        let input = format!("p cnf 2147483647 {}\n{body}", zeroes.count_ones() + 1);
        check(
            input.as_bytes(),
            &[None, Some((0, 3)), Some((1, 5))],
            &backends,
        );
    }
    for lane in 0..8 {
        for bad in [
            "x",
            "c",
            "p",
            "+",
            "2x",
            "111111111",
            "9999999999",
            "-2147483648",
        ] {
            let mut words = ["1", "0", "2", "0", "3", "0", "1", "0"];
            words[lane] = bad;
            for separator in [" ", "\n"] {
                let input = format!("p cnf 3 4\n{}\n{}", words.join(separator), " ".repeat(80));
                check(
                    input.as_bytes(),
                    &[None, Some((0, 3)), Some((1, 5))],
                    &backends,
                );
            }
        }
    }
    for padding in 0..=64 {
        let body = "1 -23 +456 0 7891 -23456 +789123 0\n".repeat(3);
        let input = format!(
            "{}p cnf 1000000 6\n{}{}{}",
            " ".repeat(padding),
            " ".repeat(padding),
            body,
            " ".repeat(80)
        );
        check(input.as_bytes(), &[None], &backends);
    }
}

#[test]
fn borrowed_batch_clauses_preserve_pending_values_at_capacity_boundaries() {
    let backends = backends();
    let mut inputs = vec![format!("p cnf 3 601\n1 0\n{}", "1 -2 3 0\n".repeat(600))];
    for width in [1023, 1024, 1025] {
        inputs.push(format!("p cnf 3 2\n1 0\n{}0\n", "1 ".repeat(width)));
    }
    for input in inputs {
        check(
            input.as_bytes(),
            &[None, Some((0, 3)), Some((127, 5)), Some((599, 1))],
            &backends,
        );
    }
}

fn syntax() -> Result<(u32, u32), String> {
    Err(format!("{0:?}: {0}", ParseError::SYNTAX))
}

#[test]
fn tokens_split_across_vector_lanes_keep_their_values() {
    let backends = backends();
    let mut clauses = Vec::new();
    let mut body = String::new();
    for length in 1..=10 {
        let mut clause = Vec::new();
        for sign in [1, -1] {
            let magnitude: i32 = "1987654321"[..length].parse().unwrap();
            clause.push(sign * magnitude);
            body.push_str(&format!(
                "{}{} ",
                if sign < 0 { "-" } else { "+" },
                magnitude
            ));
        }
        clause.push(length as i32);
        body.push_str(&format!("{length} 0\n"));
        clauses.push(clause);
    }
    for padding in 0..=72 {
        let input = format!(
            "p cnf 2147483647 10\n{}{body}{}",
            " ".repeat(padding),
            " ".repeat(80)
        );
        for &backend in &backends {
            assert_eq!(
                trace(input.as_bytes(), backend, None),
                (clauses.clone(), Ok((i32::MAX as u32, 10))),
                "padding {padding}, {backend:?}"
            );
        }
    }
}

#[test]
fn width_1024_is_accepted_and_1025_refused() {
    let backends = backends();
    let refused = Err(format!("{0:?}: {0}", WIDTH_REFUSAL));
    for padding in 0..=16 {
        for width in [1024, 1025] {
            let literals: Vec<i32> = (1..=width).collect();
            let words: Vec<String> = literals.iter().map(i32::to_string).collect();
            let input = format!(
                "p cnf 1025 3\n-1 0\n{}{} 0\n2 0\n",
                " ".repeat(padding),
                words.join(" ")
            );
            let expected = if width == 1024 {
                (vec![vec![-1], literals, vec![2]], Ok((1025, 3)))
            } else {
                (vec![vec![-1]], refused.clone())
            };
            for &backend in &backends {
                assert_eq!(
                    trace(input.as_bytes(), backend, None),
                    expected,
                    "width {width}, padding {padding}, {backend:?}"
                );
            }
        }
    }
}

#[test]
fn header_word_sequence_errors_are_unchanged() {
    let backends = backends();
    for (input, expected) in [
        (&b"p cnf 1 1\n1 0\n"[..], Ok((1, 1))),
        (b" p  cnf\t+01 1\n1 0\n", Ok((1, 1))),
        (b"c x\np cnf 1 0", Ok((1, 0))),
        (b"p cnf 1 1", syntax()),
        (b"p\n", syntax()),
        (b"p cnf\n", syntax()),
        (b"p cnf 1\n", syntax()),
        (b"p cnf 1 1 1\n1 0\n", syntax()),
        (b"p cfn 1 1\n1 0\n", syntax()),
        (b"pcnf 1 1\n1 0\n", syntax()),
        (b"p p cnf 1 1\n1 0\n", syntax()),
        (b"p cnf -1 1\n1 0\n", syntax()),
        (b"p cnf 1 x\n1 0\n", syntax()),
        (b"p cnf 1 1\np cnf 1 1\n1 0\n", syntax()),
        (b"1 0\np cnf 1 1\n", syntax()),
        (b"p cnf 1 2\n1 0\np cnf 1 1\n", syntax()),
    ] {
        for &backend in &backends {
            assert_eq!(
                trace(input, backend, None).1,
                expected,
                "{backend:?}, input {input:?}"
            );
        }
    }
}
