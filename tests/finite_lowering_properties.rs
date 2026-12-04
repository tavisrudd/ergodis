//! Completeness of counterexample-guided lowering synthesis on generated models.
//!
//! `tests/finite_lowering.rs` in the root crate enumerates every three-source,
//! two-event, two-summary model exhaustively. This property carries the same
//! statement over a wider shape space — two to six sources, one to three events,
//! one to four summaries — against an oracle that enumerates every candidate
//! summary transition table by hand: `synthesize` must return `Square` exactly
//! when some table satisfies the square, and `Impossible` with an obstruction the
//! independent checker accepts whenever none does.

use ergodis::finite_lowering::{synthesize, Outcome};
use ergodis_verify::finite_lowering::{verify, verify_obstruction, Error, Model};
use proptest::prelude::*;

/// The generated pieces of one model, kept alongside the model so the oracle
/// does not have to read them back out of it.
#[derive(Clone, Debug)]
struct Shape {
    events: u32,
    summaries: u32,
    lowering: Vec<u32>,
    steps: Vec<u32>,
}

impl Shape {
    fn model(&self) -> Model {
        Model::new(
            self.events,
            self.summaries,
            self.lowering.clone(),
            self.steps.clone(),
        )
        .unwrap()
    }

    fn cells(&self) -> usize {
        (self.summaries * self.events) as usize
    }

    /// Does this candidate summary transition table close the square everywhere?
    fn satisfies(&self, table: &[u32]) -> bool {
        let events = self.events as usize;
        self.lowering.iter().enumerate().all(|(source, &summary)| {
            (0..events).all(|event| {
                let after = self.steps[source * events + event] as usize;
                table[summary as usize * events + event] == self.lowering[after]
            })
        })
    }

    /// Every candidate table, in odometer order over the summary alphabet.
    fn solutions(&self) -> Vec<Vec<u32>> {
        let cells = self.cells();
        let total = (self.summaries as u64).pow(cells as u32);
        let mut found = Vec::new();
        let mut table = vec![0u32; cells];
        for code in 0..total {
            let mut rest = code;
            for slot in table.iter_mut() {
                *slot = (rest % u64::from(self.summaries)) as u32;
                rest /= u64::from(self.summaries);
            }
            if self.satisfies(&table) {
                found.push(table.clone());
            }
        }
        found
    }
}

/// Event and summary counts whose candidate space stays enumerable: the largest
/// admitted pair is three events with three summaries, at 19,683 tables, and two
/// events with four summaries, at 65,536.
fn counts() -> impl Strategy<Value = (u32, u32)> {
    prop::sample::select(vec![
        (1, 1),
        (1, 2),
        (1, 3),
        (1, 4),
        (2, 1),
        (2, 2),
        (2, 3),
        (2, 4),
        (3, 1),
        (3, 2),
        (3, 3),
    ])
}

/// A model with a surjective lowering: random summary labels, then one summary
/// forced onto each of a random set of distinct sources.
fn shape() -> impl Strategy<Value = Shape> {
    counts().prop_flat_map(|(events, summaries)| {
        let least = (summaries as usize).max(2);
        (Just(events), Just(summaries), least..=6usize).prop_flat_map(
            |(events, summaries, sources)| {
                (
                    Just(events),
                    Just(summaries),
                    proptest::collection::vec(0u32..summaries, sources),
                    Just((0..sources).collect::<Vec<usize>>()).prop_shuffle(),
                    proptest::collection::vec(0u32..sources as u32, sources * events as usize),
                )
                    .prop_map(|(events, summaries, mut lowering, order, steps)| {
                        for (summary, &position) in
                            order.iter().take(summaries as usize).enumerate()
                        {
                            lowering[position] = summary as u32;
                        }
                        Shape {
                            events,
                            summaries,
                            lowering,
                            steps,
                        }
                    })
            },
        )
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// Synthesis succeeds exactly when the brute-force table search does, it
    /// returns the table the search found, and its failures carry an obstruction
    /// the checker independently accepts.
    #[test]
    fn lowering_synthesis_is_complete(shape in shape()) {
        let model = shape.model();
        let solutions = shape.solutions();
        match synthesize(&model).unwrap() {
            Outcome::Square { certificate, checked, refinements } => {
                prop_assert_eq!(solutions.len(), 1);
                prop_assert_eq!(&certificate.summary_steps, &solutions[0]);
                prop_assert_eq!(
                    checked.checked_cells(),
                    model.source_count() * model.event_count()
                );
                prop_assert!(refinements.len() <= shape.cells());
                verify(&model, &certificate).unwrap();
                // Any single changed cell is caught by the independent checker.
                for cell in 0..shape.cells() {
                    let mut forged = certificate.clone();
                    forged.summary_steps[cell] =
                        (forged.summary_steps[cell] + 1) % shape.summaries;
                    if forged.summary_steps != certificate.summary_steps {
                        prop_assert!(matches!(
                            verify(&model, &forged),
                            Err(Error::Mismatch(_))
                        ));
                    }
                }
            }
            Outcome::Impossible { obstruction, refinements } => {
                prop_assert!(solutions.is_empty());
                prop_assert!(refinements.len() <= shape.cells());
                verify_obstruction(&model, &obstruction).unwrap();
                let mut forged = obstruction.clone();
                forged.right = forged.left;
                prop_assert_eq!(
                    verify_obstruction(&model, &forged),
                    Err(Error::Obstruction)
                );
            }
        }
    }
}
