//! Differential agreement between the phasor moment kernels and the
//! standalone Python oracle in `python/phasor_moments_oracle.py`.
//!
//! Regenerate or verify the fixture with
//! `python3 -I python/phasor_moments_oracle.py [--check]`.

use ergodis::phasor_moments::{phasor_inverse, PhasorWalk};
use num_bigint::{BigInt, BigUint};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    schema: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    steps: Vec<String>,
    order: usize,
    moments: Vec<String>,
    reduced: Vec<[String; 2]>,
    loss: Vec<String>,
    loss_scale: String,
    loss_value: String,
    loss_denominator: String,
    gradient: Vec<String>,
    gradient_denominator: String,
    projected_gradient: Vec<String>,
    projected_denominator: String,
    #[serde(default)]
    polynomial: Option<Vec<String>>,
}

fn unsigned(values: &[String]) -> Vec<BigUint> {
    values.iter().map(|v| v.parse().unwrap()).collect()
}

fn signed(values: &[String]) -> Vec<BigInt> {
    values.iter().map(|v| v.parse().unwrap()).collect()
}

#[test]
fn phasor_moments_match_the_python_oracle() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/phasor_moment_cases.json")).unwrap();
    assert_eq!(fixture.schema, "phasor-moment-cases-v2");
    for case in &fixture.cases {
        let name = &case.name;
        let steps: Vec<u64> = case.steps.iter().map(|v| v.parse().unwrap()).collect();
        let mut walk = PhasorWalk::new(&steps, case.order).unwrap();
        let prefix = walk.moments();
        assert_eq!(
            prefix.moments(),
            unsigned(&case.moments).as_slice(),
            "{name}"
        );
        let reduced: Vec<(BigUint, BigUint)> = case
            .reduced
            .iter()
            .map(|[n, d]| (n.parse().unwrap(), d.parse().unwrap()))
            .collect();
        assert_eq!(prefix.reduced(), reduced, "{name}");
        let scale: BigUint = case.loss_scale.parse().unwrap();
        let gradient = walk.loss_gradient(&signed(&case.loss), &scale).unwrap();
        let value: BigInt = case.loss_value.parse().unwrap();
        assert_eq!(*gradient.loss(), value, "{name}");
        assert_eq!(
            gradient.loss_denominator().to_string(),
            case.loss_denominator,
            "{name}"
        );
        assert_eq!(
            gradient.fixed_total(),
            signed(&case.gradient).as_slice(),
            "{name}"
        );
        assert_eq!(
            gradient.fixed_total_denominator().to_string(),
            case.gradient_denominator,
            "{name}"
        );
        assert_eq!(
            gradient.projected(),
            signed(&case.projected_gradient).as_slice(),
            "{name}"
        );
        assert_eq!(
            gradient.projected_denominator().to_string(),
            case.projected_denominator,
            "{name}"
        );
        if let Some(polynomial) = &case.polynomial {
            let recovered = phasor_inverse(prefix.total(), steps.len(), prefix.moments()).unwrap();
            assert_eq!(recovered.coefficients(), signed(polynomial), "{name}");
        }
    }
}
