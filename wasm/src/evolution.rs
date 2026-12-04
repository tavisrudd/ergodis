//! Bounded cold parameter proposal over the shared ranked evolution driver.
//! Scores are supplied observations, never mathematical admission.
use ergodis::theorem_search::{
    drive_ranked_evolution_streaming, EvolutionConfig, RankedCandidateTrial, RankedEvolutionDriver,
};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::BTreeMap, convert::Infallible};
type Point = [u16; 8];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    point: Vec<u16>,
    score: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    bounds: Vec<u16>,
    observations: Vec<Observation>,
    beam: usize,
}
#[derive(Serialize)]
struct Response {
    proposals: Vec<Vec<u16>>,
    trials: usize,
}
struct Driver {
    bounds: Vec<u16>,
    scores: BTreeMap<Point, i64>,
}
impl RankedEvolutionDriver<Point, i64> for Driver {
    type Error = Infallible;
    fn evaluate(&mut self, _generation: u32, candidate: &Point) -> Result<i64, Self::Error> {
        Ok(*self.scores.get(candidate).unwrap_or(&i64::MIN))
    }
    fn compare_scores(&self, left: &i64, right: &i64) -> Ordering {
        left.cmp(right)
    }
    fn admitted(&self, _score: &i64) -> bool {
        false
    }
    fn select_parents(
        &mut self,
        _generation: u32,
        trials: &mut [RankedCandidateTrial<Point, i64>],
        beam: usize,
        output: &mut Vec<Point>,
    ) -> Result<(), Self::Error> {
        trials.sort_unstable_by(|a, b| b.score.cmp(&a.score).then(a.candidate.cmp(&b.candidate)));
        output.extend(trials.iter().take(beam).map(|t| t.candidate));
        Ok(())
    }
    fn mutate(
        &mut self,
        _generation: u32,
        parent: &Point,
        output: &mut Vec<Point>,
    ) -> Result<(), Self::Error> {
        for (axis, &bound) in self.bounds.iter().enumerate() {
            if parent[axis] > 0 {
                let mut child = *parent;
                child[axis] -= 1;
                output.push(child);
            }
            if parent[axis] < bound {
                let mut child = *parent;
                child[axis] += 1;
                output.push(child);
            }
        }
        Ok(())
    }
}
pub fn propose(input: &str) -> Result<String, String> {
    if input.len() > 65536 {
        return Err("proposal request exceeds 64 KiB".into());
    }
    let request: Request = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let response = propose_request(request)?;
    serde_json::to_string(&response).map_err(|e| e.to_string())
}

pub fn propose_dense(
    bounds: &[u16],
    points: &[u16],
    scores: &[f64],
    beam: usize,
) -> Result<Vec<u16>, String> {
    let dimensions = bounds.len();
    if dimensions == 0
        || dimensions > 8
        || scores.is_empty()
        || scores.len() > 128
        || points.len() != scores.len() * dimensions
        || scores
            .iter()
            .any(|s| !s.is_finite() || s.fract() != 0.0 || s.abs() > 9_007_199_254_740_991.0)
    {
        return Err("invalid dense observations".into());
    }
    let request = Request {
        bounds: bounds.to_vec(),
        observations: points
            .chunks_exact(dimensions)
            .zip(scores)
            .map(|(point, score)| Observation {
                point: point.to_vec(),
                score: *score as i64,
            })
            .collect(),
        beam,
    };
    Ok(propose_request(request)?
        .proposals
        .into_iter()
        .flatten()
        .collect())
}

fn propose_request(request: Request) -> Result<Response, String> {
    let dimensions = request.bounds.len();
    if dimensions == 0
        || dimensions > 8
        || request.observations.is_empty()
        || request.observations.len() > 128
        || request.beam == 0
        || request.beam > 16
    {
        return Err("invalid proposal bounds".into());
    }
    let mut driver = Driver {
        bounds: request.bounds,
        scores: BTreeMap::new(),
    };
    for observed in request.observations {
        if observed.point.len() != dimensions
            || observed
                .point
                .iter()
                .zip(&driver.bounds)
                .any(|(x, b)| x > b)
            || observed.score.unsigned_abs() > 9_007_199_254_740_991
        {
            return Err("invalid observed point or score".into());
        }
        let mut point = [0; 8];
        point[..dimensions].copy_from_slice(&observed.point);
        if driver.scores.insert(point, observed.score).is_some() {
            return Err("duplicate observation".into());
        }
    }
    let seeds = driver.scores.keys().copied().collect::<Vec<_>>();
    let mut proposals = Vec::new();
    let summary = drive_ranked_evolution_streaming(
        seeds,
        EvolutionConfig {
            generations: 2,
            beam_width: request.beam,
            max_candidates: 512,
        },
        &mut driver,
        |trial| {
            if trial.generation == 1 {
                proposals.push(trial.candidate[..dimensions].to_vec());
            }
            Ok::<(), Infallible>(())
        },
    )
    .map_err(|e| format!("proposal failed: {e:?}"))?;
    Ok(Response {
        proposals,
        trials: summary.trials,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dense_proposals_match_json_and_reject_malformed_extents() {
        assert_eq!(
            propose_dense(&[3, 3], &[1, 1, 3, 3], &[10.0, 1.0], 1).unwrap(),
            vec![0, 1, 1, 0, 1, 2, 2, 1]
        );
        for (points, scores) in [
            (vec![1], vec![1.0]),
            (vec![1, 1], vec![f64::NAN]),
            (vec![1, 1], vec![0.5]),
            (vec![1, 1, 1, 1], vec![1.0, 2.0]),
        ] {
            assert!(propose_dense(&[3, 3], &points, &scores, 1).is_err());
        }
    }
    #[test]
    fn shared_driver_ranks_and_mutates() {
        let output:serde_json::Value=serde_json::from_str(&propose(r#"{"bounds":[3,3],"observations":[{"point":[1,1],"score":10},{"point":[3,3],"score":1}],"beam":1}"#).unwrap()).unwrap();
        assert_eq!(
            output["proposals"],
            serde_json::json!([[0, 1], [1, 0], [1, 2], [2, 1]])
        );
        assert_eq!(output["trials"], 6);
    }
    #[test]
    fn rejects_bad_coordinates_and_duplicate_scores() {
        for input in [
            r#"{"bounds":[1],"observations":[{"point":[2],"score":0}],"beam":1}"#,
            r#"{"bounds":[1],"observations":[{"point":[1],"score":0},{"point":[1],"score":1}],"beam":1}"#,
        ] {
            assert!(propose(input).is_err());
        }
    }
}
