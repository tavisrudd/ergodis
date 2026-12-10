//! Owned weighted selection inputs and their dense certificates.
use ergodis::allocation_surface::{ScoreRetention, ScoreSurface};
use ergodis::selection_dense::Payload;
use ergodis_certificate_codec::SliceSink;
use ergodis_contract::capacity_selection::Instance;

/// Owned flat arrays of one instance.
#[derive(Clone, Debug)]
pub struct Case {
    pub priority: u32,
    pub offsets: Vec<u32>,
    pub loads: Vec<u32>,
    pub scores: Vec<i64>,
}

impl Case {
    /// Families of `(load, scores)` options.
    pub fn new(priority: u32, families: &[&[(u32, &[i64])]]) -> Self {
        let mut case = Case {
            priority,
            offsets: vec![0],
            loads: vec![],
            scores: vec![],
        };
        for family in families {
            for &(load, score) in *family {
                case.loads.push(load);
                case.scores.extend_from_slice(score);
            }
            case.offsets.push(case.loads.len() as u32);
        }
        case
    }
    pub fn instance(&self) -> Instance<'_> {
        Instance::new(self.priority, &self.offsets, &self.loads, &self.scores).unwrap()
    }
    /// A built surface for budgets up to `maximum` that retains every layer.
    pub fn surface(&self, maximum: u32) -> ScoreSurface {
        let mut surface =
            ScoreSurface::new(&self.instance(), maximum, ScoreRetention::Certificate).unwrap();
        surface.build();
        surface
    }
    /// The dense certificate of `budget` from `surface`.
    pub fn artifact(&self, surface: &ScoreSurface, budget: u32) -> Vec<u8> {
        let mut buffer = vec![0; surface.shape().certificate_bytes];
        let payload = Payload::new(surface, &self.instance(), budget).unwrap();
        let (_, bytes) = SliceSink::new(&mut buffer).finish(&payload).unwrap();
        bytes.to_vec()
    }
}

/// The spec's first example: loads 3 and 4, 4, and 2, scored 5 and 6, 7, and 3.
pub fn example_one() -> Case {
    Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[3])]])
}

/// The spec's sixth example, with k = 2 and a zero load.
pub fn example_six() -> Case {
    Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]])
}
