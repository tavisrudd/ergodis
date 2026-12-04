#[path = "../../../../tests/support/dense.rs"]
mod dense;

#[path = "../support/mod.rs"]
mod support;

#[unsafe(no_mangle)]
pub extern "C" fn certificate_codec_fixture_suite() -> u32 {
    support::run()
}

#[path = "../../../../tests/support/scheduling_dense.rs"]
mod scheduling;

#[unsafe(no_mangle)]
pub extern "C" fn certificate_scheduler_fixture_suite() -> u32 {
    scheduling::run()
}

#[path = "../../../../tests/support/subset_dense.rs"]
mod subset;
#[unsafe(no_mangle)]
pub extern "C" fn certificate_subset_fixture_suite() -> u32 { subset::run() }

#[path = "../../../../tests/support/scheduler_cardinality.rs"]
mod scheduler_cardinality;

#[unsafe(no_mangle)]
pub extern "C" fn certificate_scheduler_cardinality_suite() -> u32 {
    scheduler_cardinality::run()
}


#[path = "../../../../tests/support/scheduler_dominance_dense.rs"]
mod scheduler_dominance;

#[unsafe(no_mangle)]
pub extern "C" fn certificate_dominance_source_suite() -> u32 {
    scheduler_dominance::run()
}

#[path = "../../../../tests/support/composition_dense.rs"]
mod composition;
#[unsafe(no_mangle)]
pub extern "C" fn certificate_composition_fixture_suite() -> u32 { composition::run() }
