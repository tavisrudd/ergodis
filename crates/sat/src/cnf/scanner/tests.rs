use super::*;
use crate::outcome::Resource;

// Scan with a forced kernel; vector widths require detected CPU features.
pub(super) fn scan_kernel<E: From<ParseError>>(
    width: usize,
    batch: bool,
    mut input: &[u8],
    consume: &mut impl Visitor<E>,
) -> Result<(u32, u32), E> {
    let mut scanner = DimacsScanner::default();
    let header = scan_dimacs_header(&mut scanner, &mut input)?;
    // SAFETY: callers select vector kernels only after feature detection;
    // width zero uses only portable operations.
    unsafe {
        match (width, batch) {
            (0, _) => scan_dimacs_body_kernel::<0, false, _>(input, &mut scanner, consume),
            #[cfg(target_arch = "x86_64")]
            (32, _) => scan_dimacs_body_kernel::<32, false, _>(input, &mut scanner, consume),
            #[cfg(target_arch = "x86_64")]
            (64, false) => scan_dimacs_body_kernel::<64, false, _>(input, &mut scanner, consume),
            #[cfg(target_arch = "x86_64")]
            (64, true) => scan_dimacs_body_kernel::<64, true, _>(input, &mut scanner, consume),
            _ => unreachable!(),
        }?;
    }
    Ok(header)
}

#[test]
fn shared_reader_handles_long_comments_without_growing() {
    let input = format!("c {}\np cnf 3 2\n1\n-2 0 3 0", "x".repeat(8192));
    let mut count = 0;
    let header = scan_dimacs_clauses::<ParseError>(input.as_bytes(), |_| {
        count += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(header, (3, 2));
    assert_eq!(count, 2);
}

#[test]
fn shared_reader_accepts_plus_crlf_and_indented_comments() {
    let input = b" \tc indented comment\r\n\tp cnf +1 +1\r\n  \tc another comment\r\n+1 +0\r\n";
    let mut count = 0;
    let result = scan_dimacs_clauses::<ParseError>(&input[..], |clause: &mut [i32]| {
        assert_eq!(clause, &[1]);
        count += 1;
        Ok(())
    });
    assert_eq!(result.unwrap(), (1, 1));
    assert_eq!(count, 1);
}

#[test]
fn shared_reader_whitespace_is_ascii_only() {
    for input in ["p\u{00a0}cnf 1 1\n1 0\n", "p cnf 1 1\n1\u{2003}0\n"] {
        assert!(matches!(
            scan_dimacs_clauses::<ParseError>(input.as_bytes(), |_| Ok(())),
            Err(ParseError::SYNTAX),
        ));
    }
    assert_eq!(
        scan_dimacs_clauses::<ParseError>(&b"p\tcnf 1 1\r\n1\x0c0\n"[..], |_| Ok(())).unwrap(),
        (1, 1),
    );
}

#[test]
fn shared_reader_rejects_overlong_nonzero_and_invalid_tokens() {
    for word in [
        "1".repeat(33),
        "x".repeat(33),
        format!("{}+1", "0".repeat(40)),
    ] {
        let input = format!("p cnf 1 1\n{word} 0\n");
        assert!(matches!(
            scan_dimacs_clauses::<ParseError>(input.as_bytes(), |_| Ok(())),
            Err(ParseError::SYNTAX),
        ));
    }
}

#[test]
fn shared_reader_accepts_long_zero_padding_without_allocating() {
    for zeros in [30, 31, 32, 33, 4096] {
        let padding = "0".repeat(zeros);
        for (input, header, expected) in [
            (
                format!("p cnf +{padding}12 {padding}1\r\n+{padding}12 -{padding}1 {padding}0\r\n"),
                (12, 1),
                &[12, -1][..],
            ),
            (format!("p cnf 5 1\n+{padding}5 0\n"), (5, 1), &[5][..]),
        ] {
            let mut observed = false;
            let (result, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
                scan_dimacs_clauses::<ParseError>(input.as_bytes(), |clause: &mut [i32]| {
                    assert_eq!(clause, expected);
                    observed = true;
                    Ok(())
                })
            });
            assert_eq!(result.unwrap(), header);
            assert!(observed);
            assert_eq!(events.allocations, 0);
            assert_eq!(events.reallocations, 0);
            // Byte transitions compact an overlong padded token in the carry buffer.
            let mut clauses = Vec::new();
            let reference = run_dimacs_byte_reference([input.as_bytes()], &mut |clause| {
                clauses.push(clause.to_vec());
                Ok(())
            });
            assert_eq!(reference.unwrap(), header);
            assert_eq!(clauses, [expected]);
        }
    }
}

pub(super) fn run_dimacs_byte_reference<'a>(
    windows: impl IntoIterator<Item = &'a [u8]>,
    consume: &mut impl FnMut(&mut [i32]) -> Result<(), ParseError>,
) -> Result<(u32, u32), ParseError> {
    let mut scanner = DimacsScanner::default();
    for window in windows {
        // An existing carry token retains byte transitions. A numeric word
        // begun in this window also gets the fast reader's prefix checks.
        let mut numeric_prefix = false;
        let mut magnitude = 0_u32;
        for &byte in window {
            if scanner.token_len == 0 && !scanner.comment && !byte.is_ascii_whitespace() {
                numeric_prefix = (scanner.header_word == 0 || scanner.header_word >= 3)
                    && !(scanner.line_start && matches!(byte, b'c' | b'p'));
                magnitude = 0;
                if numeric_prefix && matches!(byte, b'+' | b'-') {
                    scanner.byte(byte, consume)?;
                    continue;
                }
            }
            if numeric_prefix && !byte.is_ascii_whitespace() {
                let digit = byte.wrapping_sub(b'0');
                if digit > 9 {
                    return Err(ParseError::SYNTAX);
                }
                magnitude = checked_dimacs_digit!(magnitude, digit);
            }
            scanner.byte(byte, consume)?;
            if byte.is_ascii_whitespace() {
                numeric_prefix = false;
            }
        }
    }
    scanner.byte(b'\n', consume)?;
    let header = scanner.header.ok_or(ParseError::SYNTAX)?;
    if scanner.clause_len != 0 || scanner.observed != header.1 {
        return Err(ParseError::SYNTAX);
    }
    Ok(header)
}

#[test]
fn slice_scanner_matches_byte_scanner_on_mutations() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    let seed = b"c preface\n p cnf +3 3\r\n1 -2 0\n c middle\n+3 0\n-1 2 0";
    let edits = proptest::collection::vec((0..seed.len(), any::<u8>()), 0..8);
    for _ in 0..1024 {
        let mut input = seed.to_vec();
        for (position, byte) in edits.new_tree(&mut runner).unwrap().current() {
            input[position] = byte;
        }
        let mut expected = Vec::new();
        let reference =
            run_dimacs_byte_reference([input.as_slice()], &mut |clause: &mut [i32]| {
                expected.push(clause.to_vec());
                Ok(())
            });
        let mut actual = Vec::new();
        let result = scan_dimacs_clauses::<ParseError>(&input, |clause: &mut [i32]| {
            actual.push(clause.to_vec());
            Ok(())
        });
        match (&reference, &result) {
            (Ok(left), Ok(right)) => {
                assert_eq!(left, right);
                assert_eq!(expected, actual);
            }
            (Err(left), Err(right)) => {
                assert_eq!(std::mem::discriminant(left), std::mem::discriminant(right));
            }
            _ => panic!("scanner disagreement for {input:?}: {reference:?} / {result:?}"),
        }
    }
}

#[test]
fn slice_header_decimal_limits_are_checked() {
    for (input, expected) in [
        (&b"p cnf 4294967295 0\n"[..], (u32::MAX, 0)),
        (&b"p cnf 0 4294967295\n"[..], (0, u32::MAX)),
    ] {
        let mut reader = input;
        assert_eq!(
            scan_dimacs_header(&mut DimacsScanner::default(), &mut reader).unwrap(),
            expected
        );
    }
    assert_eq!(
        scan_dimacs_clauses::<ParseError>(&b"p cnf 4294967295 0\n"[..], |_| Ok(())).unwrap(),
        (u32::MAX, 0)
    );
    for input in [
        &b"p cnf 4294967296 0\n"[..],
        &b"p cnf 0 4294967296\n"[..],
        &b"p cnf 4294967295 1\n2147483648 0\n"[..],
    ] {
        assert!(matches!(
            scan_dimacs_clauses::<ParseError>(input, |_| Ok(())),
            Err(ParseError::SYNTAX)
        ));
    }
    scan_dimacs_clauses::<ParseError>(
        &b"p cnf 4294967295 1\n2147483647 0\n"[..],
        |clause: &mut [i32]| {
            assert_eq!(clause, &[i32::MAX]);
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn slice_scan_rejects_count_mismatches_and_unterminated_clauses() {
    for input in [
        &b"p cnf 1 0\n1 0\n"[..],
        &b"p cnf 1 2\n1 0\n"[..],
        &b"p cnf 1 1\n1"[..],
        &b"p cnf 1 1\n1\n"[..],
    ] {
        assert!(matches!(
            scan_dimacs_clauses::<ParseError>(input, |_| Ok(())),
            Err(ParseError::SYNTAX)
        ));
    }
}

#[test]
fn clause_count_overrun_precedes_callback_errors() {
    for width_error in [false, true] {
        let mut called = false;
        let result = scan_dimacs_clauses::<ParseError>(&b"p cnf 1 0\n1 0\n"[..], |_| {
            called = true;
            Err(if width_error {
                ParseError::Refused {
                    refusal: Refusal::Capacity {
                        resource: Resource::ClauseWidth,
                        limit: 1024,
                    },
                    dimensions: None,
                }
            } else {
                ParseError::Refused {
                    refusal: Refusal::NotApplicable(crate::outcome::Shape::Encoding),
                    dimensions: None,
                }
            })
        });
        assert!(matches!(result, Err(ParseError::SYNTAX)));
        assert!(!called);
        let result = scan_dimacs_clauses::<ParseError>(&b"p cnf 1 1\n1 0\n"[..], |_| {
            Err(if width_error {
                ParseError::Refused {
                    refusal: Refusal::Capacity {
                        resource: Resource::ClauseWidth,
                        limit: 1024,
                    },
                    dimensions: None,
                }
            } else {
                ParseError::Refused {
                    refusal: Refusal::NotApplicable(crate::outcome::Shape::Encoding),
                    dimensions: None,
                }
            })
        });
        if width_error {
            assert!(matches!(
                result,
                Err(ParseError::Refused {
                    refusal: Refusal::Capacity {
                        resource: Resource::ClauseWidth,
                        limit: 1024
                    },
                    dimensions: None
                })
            ));
        } else {
            assert!(matches!(
                result,
                Err(ParseError::Refused {
                    refusal: Refusal::NotApplicable(crate::outcome::Shape::Encoding),
                    dimensions: None
                })
            ));
        }
    }
}

#[test]
#[ignore = "retained instruction-count probe for the in-memory DIMACS scanner"]
fn prepared_dimacs_scan_probe() {
    let input = std::fs::read(
        std::env::var("ERGODIS_DIMACS_INPUT").expect("set ERGODIS_DIMACS_INPUT to a DIMACS file"),
    )
    .unwrap();
    let iterations: usize = std::env::var("ERGODIS_PREPARED_ITERATIONS")
        .expect("set ERGODIS_PREPARED_ITERATIONS to the scan count")
        .parse()
        .expect("ERGODIS_PREPARED_ITERATIONS must be a non-negative integer");
    let kernel = std::env::var("ERGODIS_DIMACS_KERNEL").unwrap_or_else(|_| "dispatch".to_owned());
    let probe: unsafe fn(&[u8], usize) = match kernel.as_str() {
        "dispatch" => run_dimacs_dispatch_probe,
        "portable" => run_dimacs_scan_probe::<0, false>,
        #[cfg(target_arch = "x86_64")]
        "avx2" => {
            assert!(dimacs_vector_available(32, false));
            run_dimacs_scan_avx2_probe
        }
        #[cfg(target_arch = "x86_64")]
        "avx512" => {
            assert!(dimacs_vector_available(64, false));
            run_dimacs_scan_avx512_probe
        }
        #[cfg(target_arch = "x86_64")]
        "vbmi" => {
            assert!(dimacs_vector_available(64, true));
            run_dimacs_scan_vbmi_probe
        }
        _ => panic!("ERGODIS_DIMACS_KERNEL must be dispatch, portable, avx2, avx512 or vbmi"),
    };
    drop(kernel);
    // SAFETY: feature detection above admits each probe; dispatch and width
    // zero select their own capabilities or use only portable operations.
    unsafe { probe(&input, iterations) };
}

fn run_dimacs_scan_iterations(
    input: &[u8],
    iterations: usize,
    mut scan: impl FnMut(&[u8]) -> Result<(u32, u32), ParseError>,
) {
    for _ in 0..iterations {
        std::hint::black_box(scan(std::hint::black_box(input)).unwrap());
    }
}

fn consume_dimacs_probe_clause(clause: &mut [i32]) -> Result<(), ParseError> {
    std::hint::black_box(clause);
    Ok(())
}

fn run_dimacs_dispatch_probe(input: &[u8], iterations: usize) {
    run_dimacs_scan_iterations(input, iterations, |reader| {
        scan_dimacs_clauses::<ParseError>(reader, consume_dimacs_probe_clause)
    });
}

#[inline(always)]
unsafe fn run_dimacs_scan_probe<const WIDTH: usize, const BATCH: bool>(
    input: &[u8],
    iterations: usize,
) {
    const { assert!(WIDTH == 0 || WIDTH == 32 || WIDTH == 64) };
    run_dimacs_scan_iterations(input, iterations, |mut input| {
        let mut scanner = DimacsScanner::default();
        let header = scan_dimacs_header(&mut scanner, &mut input)?;
        // SAFETY: the caller enables the features required by WIDTH.
        unsafe {
            scan_dimacs_body_kernel::<WIDTH, BATCH, _>(
                input,
                &mut scanner,
                &mut consume_dimacs_probe_clause,
            )?;
        }
        Ok(header)
    });
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1")]
unsafe fn run_dimacs_scan_avx2_probe(input: &[u8], iterations: usize) {
    // SAFETY: the function's target features enable the 32-byte kernel.
    unsafe { run_dimacs_scan_probe::<32, false>(input, iterations) }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512f,avx512bw,bmi1")]
unsafe fn run_dimacs_scan_avx512_probe(input: &[u8], iterations: usize) {
    // SAFETY: the function's target features enable the 64-byte kernel.
    unsafe { run_dimacs_scan_probe::<64, false>(input, iterations) }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,avx512f,avx512bw,avx512vl,avx512vbmi,avx512vbmi2,bmi1")]
unsafe fn run_dimacs_scan_vbmi_probe(input: &[u8], iterations: usize) {
    // SAFETY: entry enables byte permutes/compression and AVX-512VL.
    unsafe { run_dimacs_scan_probe::<64, true>(input, iterations) }
}

#[test]
fn packed_decimal_matches_checked_integer_parsing_at_every_byte() {
    let check = |digits: &[u8]| {
        let expected = std::str::from_utf8(digits)
            .ok()
            .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|text| text.parse::<u32>().ok());
        let actual = parse_dimacs_decimal(digits);
        match expected {
            Some(value) => assert_eq!(actual.unwrap(), value, "{digits:?}"),
            None => assert!(matches!(actual, Err(ParseError::SYNTAX)), "{digits:?}"),
        }
    };
    for digits in [
        b"12345678".as_slice(),
        b"0000000012345678",
        b"4294967295",
        b"4294967296",
        b"0000000000000000000000000000000000000000",
    ] {
        for length in 0..=digits.len() {
            check(&digits[..length]);
        }
        for position in 0..digits.len() {
            for byte in 0..=255 {
                let mut changed = digits.to_vec();
                changed[position] = byte;
                check(&changed);
            }
        }
    }
}

#[test]
fn multi_digit_tokens_match_integer_parsing_across_blocks() {
    #[cfg(target_arch = "x86_64")]
    let widths = available_dimacs_vector_widths();
    for length in 3..=12 {
        for digits in [
            "123456789012"[..length].to_owned(),
            format!("{:0>length$}", "123"),
        ] {
            for sign in ["", "+", "-"] {
                let token = format!("{sign}{digits}");
                let expected = token.parse::<i32>().ok();
                let input = format!(
                    "p cnf 2147483647 1\n{}{token} 0\n{}",
                    " ".repeat(64),
                    " ".repeat(80)
                );
                #[cfg(target_arch = "x86_64")]
                assert_vector_scanners_match(input.as_bytes(), &widths);
                let mut clauses = Vec::new();
                let actual =
                    scan_dimacs_clauses::<ParseError>(input.as_bytes(), |clause: &mut [i32]| {
                        clauses.push(clause.to_vec());
                        Ok(())
                    });
                match expected {
                    Some(value) => {
                        assert_eq!(actual.unwrap(), (i32::MAX as u32, 1));
                        assert_eq!(clauses, [vec![value]], "{token}");
                    }
                    None => assert!(matches!(actual, Err(ParseError::SYNTAX))),
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn vector_classification_matches_ascii_at_every_byte_and_lane() {
    let check = |width, input: &[u8], actual: [u64; 4]| {
        let mut expected = [0; 4];
        for (index, &byte) in input[..width].iter().enumerate() {
            for (mask, class) in expected.iter_mut().zip([
                byte.is_ascii_whitespace(),
                byte.is_ascii_digit(),
                matches!(byte, b'+' | b'-'),
                byte == b'\n',
            ]) {
                *mask |= u64::from(class) << index;
            }
        }
        assert_eq!(actual, expected, "{input:?}, width {width}");
    };
    let widths = available_dimacs_vector_widths();
    for byte in 0..=255 {
        for lane in 0..64 {
            let mut input = [0; 64];
            input[lane] = byte;
            if widths.contains(&32) {
                // SAFETY: AVX2 was detected and the input holds 32 bytes.
                check(32, &input, unsafe { dimacs_byte_masks::<32>(&input) });
            }
            if widths.contains(&64) {
                // SAFETY: AVX-512F/BW were detected and the input holds 64 bytes.
                check(64, &input, unsafe { dimacs_byte_masks::<64>(&input) });
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn vector_scanners_preserve_block_values_and_errors() {
    let valid = b"c preface\np cnf 2147483647 4\n123 -12345678 +000000000123 0\n1 2 3 4 5 6 7 8 9 10 0\n c middle\n0000000123456789 0\n+000000000001 -1234567890 0\n";
    let inputs = std::iter::once(valid.to_vec()).chain((0..valid.len()).map(|index| {
        let mut changed = valid.to_vec();
        changed[index] = if index % 2 == 0 { b'x' } else { 0x0b };
        changed
    }));
    let widths = available_dimacs_vector_widths();
    for input in inputs {
        assert_vector_scanners_match(&input, &widths);
    }
}

#[cfg(target_arch = "x86_64")]
pub(super) fn dimacs_vector_available(width: usize, batch: bool) -> bool {
    std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("bmi1")
        && (width == 32
            || (std::is_x86_feature_detected!("avx512f")
                && std::is_x86_feature_detected!("avx512bw")))
        && (!batch
            || (width == 64
                && std::is_x86_feature_detected!("avx512vl")
                && std::is_x86_feature_detected!("avx512vbmi")
                && std::is_x86_feature_detected!("avx512vbmi2")))
}

#[cfg(target_arch = "x86_64")]
pub(super) fn available_dimacs_vector_widths() -> Vec<usize> {
    [32, 64].into_iter().filter(|&width| {
        let available = dimacs_vector_available(width, false);
        if !available {
            eprintln!("skipping forced {width}-byte DIMACS scanner: required CPU features unavailable");
        }
        available
    }).collect()
}

#[cfg(target_arch = "x86_64")]
fn assert_vector_scanners_match(input: &[u8], widths: &[usize]) {
    let mut expected_clauses = Vec::new();
    let expected = scan_kernel::<ParseError>(0, false, input, &mut |clause: &mut [i32]| {
        expected_clauses.push(clause.to_vec());
        Ok(())
    });
    for (width, batch) in widths
        .iter()
        .copied()
        .map(|width| (width, false))
        .chain(dimacs_vector_available(64, true).then_some((64, true)))
    {
        let mut clauses = Vec::new();
        let actual = scan_kernel::<ParseError>(width, batch, input, &mut |clause: &mut [i32]| {
            clauses.push(clause.to_vec());
            Ok(())
        });
        assert_eq!(expected_clauses, clauses, "width {width}, {input:?}");
        match (&expected, &actual) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (Err(a), Err(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
            _ => panic!("scanner mismatch, width {width}: {expected:?} / {actual:?}, {input:?}"),
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn vector_scanners_match_generated_tokens_at_every_block_alignment() {
    let widths = available_dimacs_vector_widths();
    let mut bodies = vec![
        // A consumed token clears line_start; the rest of this block is all
        // whitespace. The next block must recognize the comment's new line.
        format!("1 0{}\nc ignored\n{}", " ".repeat(124), " ".repeat(80)),
        format!("{}1 0\n", " \n\r\t\x0c".repeat(80)),
        format!("{}p cnf 1 1\n{}", "\n".repeat(80), " ".repeat(80)),
    ];
    let alphabet = b" \n\r\t\x0c019-+cpx";
    // Put each short byte combination after a valid clause, so rejection
    // cases still exercise the block loop before returning their exact error.
    for &a in alphabet {
        for &b in alphabet {
            for &c in alphabet {
                let mut body = b"1 0 ".to_vec();
                body.extend([a, b, c]);
                body.extend_from_slice(b" 0\n");
                body.extend_from_slice(&[b' '; 128]);
                bodies.push(String::from_utf8(body).unwrap());
            }
        }
    }
    for length in 32..=70 {
        for digit in ['0', '1', '9'] {
            for sign in ["", "+", "-"] {
                bodies.push(format!(
                    "{sign}{} 0\n{}",
                    digit.to_string().repeat(length),
                    " ".repeat(80)
                ));
            }
        }
    }
    for body in bodies {
        for padding in 0..=64 {
            let input = format!("p cnf 2147483647 1\n{}{body}", " ".repeat(padding));
            assert_vector_scanners_match(input.as_bytes(), &widths);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn prepared_vector_scanning_allocates_nothing() {
    let input = format!(
        "p cnf 123456789 128\n{}{}",
        "123 -12345678 +000123456789 0\n".repeat(64),
        "123 -12345678 +12345678 0\n".repeat(64)
    );
    let probes = [
        Some(run_dimacs_scan_probe::<0, false> as unsafe fn(&[u8], usize)),
        Some(run_dimacs_dispatch_probe),
        dimacs_vector_available(32, false).then_some(run_dimacs_scan_avx2_probe),
        dimacs_vector_available(64, false).then_some(run_dimacs_scan_avx512_probe),
        dimacs_vector_available(64, true).then_some(run_dimacs_scan_vbmi_probe),
    ];
    if probes[3].is_none() {
        eprintln!("skipping forced 64-byte allocation probe: required CPU features unavailable");
    }
    if probes[4].is_none() {
        eprintln!("skipping forced VBMI allocation probe: required CPU features unavailable");
    }
    for probe in probes.into_iter().flatten() {
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            // SAFETY: each selected probe has its required features enabled.
            unsafe { probe(input.as_bytes(), 16) }
        });
        assert_eq!(events.allocations, 0);
        assert_eq!(events.reallocations, 0);
    }
}
