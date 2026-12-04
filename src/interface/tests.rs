use super::*;
use crate::observational::{compile_observational, verify_compilation};
use crate::ordered_resource::{CappedAdditiveMonoid, ParetoWitness};
use std::convert::Infallible;

#[derive(Debug, Error, PartialEq, Eq)]
#[error("adapter sentinel")]
struct AdapterSentinel;

struct TypedAdapter;

impl FiniteInterfaceAdapter for TypedAdapter {
    type Error = Infallible;

    fn sort_count(&self) -> u32 {
        2
    }

    fn sort_len(&self, _sort: u32) -> Result<u32, Self::Error> {
        Ok(2)
    }

    fn observation(&self, state: u32) -> Result<u32, Self::Error> {
        Ok(u32::from(state == 3))
    }

    fn context_count(&self) -> u32 {
        2
    }

    fn context_sorts(&self, context: u32) -> Result<(u32, u32), Self::Error> {
        Ok(if context == 0 { (0, 1) } else { (1, 1) })
    }

    fn transition(&self, context: u32, state: u32) -> Result<u32, Self::Error> {
        Ok(match (context, state) {
            (0, 0) => 2,
            (0, 1) => 3,
            (1, 2) => 3,
            (1, 3) => 3,
            _ => unreachable!(),
        })
    }
}

impl FiniteInterfaceWitness for TypedAdapter {
    type Witness = u32;

    fn lift_state(&self, state: u32) -> Result<Self::Witness, Self::Error> {
        Ok(10 + state)
    }
}

#[test]
fn adapter_compiles_typed_contexts_and_lifts_representatives() {
    let presentation = present_finite_interface(&TypedAdapter).unwrap();
    let compiled = compile_observational(&presentation).unwrap();
    verify_compilation(&presentation, &compiled).unwrap();

    assert_ne!(compiled.state_classes()[0], compiled.state_classes()[1]);
    assert_ne!(compiled.state_classes()[2], compiled.state_classes()[3]);
    let witnesses = lift_class_witnesses(&TypedAdapter, &compiled).unwrap();
    assert_eq!(witnesses.len(), compiled.class_representatives().len());
    for (&witness, &representative) in witnesses.iter().zip(compiled.class_representatives()) {
        assert_eq!(witness, representative + 10);
    }
}

struct InvalidTargetAdapter;

impl FiniteInterfaceAdapter for InvalidTargetAdapter {
    type Error = AdapterSentinel;

    fn sort_count(&self) -> u32 {
        1
    }

    fn sort_len(&self, _sort: u32) -> Result<u32, Self::Error> {
        Ok(1)
    }

    fn observation(&self, _state: u32) -> Result<u32, Self::Error> {
        Ok(0)
    }

    fn context_count(&self) -> u32 {
        1
    }

    fn context_sorts(&self, _context: u32) -> Result<(u32, u32), Self::Error> {
        Ok((0, 0))
    }

    fn transition(&self, _context: u32, _state: u32) -> Result<u32, Self::Error> {
        Ok(1)
    }
}

#[test]
fn adapter_boundary_rejects_transitions_outside_the_target_sort() {
    assert!(matches!(
        present_finite_interface(&InvalidTargetAdapter),
        Err(InterfaceCompileError::Presentation(
            ObservationalError::TransitionTarget {
                generator: 0,
                transition: 0
            }
        ))
    ));
}

#[test]
fn pareto_semantics_merge_states_but_preserve_representative_witnesses() {
    let monoid = CappedAdditiveMonoid::new([2, 2]).unwrap();
    let resource = monoid.encode(&[1, 1]).unwrap();
    let first = WitnessedParetoFront::new(
        &monoid,
        [ParetoWitness {
            resource,
            witness: 10,
        }],
    )
    .unwrap();
    let second = WitnessedParetoFront::new(
        &monoid,
        [ParetoWitness {
            resource,
            witness: 20,
        }],
    )
    .unwrap();
    let interface = present_witnessed_pareto_interface(&monoid, [2], [first, second], []).unwrap();
    let compiled = compile_observational(interface.presentation()).unwrap();

    assert_eq!(compiled.class_representatives(), &[0]);
    assert_eq!(interface.responses().fronts().len(), 1);
    assert_eq!(
        interface
            .class_witness_front(&compiled, 0)
            .unwrap()
            .unwrap()
            .entries()[0],
        ParetoWitness {
            resource,
            witness: 10
        }
    );
    let verified = interface.verified_witnesses(&compiled).unwrap();
    assert_eq!(verified.len(), 1);
    assert_eq!(verified.class_front(0).unwrap().entries()[0].witness, 10);

    let foreign = FinitePresentation::new([2], [0, 1], []).unwrap();
    let foreign = compile_observational(&foreign).unwrap();
    assert!(interface.class_witness_front(&foreign, 0).is_err());
}
