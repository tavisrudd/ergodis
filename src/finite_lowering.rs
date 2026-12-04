//! Counterexample-guided synthesis of a finite summary transition table.
//!
//! Candidates have one output per summary/event pair. A failed square fixes that
//! cell; incompatible source representatives produce a checked impossibility
//! witness. The independent verifier checks every successful candidate anew.

use ergodis_verify::finite_lowering::{
    self as check, Certificate, CheckedSquare, Counterexample, Error, Model, Obstruction,
};

#[derive(Debug)]
pub enum Outcome {
    Square {
        certificate: Certificate,
        checked: CheckedSquare,
        refinements: Vec<Counterexample>,
    },
    Impossible {
        obstruction: Obstruction,
        refinements: Vec<Counterexample>,
    },
}

/// Complete for total deterministic tables on the supplied finite summary IDs.
/// At most one refinement per summary/event cell precedes success or obstruction.
pub fn synthesize(model: &Model) -> Result<Outcome, Error> {
    let cells = (model.summary_count() * model.event_count()) as usize;
    let mut candidate = vec![0; cells];
    let mut witnesses = vec![None; cells];
    let mut refinements = Vec::new();
    refinements
        .try_reserve_exact(cells)
        .map_err(|_| Error::Model)?;
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    loop {
        let Some(counterexample) = model.counterexample(&candidate)? else {
            let certificate = Certificate {
                schema: 1,
                model_id: model.id(),
                summary_steps: candidate,
            };
            let checked = check::verify(model, &certificate)?;
            return Ok(Outcome::Square {
                certificate,
                checked,
                refinements,
            });
        };
        let cell = (counterexample.summary * model.event_count() + counterexample.event) as usize;
        if let Some(left) = witnesses[cell] {
            let obstruction = Obstruction {
                schema: 1,
                model_id: model.id(),
                left,
                right: counterexample.source,
                event: counterexample.event,
            };
            check::verify_obstruction(model, &obstruction)?;
            return Ok(Outcome::Impossible {
                obstruction,
                refinements,
            });
        }
        witnesses[cell] = Some(counterexample.source);
        candidate[cell] = counterexample.expected;
        refinements.push(counterexample);
        // Each refinement occupies a previously unassigned cell.
        debug_assert!(refinements.len() <= cells);
    }
}

#[cfg(test)]
mod tests;
