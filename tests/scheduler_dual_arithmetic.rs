//! Exact arithmetic boundaries for independently checked scheduler duals.

use ergodis::scheduler_bound::{
    verify_certificate, BoundChoice, BoundError, LagrangianDual, DUAL_DENOMINATOR,
    MAX_BOUND_DEMANDS, MAX_BOUND_RESOURCES,
};

const MASS_BOUND: i64 = (i64::MAX - MAX_BOUND_DEMANDS as i64 * DUAL_DENOMINATOR) / u32::MAX as i64;

#[test]
fn an_overflowing_capacity_bound_cannot_certify_a_false_optimum() {
    let families = vec![vec![vec![1_u32]]];
    let capacities = [2_u32];
    let feasible = [BoundChoice {
        demand: 0,
        option: 0,
    }];
    assert_eq!(
        verify_certificate(&capacities, &families, &[0], &feasible),
        Ok(1)
    );
    let outcome =
        std::panic::catch_unwind(|| verify_certificate(&capacities, &families, &[i64::MAX], &[]));
    eprintln!("oversized capacity certificate outcome: {outcome:?}");
    let refusal = outcome.expect("unsupported arithmetic must refuse without panicking");
    assert_eq!(
        refusal,
        Err(BoundError::ArithmeticRange),
        "a feasible demand cannot be certified as optimum zero"
    );
}

#[test]
fn an_overflowing_option_product_is_refused() {
    let families = vec![vec![vec![u32::MAX]]];
    let outcome =
        std::panic::catch_unwind(|| LagrangianDual::from_multipliers(&[i64::MAX], &families));
    let refusal = outcome.expect("unsupported option product must refuse without panicking");
    assert!(matches!(refusal, Err(BoundError::ArithmeticRange)));
}

#[test]
fn overflowing_option_partial_sums_are_refused() {
    let families = vec![vec![vec![1_u32, 1]]];
    let multipliers = [i64::MAX / 2 + 1; 2];
    let outcome =
        std::panic::catch_unwind(|| LagrangianDual::from_multipliers(&multipliers, &families));
    let refusal = outcome.expect("unsupported option sum must refuse without panicking");
    assert!(matches!(refusal, Err(BoundError::ArithmeticRange)));
}

#[test]
fn the_admitted_mass_boundary_covers_maximum_capacities_and_suffix_slack() {
    assert_eq!(MASS_BOUND, 1_i64 << 31);
    let families = vec![vec![vec![0_u32], vec![u32::MAX]]; MAX_BOUND_DEMANDS];
    let dual = LagrangianDual::from_multipliers(&[MASS_BOUND], &families).unwrap();
    let dot = i64::from(u32::MAX) * MASS_BOUND;
    let suffix = MAX_BOUND_DEMANDS as i64 * DUAL_DENOMINATOR;
    assert_eq!(dual.bound_numerator(&[u32::MAX], 0), dot + suffix);
    assert_eq!(dual.bound_numerator(&[u32::MAX], MAX_BOUND_DEMANDS), dot);
    assert_eq!(dual.bound_numerator(&[0], 0), suffix);
    assert_eq!(dual.bound_numerator(&[0], MAX_BOUND_DEMANDS), 0);
    let nonzero = vec![vec![vec![u32::MAX]]];
    let dual = LagrangianDual::from_multipliers(&[MASS_BOUND], &nonzero).unwrap();
    assert_eq!(dual.bound_numerator(&[u32::MAX], 0), dot);
}

#[test]
fn the_mass_limit_is_shared_across_resources() {
    let entry = MASS_BOUND / MAX_BOUND_RESOURCES as i64;
    let multipliers = vec![entry; MAX_BOUND_RESOURCES];
    let families = vec![vec![vec![u32::MAX; MAX_BOUND_RESOURCES]]];
    let dual = LagrangianDual::from_multipliers(&multipliers, &families).unwrap();
    assert_eq!(
        dual.bound_numerator(&[u32::MAX; MAX_BOUND_RESOURCES], 0),
        i64::from(u32::MAX) * MASS_BOUND
    );
    assert!(matches!(
        LagrangianDual::from_multipliers(&[MASS_BOUND / 2 + 1; 2], &[vec![vec![0_u32; 2]]]),
        Err(BoundError::ArithmeticRange)
    ));
}

#[test]
fn unsupported_mass_refuses_even_when_observed_loads_are_zero() {
    assert!(matches!(
        LagrangianDual::from_multipliers(&[MASS_BOUND + 1], &[vec![vec![0_u32]]]),
        Err(BoundError::ArithmeticRange)
    ));
    assert!(matches!(
        LagrangianDual::from_multipliers(&[i64::MAX, i64::MAX], &[vec![vec![0_u32; 2]]]),
        Err(BoundError::ArithmeticRange)
    ));
}

#[test]
fn malformed_widths_and_negative_multipliers_remain_refusals() {
    let families = vec![vec![vec![1_u32]]];
    assert!(matches!(
        LagrangianDual::from_multipliers(&[0, 0], &families),
        Err(BoundError::Malformed)
    ));
    assert_eq!(
        verify_certificate(&[1], &families, &[0, 0], &[]),
        Err(BoundError::MultiplierWidth)
    );
    assert!(matches!(
        LagrangianDual::from_multipliers(&[i64::MAX, -1], &[vec![vec![0_u32; 2]]]),
        Err(BoundError::NegativeMultiplier)
    ));
    assert!(matches!(
        LagrangianDual::from_multipliers(&[0], &[vec![]]),
        Err(BoundError::Malformed)
    ));
}

fn source_commitment(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    multipliers: &[i64],
) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update((capacities.len() as u32).to_le_bytes());
    for &capacity in capacities {
        hash.update(capacity.to_le_bytes());
    }
    hash.update((families.len() as u32).to_le_bytes());
    for options in families {
        hash.update((options.len() as u32).to_le_bytes());
        for option in options {
            hash.update((option.len() as u32).to_le_bytes());
            for &load in option {
                hash.update(load.to_le_bytes());
            }
        }
    }
    hash.update((multipliers.len() as u32).to_le_bytes());
    for &multiplier in multipliers {
        hash.update(multiplier.to_le_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn verification_record(result: Result<u32, BoundError>) -> serde_json::Value {
    match result {
        Ok(value) => serde_json::json!({"value":value}),
        Err(BoundError::BoundDoesNotClose { dual, primal }) => {
            serde_json::json!({"error":"BoundDoesNotClose","dual":dual,"primal":primal})
        }
        Err(error) => serde_json::json!({"error":format!("{error:?}")}),
    }
}

fn emit_numeric_case(
    name: &str,
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    multipliers: &[i64],
    assignment: &[BoundChoice],
) {
    let dual = LagrangianDual::from_multipliers(multipliers, families);
    let constructor_error = dual.as_ref().err().map(|error| format!("{error:?}"));
    let numerator = dual
        .as_ref()
        .ok()
        .map(|dual| dual.bound_numerator(capacities, 0));
    let bound = dual.as_ref().ok().map(|dual| dual.bound(capacities, 0));
    let choices: Vec<[u32; 2]> = assignment
        .iter()
        .map(|choice| [choice.demand, choice.option])
        .collect();
    let record = serde_json::json!({
        "schema":"scheduler-dual-exact-replay-v1", "case":name,
        "source_sha256":source_commitment(capacities, families, multipliers),
        "multipliers":multipliers, "assignment":choices,
        "constructor_error":constructor_error, "bound_numerator":numerator, "bound":bound,
        "verification":verification_record(verify_certificate(capacities, families, multipliers, assignment)),
    });
    println!("DUAL_REPLAY {record}");
}

#[test]
fn exact_numeric_bounds_and_ordinary_witnesses_emit_replay() {
    let one = [BoundChoice {
        demand: 0,
        option: 0,
    }];
    emit_numeric_case("zero_mass", &[2], &[vec![vec![1]]], &[0], &one);
    emit_numeric_case("half_denominator", &[2], &[vec![vec![1]]], &[2048], &one);
    let full_suffix = vec![vec![vec![0], vec![u32::MAX]]; MAX_BOUND_DEMANDS];
    emit_numeric_case("max_suffix", &[u32::MAX], &full_suffix, &[1_i64 << 31], &[]);
    emit_numeric_case(
        "max_subtraction",
        &[0],
        &[vec![vec![u32::MAX]]],
        &[1_i64 << 31],
        &[],
    );
    emit_numeric_case(
        "shared_width",
        &[u32::MAX; 64],
        &[vec![vec![u32::MAX; 64]]],
        &[1_i64 << 25; 64],
        &[],
    );
    emit_numeric_case(
        "overflow_mass",
        &[0],
        &[vec![vec![0]]],
        &[(1_i64 << 31) + 1],
        &[],
    );
    emit_numeric_case(
        "overflow_sum",
        &[0, 0],
        &[vec![vec![0, 0]]],
        &[(1_i64 << 30) + 1; 2],
        &[],
    );
    emit_numeric_case("max_i64", &[2], &[vec![vec![1]]], &[i64::MAX], &[]);
    emit_numeric_case(
        "negative_precedence",
        &[0, 0],
        &[vec![vec![0, 0]]],
        &[i64::MAX, -1],
        &[],
    );
    emit_numeric_case("width_mismatch", &[1], &[vec![vec![1]]], &[0, 0], &[]);

    let capacities = [5, 5];
    let families = vec![
        vec![vec![2, 1], vec![1, 3]],
        vec![vec![3, 3], vec![1, 1]],
        vec![vec![4, 4]],
    ];
    let answer = ergodis::scheduler_bound::solve_certified(&capacities, &families, 400).unwrap();
    let dual = LagrangianDual::from_multipliers(&answer.multipliers, &families).unwrap();
    let choices: Vec<[u32; 2]> = answer
        .assignment
        .iter()
        .map(|choice| [choice.demand, choice.option])
        .collect();
    let mut loads = [0_u64; 2];
    for choice in &answer.assignment {
        for (total, &load) in loads
            .iter_mut()
            .zip(&families[choice.demand as usize][choice.option as usize])
        {
            *total += u64::from(load);
        }
    }
    let record = serde_json::json!({
        "schema":"scheduler-dual-exact-replay-v1", "case":"ordinary",
        "source_sha256":source_commitment(&capacities, &families, &[]),
        "multipliers":answer.multipliers, "assignment":choices, "loads":loads,
        "repaired_count":answer.repaired_count(), "root_bound":answer.root_bound,
        "bound_numerator":dual.bound_numerator(&capacities, 0), "certified":answer.certified,
        "verification":verification_record(verify_certificate(&capacities, &families, &answer.multipliers, &answer.assignment)),
        "nodes":answer.nodes,
    });
    println!("DUAL_REPLAY {record}");
}
