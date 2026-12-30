use super::*;

#[test]
fn a_too_wide_clause_is_refused_in_words() {
    let source = format!("p cnf 1 1\n{}0\n", "1 ".repeat(1025));
    let error = parse(source.as_bytes(), coloring::MAX_BYTES).err().unwrap();
    assert_eq!(
        error.to_string(),
        "the structured recognizer exceeded a fixed-width limit"
    );
}
