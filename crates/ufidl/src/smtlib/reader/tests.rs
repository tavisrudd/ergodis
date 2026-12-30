use super::*;

fn read(src: &str) -> Reader {
    let mut rd = Reader::with_capacity(src.len());
    rd.read(src.as_bytes()).expect("script reads");
    rd
}

fn read_err(src: &str) -> ReadError {
    let mut rd = Reader::with_capacity(src.len());
    rd.read(src.as_bytes()).expect_err("script is rejected")
}

/// Children of a list node, following sibling links.
fn children(rd: &Reader, list: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut c = rd.node(list).data;
    while c != NONE {
        out.push(c);
        c = rd.node(c).next;
    }
    out
}

fn text<'s>(src: &'s str, rd: &Reader, id: u32) -> &'s str {
    let n = rd.node(id);
    &src[n.start as usize..n.end as usize]
}

#[test]
fn reads_every_lexical_form() {
    let src = "; comment\n(set-info :source |two\nlines|) (f |x| x 007 123456789012345678901234 1.50 #x1F #b101 \"a \"\"q\"\" b\")";
    let rd = read(src);
    let top = rd.first();
    let second = rd.node(top).next;
    assert_eq!(rd.node(second).next, NONE);

    let info = children(&rd, top);
    assert_eq!(rd.kind(info[0]), NodeKind::Symbol);
    assert_eq!(rd.kind(info[1]), NodeKind::Keyword);
    assert_eq!(text(src, &rd, info[1]), ":source");
    assert_eq!(rd.kind(info[2]), NodeKind::Symbol);
    assert_eq!(text(src, &rd, info[2]), "two\nlines");

    let app = children(&rd, second);
    let kinds: Vec<NodeKind> = app.iter().map(|&n| rd.kind(n)).collect();
    assert_eq!(
        kinds,
        [
            NodeKind::Symbol,
            NodeKind::Symbol,
            NodeKind::Symbol,
            NodeKind::Numeral,
            NodeKind::Numeral,
            NodeKind::Decimal,
            NodeKind::Hexadecimal,
            NodeKind::Binary,
            NodeKind::String,
        ]
    );
    // `|x|` and `x` are the same symbol.
    assert_eq!(rd.node(app[1]).data, rd.node(app[2]).data);
    assert_eq!(rd.symbol(src.as_bytes(), rd.node(app[1]).data), b"x");
    assert_eq!(text(src, &rd, app[4]), "123456789012345678901234");
    assert_eq!(text(src, &rd, app[8]), "a \"\"q\"\" b");
    assert_eq!(rd.node(second).end as usize, src.len());
}

#[test]
fn equal_spellings_share_one_symbol() {
    let rd = read("(a b a) (b c)");
    assert_eq!(rd.symbol_count(), 3);
    let first = children(&rd, rd.first());
    assert_eq!(rd.node(first[0]).data, rd.node(first[2]).data);
    assert_ne!(rd.node(first[0]).data, rd.node(first[1]).data);
}

#[test]
fn empty_lists_and_empty_scripts() {
    let rd = read("");
    assert_eq!(rd.first(), NONE);
    let rd = read("()");
    assert_eq!(rd.kind(rd.first()), NodeKind::List);
    assert_eq!(rd.node(rd.first()).data, NONE);
}

#[test]
fn rejects_malformed_input_with_offsets() {
    let cases = [
        ("(a))", ReadErrorCode::UnexpectedClose, 3),
        ("(a (b)", ReadErrorCode::UnclosedList, 0),
        ("(a |b", ReadErrorCode::UnterminatedQuotedSymbol, 3),
        ("(a \"b", ReadErrorCode::UnterminatedString, 3),
        ("(a \u{1}", ReadErrorCode::InvalidByte, 3),
        ("(12ab)", ReadErrorCode::InvalidLiteral, 1),
        ("(1.)", ReadErrorCode::InvalidLiteral, 1),
        ("(#xZ)", ReadErrorCode::InvalidLiteral, 1),
        ("(#b12)", ReadErrorCode::InvalidLiteral, 1),
    ];
    for (src, code, offset) in cases {
        assert_eq!(read_err(src), ReadError { code, offset }, "{src:?}");
    }
}

#[test]
fn deep_nesting_uses_the_frame_stack() {
    let depth = 200_000;
    let src = format!("{}x{}", "(".repeat(depth), ")".repeat(depth));
    let rd = read(&src);
    assert_eq!(rd.node_count(), depth + 1);
    let mut id = rd.first();
    for _ in 0..depth {
        assert_eq!(rd.kind(id), NodeKind::List);
        id = rd.node(id).data;
    }
    assert_eq!(rd.kind(id), NodeKind::Symbol);
}

#[test]
fn capacity_exhaustion_is_a_bounded_failure() {
    let mut rd = Reader::with_capacity(4);
    assert_eq!(
        rd.read(b"(a b c)"),
        Err(ReadError {
            code: ReadErrorCode::SourceTooLarge,
            offset: 0
        })
    );
    let src: String = (0..200).map(|k| format!("s{k} ")).collect();
    let mut rd = Reader::with_capacity(src.len());
    assert_eq!(
        rd.read(src.as_bytes()).map_err(|e| e.code),
        Err(ReadErrorCode::SymbolCapacity)
    );
}

#[test]
fn reading_is_allocation_free_after_setup() {
    let src = "(set-logic QF_UFLIA) (declare-fun |f| (Int) Int) \
               (assert (let ((?v_0 (f x))) (and (<= ?v_0 10) (= (f |x|) 123456789012345678901234)))) \
               (check-sat) (exit)";
    let mut rd = Reader::with_capacity(src.len());
    rd.read(src.as_bytes()).expect("warm-up read");
    let nodes = rd.node_count();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            rd.read(src.as_bytes()).expect("read");
        }
    });
    assert_eq!(rd.node_count(), nodes);
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "Reader::read must not allocate"
    );
}

/// Every node of `rd` as data, for comparing two reads.
fn all_nodes(rd: &Reader) -> Vec<(Node, NodeKind)> {
    (0..rd.node_count() as u32)
        .map(|id| (rd.node(id), rd.kind(id)))
        .collect()
}

#[test]
fn reading_in_parts_builds_the_nodes_of_one_read() {
    let src = "(declare-fun |f g| (Int) Int) ; (a comment\n\
               (assert (= (|f g| 1) 2)) (set-info :k \"a \"\"b\"\" (\") stray (check-sat)";
    let mut whole = Reader::with_capacity(src.len());
    whole.read(src.as_bytes()).expect("reads");
    // Parts that end after each command, as `CommandEnds` finds them.
    let mut ends = CommandEnds::default();
    let mut cuts: Vec<usize> = src
        .as_bytes()
        .chunks(1)
        .enumerate()
        .filter_map(|(at, byte)| ends.scan(byte).map(|end| at + end))
        .collect();
    cuts.push(src.len());
    let mut parts = Reader::with_capacity(0);
    let mut from = 0;
    for &cut in &cuts {
        parts.extend(&src.as_bytes()[..cut], from).expect("reads");
        from = cut;
    }
    assert_eq!(all_nodes(&parts), all_nodes(&whole));
    assert_eq!(parts.first(), whole.first());
    assert_eq!(parts.symbol_count(), whole.symbol_count());
}

#[test]
fn command_ends_follow_brackets_comments_names_and_strings() {
    let mut ends = CommandEnds::default();
    // The bracket in the comment, the name and the string opens nothing.
    assert_eq!(ends.scan(b"(a ; )\n |)| \"x\"\")\" b)"), Some(21));
    assert_eq!(ends.scan(b"(c"), None);
    assert_eq!(ends.scan(b" \"x"), None);
    assert_eq!(ends.scan(b"\")"), Some(2));
    // A top-level name ends at the byte after it.
    assert_eq!(ends.scan(b"name"), None);
    assert_eq!(ends.scan(b" "), Some(0));
    // A string at top level may go on with a doubled quote.
    assert_eq!(ends.scan(b"\"s\""), None);
    assert_eq!(ends.scan(b"\"t\" "), Some(3));
    // A `)` that closes nothing ends an item, for the reader to refuse.
    assert_eq!(ends.scan(b")"), Some(1));
}

/// SMT-LIB ends a comment at a line feed or at a carriage return.
#[test]
fn a_comment_ends_at_a_line_feed_or_a_carriage_return() {
    for end in ["\n", "\r", "\r\n"] {
        let src = format!("(a) ; (b) |{end}(c ;){end}d)");
        let mut rd = Reader::with_capacity(src.len());
        rd.read(src.as_bytes()).expect("reads");
        let names: Vec<&[u8]> = (0..rd.symbol_count() as u32)
            .map(|id| rd.symbol(src.as_bytes(), id))
            .collect();
        assert_eq!(names, [b"a", b"c", b"d"], "{src:?}");
        assert_eq!(
            CommandEnds::first(&src.as_bytes()[4..]),
            Some(src.len() - 4)
        );
        // In parts of one byte.
        let mut ends = CommandEnds::default();
        let found = src.bytes().enumerate();
        let found = found.filter(|&(_, b)| ends.scan(&[b]).is_some());
        let found: Vec<usize> = found.map(|(at, _)| at).collect();
        assert_eq!(found, [2, src.len() - 1], "{src:?}");
    }
}

#[test]
fn a_symbol_table_that_fills_grows_between_parts() {
    let src: String = (0..2000).map(|k| format!("s{k} ")).collect();
    let mut rd = Reader::with_capacity(0);
    let mut from = 0;
    for cut in (100..src.len()).step_by(500).chain([src.len()]) {
        // Each cut is after a space, so it ends outside every item.
        let cut = src[..cut].rfind(' ').map_or(0, |at| at + 1).max(from);
        rd.extend(&src.as_bytes()[..cut], from).expect("reads");
        from = cut;
    }
    assert_eq!(rd.symbol_count(), 2000);
    let mut whole = Reader::with_capacities(src.len(), src.len() / 2 + 1);
    whole.read(src.as_bytes()).expect("reads");
    assert_eq!(all_nodes(&rd), all_nodes(&whole));
}

#[test]
fn reading_a_part_is_allocation_free_once_the_pools_hold_it() {
    let src = "(declare-fun |f| (Int) Int) (assert (= (f x) 1)) (check-sat) ";
    let text = src.repeat(101);
    let mut rd = Reader::with_capacity(text.len());
    rd.extend(&text.as_bytes()[..src.len()], 0)
        .expect("warm-up read");
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for part in 1..101 {
            let (from, to) = (part * src.len(), (part + 1) * src.len());
            rd.extend(&text.as_bytes()[..to], from).expect("read");
        }
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "Reader::extend must not allocate once its pools hold the text"
    );
}
