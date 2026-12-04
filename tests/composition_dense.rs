#[path = "support/composition_dense.rs"]
mod cases;
#[test]
fn public_composition_results_replay_and_match_json() {
    assert_eq!(cases::run(), 4);
}
