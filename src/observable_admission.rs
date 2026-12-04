//! Cold admission of additional finite observables on a compiled quotient.
//!
//! This preserves the supplied presentation's contexts; it does not validate
//! domain lowering, probability semantics, or an observation protocol.

use crate::observational::{
    verify_compilation, CompiledObservation, FinitePresentation, ObservationalError,
};

/// A source-bound quotient checked by the existing core compilation verifier.
///
/// Validation follows the artifact's certificate policy and can include
/// recompilation. It is performed once, before admitting additional readouts.
/// This is not a receipt from the standalone verification crate.
#[derive(Debug)]
pub struct ValidatedQuotient<'a> {
    presentation: &'a FinitePresentation,
    compiled: &'a CompiledObservation,
}

/// Why a finite observable cannot be read from this quotient.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionError {
    #[error("expected {expected} concrete observations, received {actual}")]
    ObservationCount { expected: usize, actual: usize },
    #[error("states {left} and {right} in class {class} have different observations")]
    DistinguishingStates {
        class: u32,
        left: u32,
        right: u32,
        left_value: u32,
        right_value: u32,
    },
}

/// An admitted readout with unchanged quotient transitions.
///
/// Owns one symbol per class, so later edits to the input table cannot change
/// the admitted meaning. Instances can only be constructed through admission.
#[derive(Debug)]
pub struct AdmittedObservable<'a> {
    compiled: &'a CompiledObservation,
    outputs: Box<[u32]>,
}

impl<'a> ValidatedQuotient<'a> {
    pub fn new(
        presentation: &'a FinitePresentation,
        compiled: &'a CompiledObservation,
    ) -> Result<Self, ObservationalError> {
        verify_compilation(presentation, compiled)?;
        Ok(Self {
            presentation,
            compiled,
        })
    }

    /// Admit a total symbol-valued observable indexed by concrete state.
    ///
    /// Checks every state against its class representative. After initial
    /// compilation validation, admission takes linear time in the supplied
    /// state count and allocates one output per class only on success.
    pub fn admit(&self, observations: &[u32]) -> Result<AdmittedObservable<'a>, AdmissionError> {
        let expected = self.presentation.state_count();
        if observations.len() != expected {
            return Err(AdmissionError::ObservationCount {
                expected,
                actual: observations.len(),
            });
        }
        let representatives = self.compiled.class_representatives();
        for (state, &class) in self.compiled.state_classes().iter().enumerate() {
            let representative = representatives[class as usize];
            let left_value = observations[representative as usize];
            let right_value = observations[state];
            if left_value != right_value {
                return Err(AdmissionError::DistinguishingStates {
                    class,
                    left: representative,
                    right: state as u32,
                    left_value,
                    right_value,
                });
            }
        }
        let outputs = representatives
            .iter()
            .map(|&state| observations[state as usize])
            .collect();
        Ok(AdmittedObservable {
            compiled: self.compiled,
            outputs,
        })
    }
}

impl AdmittedObservable<'_> {
    pub fn output(&self, class: u32) -> Option<u32> {
        self.outputs.get(class as usize).copied()
    }

    pub fn transition(&self, generator: u32, class: u32) -> Option<u32> {
        self.compiled.transition(generator, class)
    }
}
