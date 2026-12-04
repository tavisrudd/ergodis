use super::*;

/// The reference reading: the rules in the module documentation, written
/// the obvious way.
fn reference(bytes: &[u8], arity: usize) -> Result<Vec<u32>, (u64, FactErrorKind)> {
    let mut out = Vec::new();
    for (index, line) in bytes.split(|&b| b == b'\n').enumerate() {
        let line_number = index as u64 + 1;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let mut columns = 0;
        for field in line.split(|&b| b == b'\t') {
            let field = field.trim_ascii();
            if field.is_empty() || field.len() > 10 || !field.iter().all(u8::is_ascii_digit) {
                return Err((line_number, FactErrorKind::Malformed));
            }
            let value = field
                .iter()
                .fold(0u64, |value, &digit| value * 10 + u64::from(digit - b'0'));
            out.push(u32::try_from(value).map_err(|_| (line_number, FactErrorKind::Malformed))?);
            columns += 1;
        }
        if columns != arity {
            return Err((line_number, FactErrorKind::Columns));
        }
    }
    Ok(out)
}

fn check(bytes: &[u8], arity: usize) {
    let expected = reference(bytes, arity);
    for threads in [1, 2, 3, 8] {
        let got = parse(bytes, arity, threads).map_err(|e| (e.line, e.kind));
        assert_eq!(got, expected, "arity {arity}, threads {threads}");
    }
}

#[test]
fn plain_lines_parse_on_the_fast_path() {
    check(b"1\t2\n30\t40\n", 2);
    check(b"0\t4294967295\n12345678\t99999999\n", 2);
    check(b"7\n8\n9\n", 1);
    check(b"1\t2\t3\n4\t5\t6\n", 3);
    check(b"1\t2\t3\t4\n", 4);
}

#[test]
fn crlf_spaces_and_a_missing_final_newline_are_accepted() {
    check(b"1\t2\r\n3\t4\r\n", 2);
    check(b"1\t2\n3\t4", 2);
    check(b" 1 \t\x0c2\r\r\n", 2);
    check(b"0000000001\t2\n", 2);
}

#[test]
fn empty_and_blank_texts_have_no_tuples() {
    check(b"", 2);
    check(b"\n\n", 2);
    check(b" \t \r\n\r\n  ", 1);
    check(b"1\t2\n\n \n3\t4\n", 2);
}

#[test]
fn malformed_lines_are_refused_with_their_line() {
    check(b"1\t2\n3\tx\n", 2);
    check(b"1\t2\n3\t\n", 2);
    check(b"1\t2\n4294967296\t1\n", 2);
    check(b"1\t2\n12345678901\t1\n", 2);
    check(b"1\t2\n-1\t1\n", 2);
    check(b"1\t2\n1 2\t1\n", 2);
    check(b"1\t2\n1\t2\t3\n", 2);
    check(b"1\t2\n1\n", 2);
    // A malformed field after too many columns is refused as malformed.
    check(b"1\t2\t3\tx\n", 2);
    // The first refusal in line order wins.
    check(b"1\n1\tx\n", 2);
    check(b"1\tx\n1\n", 2);
    check(b"1\t2\n", 0);
    check(b"1\t2\t3\t4\t5\n", 5);
}

/// A deterministic text of `rows` lines mixing plain lines with every
/// irregular shape the full rules accept, refusing at `bad` when given.
fn mixed(rows: usize, arity: usize, seed: u64, bad: Option<usize>) -> Vec<u8> {
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut text = Vec::new();
    for row in 0..rows {
        if Some(row) == bad {
            text.extend_from_slice(b"1\tz\n");
            continue;
        }
        let shape = next() % 16;
        if shape == 0 {
            text.extend_from_slice(b"\n");
            continue;
        }
        for column in 0..arity {
            if column > 0 {
                text.push(b'\t');
            }
            let value = match next() % 4 {
                0 => next() % 10,
                1 => next() % 100_000_000,
                2 => u64::from(u32::MAX) - next() % 1000,
                _ => next() % 1_000_000_000,
            };
            if shape == 1 {
                text.push(b' ');
            }
            text.extend_from_slice(value.to_string().as_bytes());
        }
        text.extend_from_slice(if shape == 2 { b"\r\n" } else { b"\n" });
    }
    text
}

#[test]
fn many_chunks_parse_alike_on_every_thread_count() {
    for arity in 1..=4 {
        let text = mixed(3 * CHUNK_BYTES / (4 * arity), arity, arity as u64, None);
        assert!(chunk_bounds(&text).len() > 3);
        check(&text, arity);
        let mut unterminated = text.clone();
        unterminated.pop();
        check(&unterminated, arity);
    }
}

#[test]
fn the_first_refusal_is_reported_whatever_the_thread_count() {
    let rows = 3 * CHUNK_BYTES / 16;
    for bad in [5, rows / 2, rows - 1] {
        let text = mixed(rows, 2, 7, Some(bad));
        check(&text, 2);
    }
}

#[test]
fn a_line_longer_than_a_chunk_is_one_line() {
    let mut text = b"1\t2\n".to_vec();
    text.extend(std::iter::repeat_n(b' ', 2 * CHUNK_BYTES));
    text.extend_from_slice(b"3\t4\n5\t6\n");
    assert!(chunk_bounds(&text).windows(2).any(|w| w[0] == w[1]));
    check(&text, 2);
}

#[test]
fn the_fast_path_agrees_with_the_full_rules_on_every_digit_count() {
    let mut text = Vec::new();
    for digits in 1..=10u32 {
        let value = 10u64.pow(digits - 1) + 7;
        let value = value.min(u64::from(u32::MAX));
        text.extend_from_slice(format!("{value}\t{}\n", value / 3).as_bytes());
    }
    // Padding so every line sits inside the fast path's window.
    text.extend(std::iter::repeat_n(b'\n', WINDOW));
    check(&text, 2);
}

#[cfg(feature = "parallel")]
#[test]
fn aligned_parse_chunks_preserve_values_and_first_refusal() {
    for arity in 1..=5 {
        for bad in [None, Some(8)] {
            let mut bytes = mixed(13, arity, 37, bad);
            bytes.pop(); // Exercise the last line without its newline.
            let lines: Vec<usize> = bytes
                .iter()
                .enumerate()
                .filter_map(|(at, &byte)| (byte == b'\n').then_some(at + 1))
                .collect();
            let bounds = [0, lines[2], lines[6], bytes.len()];
            let expected = parse(&bytes, arity, 1);
            let actual = parallel::parse(&bytes, arity, 3, &bounds, &|_, _| {});
            assert_eq!(actual, expected, "arity {arity}, bad {bad:?}");
        }
    }
}

/// The line loop of every arity, entered repeatedly over a presized
/// output, allocates nothing, on plain lines and on lines it hands to the
/// full rules.
#[test]
fn the_line_loop_allocates_nothing() {
    for arity in 1..=5 {
        let text = mixed(2000, arity, 5, None);
        let mut out = vec![0u32; tuple_bound(text.len(), arity) * arity];
        let (tuples, allocations) = ergodis_test_alloc::counted(|| {
            let mut tuples = 0;
            for _ in 0..100 {
                tuples = parse_range(&text, 0, text.len(), arity, &mut out).unwrap();
            }
            tuples
        });
        assert_eq!(allocations, 0, "arity {arity}");
        assert_eq!(
            out[..tuples * arity],
            reference(&text, arity).unwrap()[..],
            "arity {arity}"
        );
    }
}

/// The text one tuple column formats to, built independently.
fn reference_text(tuples: &[u32], arity: usize) -> Vec<u8> {
    let mut text = String::new();
    for tuple in tuples.chunks_exact(arity) {
        let fields: Vec<String> = tuple.iter().map(u32::to_string).collect();
        text.push_str(&fields.join("\t"));
        text.push('\n');
    }
    text.into_bytes()
}

/// Values of every digit count, both ends of the range included.
fn spread(count: usize, seed: u64) -> Vec<u32> {
    let mut state = seed | 1;
    (0..count)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            match i % 13 {
                0 => 0,
                1 => u32::MAX,
                k => (state as u32) >> (3 * (k - 2)),
            }
        })
        .collect()
}

#[test]
fn the_format_loop_writes_the_reference_text_and_allocates_nothing() {
    for arity in 1..=6 {
        let tuples = spread(arity * 997, arity as u64);
        let mut out = vec![0u8; chunk_bytes(997, arity).unwrap()];
        let (len, allocations) = ergodis_test_alloc::counted(|| {
            let mut len = 0;
            for _ in 0..100 {
                len = format_chunk(&tuples, arity, &mut out);
            }
            len
        });
        assert_eq!(allocations, 0, "arity {arity}");
        assert_eq!(
            out[..len],
            reference_text(&tuples, arity)[..],
            "arity {arity}"
        );
        assert_eq!(text_len(&tuples), len, "arity {arity}");
    }
}

#[test]
fn a_written_file_is_the_same_on_every_thread_count_and_reads_back() {
    let dir = std::env::temp_dir().join(format!("fact-text-write-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.facts");
    for arity in [1, 2, 3, 5] {
        for rows in [0, 1, 7, 64, 1000] {
            let tuples = spread(rows * arity, 7 + rows as u64);
            let expected = reference_text(&tuples, arity);
            for threads in [1, 2, 3, 8] {
                for chunk_tuples in [1, 7, 64, WRITE_CHUNK_TUPLES] {
                    for max_bytes in [0, 100, 1 << 12, 8 << 20] {
                        let batching = WriteBatching {
                            min_interval: std::time::Duration::ZERO,
                            max_bytes,
                        };
                        write_chunked(&path, &tuples, arity, threads, chunk_tuples, batching)
                            .unwrap();
                        assert_eq!(
                            std::fs::read(&path).unwrap(),
                            expected,
                            "arity {arity}, rows {rows}, threads {threads}, \
                                 chunk {chunk_tuples}, budget {max_bytes}"
                        );
                    }
                }
            }
            assert_eq!(read(&path, arity, 2).unwrap(), tuples);
        }
    }
    // A shorter file over a longer one leaves none of the longer one.
    write(&path, &[1, 2, 3, 4], 2, 4).unwrap();
    write(&path, &[5, 6], 2, 4).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"5\t6\n");
    assert_eq!(
        write(&path, &[1, 2, 3], 2, 1).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
    assert_eq!(
        write(&path, &[], 0, 1).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

/// A sink that records the length of each write call.
struct Calls(Vec<u8>, Vec<usize>);

impl std::io::Write for Calls {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(bytes);
        self.1.push(bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn one_thread_writes_when_the_interval_passes_the_buffer_fills_or_the_text_ends() {
    let tuples = spread(2 * 1000, 3);
    let expected = reference_text(&tuples, 2);
    let calls = |min_interval, max_bytes| {
        let mut sink = Calls(Vec::new(), Vec::new());
        let batching = WriteBatching {
            min_interval,
            max_bytes,
        };
        write_sequential(&mut sink, &tuples, 2, 100, batching).unwrap();
        assert_eq!(sink.0, expected);
        sink.1
    };
    let never = std::time::Duration::MAX;
    // A text the buffer holds is one write, at the end.
    assert_eq!(calls(never, 1 << 20), vec![expected.len()]);
    // With no interval every chunk is written as it is formatted.
    assert_eq!(calls(std::time::Duration::ZERO, 1 << 20).len(), 10);
    // A budget below one chunk holds one chunk, and a full buffer is
    // written whatever the interval.
    assert_eq!(calls(never, 0).len(), 10);
    let pair = calls(never, chunk_bytes(200, 2).unwrap());
    assert_eq!(pair.len(), 5);
    assert_eq!(pair.iter().sum::<usize>(), expected.len());
    // An empty column writes nothing.
    let mut sink = Calls(Vec::new(), Vec::new());
    write_sequential(&mut sink, &[], 2, 100, WriteBatching::default()).unwrap();
    assert!(sink.1.is_empty());
    assert_eq!(
        chunk_bytes(1024, usize::MAX / 8).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
}

#[test]
fn a_file_reads_as_its_text_parses() {
    let dir = std::env::temp_dir().join(format!("fact-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pairs.facts");
    let text = mixed(3 * CHUNK_BYTES / 16, 2, 11, None);
    std::fs::write(&path, &text).unwrap();
    let expected = reference(&text, 2).unwrap();
    for threads in [1, 4] {
        assert_eq!(read(&path, 2, threads).unwrap(), expected);
    }
    std::fs::write(&path, b"").unwrap();
    assert_eq!(read(&path, 2, 4).unwrap(), Vec::<u32>::new());
    std::fs::write(&path, b"1\t2\nx\n").unwrap();
    let error = read(&path, 2, 1).unwrap_err().to_string();
    assert_eq!(error, "line 2: malformed fact");
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
