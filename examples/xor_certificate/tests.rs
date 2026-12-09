use super::*;

fn parse(options: &[&str]) -> anyhow::Result<Options> {
    Options::parse(&options.iter().map(|o| o.to_string()).collect::<Vec<_>>())
}

#[test]
fn input_loading_moves_the_clock_start_before_the_file_read() {
    let options = parse(&["--include-input-loading"]).unwrap();
    assert!(options.include_input_loading && options.clock_enabled);
    assert!(!options.proof_free && !options.algebra);
    assert_eq!(clock_start(true), "before CNF file read");
    assert_eq!(clock_start(false), "CNF bytes in memory");
    assert!(!parse(&[]).unwrap().include_input_loading);
}

#[test]
fn input_loading_combines_with_other_clocked_options() {
    let options = parse(&["--proof-free", "--include-input-loading", "--algebra"]).unwrap();
    assert!(options.proof_free && options.algebra && options.include_input_loading);
}

#[test]
fn input_loading_needs_the_clock_and_appears_once() {
    assert!(parse(&["--include-input-loading", "--no-clock"]).is_err());
    assert!(parse(&["--include-input-loading", "--include-input-loading"]).is_err());
    assert!(parse(&["--include-input"]).is_err());
}
