//! Domain-independent compilation boundary for exact finite interfaces.
//!
//! An adapter enumerates typed internal states, their observable responses,
//! and every admissible one-hole context.  The resulting presentation can be
//! minimized by [`crate::observational::compile_observational`]. Consequently, two states
//! share a quotient class exactly when no well-typed word of supplied
//! contexts distinguishes their observations.

use crate::observational::{
    verify_compilation, CompiledObservation, FinitePresentation, GeneratorSpec, ObservationalError,
};
use crate::ordered_resource::{
    FiniteOrderedMonoid, OrderedResourceError, ParetoFront, ParetoObservationTable,
    ParetoResponseDictionary, WitnessedParetoFront,
};
use thiserror::Error;

/// A finite, typed, deterministic semantics exposed to contextual compilation.
///
/// State IDs are contiguous globally: the states of sort zero come first,
/// followed by the states of sort one, and so on. `transition` receives a
/// global state ID and must return a global state ID in the context's target
/// sort. Adapter methods are called only during cold compilation.
pub trait FiniteInterfaceAdapter {
    type Error;

    fn sort_count(&self) -> u32;
    fn sort_len(&self, sort: u32) -> Result<u32, Self::Error>;
    fn observation(&self, state: u32) -> Result<u32, Self::Error>;
    fn context_count(&self) -> u32;
    fn context_sorts(&self, context: u32) -> Result<(u32, u32), Self::Error>;
    fn transition(&self, context: u32, state: u32) -> Result<u32, Self::Error>;
}

/// Optional witness reconstruction for a finite-interface adapter.
pub trait FiniteInterfaceWitness: FiniteInterfaceAdapter {
    type Witness;

    fn lift_state(&self, state: u32) -> Result<Self::Witness, Self::Error>;
}

#[derive(Debug, Error)]
pub enum InterfaceCompileError<E> {
    #[error("finite-interface adapter failed: {0}")]
    Adapter(E),
    #[error(transparent)]
    Presentation(#[from] ObservationalError),
    #[error("a finite-interface count or offset exceeds compact storage")]
    Overflow,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ParetoInterfaceError {
    #[error(transparent)]
    Resource(#[from] OrderedResourceError),
    #[error(transparent)]
    Presentation(#[from] ObservationalError),
}

/// A finite presentation whose semantic observations are deduplicated Pareto
/// responses and whose concrete states retain witness fronts as a sidecar.
#[derive(Clone, Debug)]
pub struct WitnessedParetoPresentation {
    presentation: FinitePresentation,
    responses: ParetoResponseDictionary,
    state_fronts: Box<[WitnessedParetoFront]>,
}

/// Artifact-checked, allocation-free view for repeated witness lifting.
#[derive(Clone, Copy, Debug)]
pub struct VerifiedParetoWitnesses<'a> {
    state_fronts: &'a [WitnessedParetoFront],
    class_representatives: &'a [u32],
}

impl<'a> VerifiedParetoWitnesses<'a> {
    pub fn len(&self) -> usize {
        self.class_representatives.len()
    }

    pub fn is_empty(&self) -> bool {
        self.class_representatives.is_empty()
    }

    pub fn class_front(&self, class: u32) -> Option<&'a WitnessedParetoFront> {
        let representative = *self.class_representatives.get(class as usize)?;
        self.state_fronts.get(representative as usize)
    }
}

impl WitnessedParetoPresentation {
    pub fn presentation(&self) -> &FinitePresentation {
        &self.presentation
    }

    pub fn responses(&self) -> &ParetoResponseDictionary {
        &self.responses
    }

    pub fn state_front(&self, state: u32) -> Option<&WitnessedParetoFront> {
        self.state_fronts.get(state as usize)
    }

    pub fn class_witness_front(
        &self,
        compiled: &CompiledObservation,
        class: u32,
    ) -> Result<Option<&WitnessedParetoFront>, ObservationalError> {
        verify_compilation(&self.presentation, compiled)?;
        let Some(&representative) = compiled.class_representatives().get(class as usize) else {
            return Ok(None);
        };
        Ok(self.state_front(representative))
    }

    /// Verify once, then lift any number of quotient classes in constant time.
    pub fn verified_witnesses<'a>(
        &'a self,
        compiled: &'a CompiledObservation,
    ) -> Result<VerifiedParetoWitnesses<'a>, ObservationalError> {
        verify_compilation(&self.presentation, compiled)?;
        Ok(VerifiedParetoWitnesses {
            state_fronts: &self.state_fronts,
            class_representatives: compiled.class_representatives(),
        })
    }
}

/// Build a semantic Pareto presentation while keeping witness IDs out of its
/// observation key. Equal responses can therefore merge despite distinct
/// concrete plans.
pub fn present_witnessed_pareto_interface<M: FiniteOrderedMonoid>(
    monoid: &M,
    sort_lengths: impl IntoIterator<Item = u32>,
    state_fronts: impl IntoIterator<Item = WitnessedParetoFront>,
    contexts: impl IntoIterator<Item = GeneratorSpec>,
) -> Result<WitnessedParetoPresentation, ParetoInterfaceError> {
    let state_fronts: Vec<_> = state_fronts.into_iter().collect();
    let mut semantic_fronts = Vec::with_capacity(state_fronts.len());
    for front in &state_fronts {
        semantic_fronts.push(ParetoFront::new(monoid, front.resources())?);
    }
    let responses = ParetoObservationTable::new(semantic_fronts)?;
    let (observations, responses) = responses.into_parts();
    let presentation = FinitePresentation::new(sort_lengths, observations, contexts)?;
    Ok(WitnessedParetoPresentation {
        presentation,
        responses,
        state_fronts: state_fronts.into_boxed_slice(),
    })
}

/// Materialize a validated finite presentation with exactly-sized buffers.
pub fn present_finite_interface<A: FiniteInterfaceAdapter>(
    adapter: &A,
) -> Result<FinitePresentation, InterfaceCompileError<A::Error>> {
    let sort_count = adapter.sort_count();
    let mut sort_lengths = Vec::with_capacity(sort_count as usize);
    let mut state_count = 0_u32;
    for sort in 0..sort_count {
        let len = adapter
            .sort_len(sort)
            .map_err(InterfaceCompileError::Adapter)?;
        state_count = state_count
            .checked_add(len)
            .ok_or(InterfaceCompileError::Overflow)?;
        sort_lengths.push(len);
    }

    let mut observations = Vec::with_capacity(state_count as usize);
    for state in 0..state_count {
        observations.push(
            adapter
                .observation(state)
                .map_err(InterfaceCompileError::Adapter)?,
        );
    }

    let context_count = adapter.context_count();
    let mut contexts = Vec::with_capacity(context_count as usize);
    let mut sort_starts = Vec::with_capacity(sort_lengths.len());
    let mut start = 0_u32;
    for &len in &sort_lengths {
        sort_starts.push(start);
        start = start
            .checked_add(len)
            .ok_or(InterfaceCompileError::Overflow)?;
    }
    for context in 0..context_count {
        let (source_sort, target_sort) = adapter
            .context_sorts(context)
            .map_err(InterfaceCompileError::Adapter)?;
        let source_len = sort_lengths.get(source_sort as usize).copied().unwrap_or(0);
        let source_start = sort_starts.get(source_sort as usize).copied().unwrap_or(0);
        let mut transitions = Vec::with_capacity(source_len as usize);
        for local_state in 0..source_len {
            transitions.push(
                adapter
                    .transition(context, source_start + local_state)
                    .map_err(InterfaceCompileError::Adapter)?,
            );
        }
        contexts.push(GeneratorSpec {
            source_sort,
            target_sort,
            transitions: transitions.into_boxed_slice(),
        });
    }

    FinitePresentation::new(sort_lengths, observations, contexts).map_err(Into::into)
}

/// Reconstruct one concrete domain witness for every quotient class.
pub fn lift_class_witnesses<A: FiniteInterfaceWitness>(
    adapter: &A,
    compiled: &CompiledObservation,
) -> Result<Box<[A::Witness]>, InterfaceCompileError<A::Error>> {
    let mut witnesses = Vec::with_capacity(compiled.class_representatives().len());
    for &state in compiled.class_representatives() {
        witnesses.push(
            adapter
                .lift_state(state)
                .map_err(InterfaceCompileError::Adapter)?,
        );
    }
    Ok(witnesses.into_boxed_slice())
}

#[cfg(test)]
mod tests;
