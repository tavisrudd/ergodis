#[path = "support/subset_dense.rs"]
mod support;

#[test]
fn count_golden_and_exact_wide_projection() {
    support::count_golden_and_exact_wide_projection();
}

#[test]
fn count_results_replay_original_indices_and_negative_claims() {
    support::count_results_replay_original_indices_and_negative_claims();
}

#[test]
fn feasibility_methods_preserve_empty_witness_and_original_order() {
    support::feasibility_methods_preserve_empty_witness_and_original_order();
}

#[test]
fn refusals_preserve_no_answer_and_never_become_unsat() {
    support::refusals_preserve_no_answer_and_never_become_unsat();
}

#[test]
fn corruption_limits_and_source_binding_remain_strict() {
    support::corruption_limits_and_source_binding_remain_strict();
}

#[test]
fn frozen_forty_item_witness_replays_original_input() {
    support::frozen_forty_item_witness_replays_original_input();
}

#[test]
fn example_serde_record_round_trips_through_decoder_projection() {
    support::example_serde_record_round_trips_through_decoder_projection();
}

#[test]
fn feasibility_and_refusal_golden_payloads() {
    support::feasibility_and_refusal_golden_payloads();
}

#[test]
fn direct_refusal_and_feasibility_field_refusals() {
    support::direct_refusal_and_feasibility_field_refusals();
}
