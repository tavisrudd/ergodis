#[path = "support/scheduling_dense.rs"]
mod support;

#[test]
fn root_golden_payload_and_wide_json_projection() {
    support::root_golden_payload_and_wide_json_projection();
}

#[test]
fn root_actual_certified_and_uncertified_results_preserve_every_result_field() {
    support::root_actual_certified_and_uncertified_results_preserve_every_result_field();
}

#[test]
fn root_refuses_corrupt_framing_counts_prices_status_and_assignment() {
    support::root_refuses_corrupt_framing_counts_prices_status_and_assignment();
}

#[test]
fn root_source_binding_includes_order_dimensions_counts_and_loads() {
    support::root_source_binding_includes_order_dimensions_counts_and_loads();
}

#[test]
fn partition_golden_payload_and_full_original_assignment() {
    support::partition_golden_payload_and_full_original_assignment();
}

#[test]
fn partition_frozen_trees_preserve_every_record_price_and_choice() {
    support::partition_frozen_trees_preserve_every_record_price_and_choice();
}

#[test]
fn partition_exhaustion_is_explicit_and_resource_refusals_remain_errors() {
    support::partition_exhaustion_is_explicit_and_resource_refusals_remain_errors();
}

#[test]
fn partition_refuses_corrupt_counts_tree_links_reserved_bytes_and_prices() {
    support::partition_refuses_corrupt_counts_tree_links_reserved_bytes_and_prices();
}

#[test]
fn partition_false_but_well_framed_prices_and_assignment_fail_existing_checker() {
    support::partition_false_but_well_framed_prices_and_assignment_fail_existing_checker();
}
