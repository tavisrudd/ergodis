use super::*;
use crate::allocation_surface::AllocationSource;
use ergodis_certificate_codec::SliceSink;
use ergodis_contract::capacity_selection::{Certificate, Error, VERSION};
use ergodis_test_alloc::stop_after;
use ergodis_verify::capacity_selection::check;
use std::cmp::Reverse;

const HALF: i64 = i64::MAX / 2 + 1;
const RETENTIONS: [ScoreRetention; 2] = [ScoreRetention::Witness, ScoreRetention::Certificate];

/// Owned flat arrays of one instance.
#[derive(Clone, Debug)]
struct Case {
    priority: u32,
    offsets: Vec<u32>,
    loads: Vec<u32>,
    scores: Vec<i64>,
}

impl Case {
    /// Families of `(load, scores)` options.
    fn new(priority: u32, families: &[&[(u32, &[i64])]]) -> Self {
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
    /// Single-option families of `(load, scores)`.
    fn singles(priority: u32, options: &[(u32, &[i64])]) -> Self {
        let families: Vec<[(u32, &[i64]); 1]> = options.iter().map(|&o| [o]).collect();
        let families: Vec<&[(u32, &[i64])]> = families.iter().map(|f| &f[..]).collect();
        Self::new(priority, &families)
    }
    fn instance(&self) -> Instance<'_> {
        Instance::new(self.priority, &self.offsets, &self.loads, &self.scores).unwrap()
    }
    fn families(&self) -> usize {
        self.offsets.len() - 1
    }
    /// Append one option to family `family`.
    fn with_option(&self, family: usize, load: u32, score: &[i64]) -> Self {
        let mut case = self.clone();
        let at = case.offsets[family + 1] as usize;
        case.loads.insert(at, load);
        let k = case.priority as usize;
        case.scores.splice(at * k..at * k, score.iter().copied());
        for offset in &mut case.offsets[family + 1..] {
            *offset += 1;
        }
        case
    }
    fn shape(&self, maximum: u32, retention: ScoreRetention) -> Result<SurfaceShape, SurfaceError> {
        score_shape(&self.instance(), maximum, retention)
    }
}

type Answer = (Vec<i64>, u32, Vec<u32>);
/// An extended value and the choice vector attaining it.
type Best = Option<((Vec<i64>, Reverse<u64>), Vec<u32>)>;

fn answer(surface: &ScoreSurface, budget: u32, k: usize, n: usize) -> Answer {
    let mut score = vec![0; k];
    let mut witness = vec![0; n];
    let load = surface.query(budget, &mut score, &mut witness).unwrap();
    (score, load, witness)
}

/// Built surfaces of both retentions, checked to agree on every budget and on
/// their counters.
fn solve_all(case: &Case, maximum: u32) -> Vec<Answer> {
    let (k, n) = (case.priority as usize, case.families());
    let mut runs = vec![];
    for retention in RETENTIONS {
        let mut surface = ScoreSurface::new(&case.instance(), maximum, retention).unwrap();
        surface.build();
        assert_eq!(surface.transitions(), surface.shape().updates);
        assert_eq!(surface.completed_jobs(), n);
        let answers: Vec<Answer> = (0..=maximum).map(|b| answer(&surface, b, k, n)).collect();
        runs.push((answers, surface.transitions()));
    }
    assert_eq!(runs[0], runs[1]);
    runs.swap_remove(0).0
}

/// Lexicographically first choice vector of greatest (scores, -load) within
/// each budget `0..=maximum`, by enumeration.
fn enumerate(case: &Case, maximum: u32) -> Vec<Answer> {
    let (k, n) = (case.priority as usize, case.families());
    let sizes: Vec<usize> = case
        .offsets
        .windows(2)
        .map(|w| (w[1] - w[0]) as usize + 1)
        .collect();
    let mut best: Vec<Best> = vec![None; maximum as usize + 1];
    for code in 0..sizes.iter().product() {
        let (mut rest, mut score, mut load) = (code, vec![0i64; k], 0u64);
        let mut witness = vec![NO_OPTION; n];
        for j in (0..n).rev() {
            let digit = rest % sizes[j];
            rest /= sizes[j];
            if digit > 0 {
                let o = case.offsets[j] as usize + digit - 1;
                load += u64::from(case.loads[o]);
                for (s, add) in score.iter_mut().zip(&case.scores[o * k..(o + 1) * k]) {
                    *s += add;
                }
                witness[j] = digit as u32 - 1;
            }
        }
        let key = (score, Reverse(load));
        for slot in best
            .iter_mut()
            .skip(load.min(u64::from(maximum) + 1) as usize)
        {
            if slot.as_ref().is_none_or(|(b, _)| key > *b) {
                *slot = Some((key.clone(), witness.clone()));
            }
        }
    }
    best.into_iter()
        .map(|b| {
            let ((score, Reverse(load)), witness) = b.unwrap();
            (score, load as u32, witness)
        })
        .collect()
}

const NONE: u32 = NO_OPTION;

#[test]
fn hand_examples() {
    let one = Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[3])]]);
    let expected: [(i64, u32, [u32; 3]); 8] = [
        (0, 0, [NONE, NONE, NONE]),
        (0, 0, [NONE, NONE, NONE]),
        (3, 2, [NONE, NONE, 0]),
        (5, 3, [0, NONE, NONE]),
        (7, 4, [NONE, 0, NONE]),
        (8, 5, [0, NONE, 0]),
        (10, 6, [NONE, 0, 0]),
        (12, 7, [0, 0, NONE]),
    ];
    let answers = solve_all(&one, 7);
    for (got, (score, load, witness)) in answers.iter().zip(expected) {
        assert_eq!(*got, (vec![score], load, witness.to_vec()));
    }
    let examples: [(Case, u32, Answer); 5] = [
        (
            Case::singles(2, &[(4, &[1, 4]), (4, &[1, 4]), (6, &[1, 6]), (7, &[1, 7])]),
            10,
            (vec![2, 10], 10, vec![NONE, 0, 0, NONE]),
        ),
        (
            Case::singles(2, &[(9, &[1, 9]), (3, &[1, 3]), (3, &[1, 3])]),
            10,
            (vec![2, 6], 6, vec![NONE, 0, 0]),
        ),
        (
            Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]),
            20,
            (vec![13], 15, vec![NONE, NONE, 0]),
        ),
        (
            Case::new(1, &[&[(0, &[-1]), (0, &[0])], &[], &[(5, &[2])]]),
            4,
            (vec![0], 0, vec![NONE, NONE, NONE]),
        ),
        (
            Case::new(2, &[&[(2, &[3, -4]), (2, &[3, 1])], &[(0, &[0, 2])]]),
            2,
            (vec![3, 3], 2, vec![1, 0]),
        ),
    ];
    for (case, budget, expected) in examples {
        assert_eq!(solve_all(&case, budget)[budget as usize], expected);
        assert_eq!(enumerate(&case, budget)[budget as usize], expected);
    }
    // Example 4's budget is not a multiple of the divisor 3.
    let surface = ScoreSurface::new(
        &Case::singles(1, &[(6, &[5]), (9, &[8]), (15, &[13])]).instance(),
        20,
        ScoreRetention::Witness,
    )
    .unwrap();
    assert_eq!((surface.divisor, surface.top), (3, 6));
}

#[test]
fn divisor_covers_dominated_options() {
    // The load 6 option is dominated, yet the divisor must divide it.
    let case = Case::new(1, &[&[(4, &[5]), (6, &[1])], &[(8, &[2])]]);
    let surface = ScoreSurface::new(&case.instance(), 20, ScoreRetention::Witness).unwrap();
    assert_eq!(surface.divisor, 2);
    assert_eq!(surface.options.len(), 2);
    assert_eq!(solve_all(&case, 20), enumerate(&case, 20));
}

#[test]
fn ties_prefer_earlier_choices() {
    // A later option and a later family attain the optimum too.
    let case = Case::new(1, &[&[(2, &[3]), (2, &[3]), (1, &[3])], &[(1, &[3])]]);
    let answers = solve_all(&case, 2);
    assert_eq!(answers[1], (vec![3], 1, vec![NONE, 0]));
    assert_eq!(answers[2], (vec![6], 2, vec![2, 0]));
    let case = Case::singles(1, &[(1, &[4]), (1, &[4])]);
    assert_eq!(solve_all(&case, 1)[1], (vec![4], 1, vec![NONE, 0]));
}

/// Up to 8 families of up to 3 options, k from 1 to 3, mixed-sign scores,
/// zero loads and empty families; loads share a factor on odd trials.
fn random_case(trial: u32, random: &mut impl FnMut(u32) -> u32) -> Case {
    let k = 1 + trial % 3;
    let mut case = Case::new(k, &[]);
    for _ in 0..random(9) {
        for _ in 0..random(4) {
            case.loads.push(random(6) * (1 + trial % 2));
            case.scores.extend((0..k).map(|_| i64::from(random(9)) - 3));
        }
        case.offsets.push(case.loads.len() as u32);
    }
    case
}

#[test]
fn random_instances_match_enumeration() {
    let mut state = 0x9e37_79b9_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    for trial in 0..160 {
        let case = random_case(trial, &mut random);
        let (k, n) = (case.priority, case.families());
        let maximum = random(14);
        let answers = solve_all(&case, maximum);
        assert_eq!(answers, enumerate(&case, maximum), "trial {trial}");
        for pair in answers.windows(2) {
            assert!((&pair[0].0, Reverse(pair[0].1)) <= (&pair[1].0, Reverse(pair[1].1)));
        }
        // Scaling every load and the budget leaves score and witness unchanged.
        let mut scaled = case.clone();
        scaled.loads.iter_mut().for_each(|l| *l *= 3);
        let mut surface =
            ScoreSurface::new(&scaled.instance(), maximum * 3, ScoreRetention::Witness).unwrap();
        surface.build();
        for (budget, (score, load, witness)) in answers.into_iter().enumerate() {
            let got = answer(&surface, budget as u32 * 3, k as usize, n);
            assert_eq!(got, (score, load * 3, witness));
        }
    }
}

#[test]
fn unit_scores_agree_with_count_surfaces() {
    let mut state = 17u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    for trial in 0..40 {
        let n = 1 + trial % 6;
        let mut case = Case::new(1, &[]);
        for _ in 0..n {
            for _ in 0..=random(3) {
                case.loads.push(random(7));
                case.scores.push(1);
            }
            case.offsets.push(case.loads.len() as u32);
        }
        let maximum = 12;
        let answers = solve_all(&case, maximum);
        let mut surface = AllocationSource::from_flat(&case.offsets, &case.loads, 1)
            .unwrap()
            .surface(&[maximum])
            .unwrap();
        surface.build();
        let mut count = AllocationSource::from_flat(&case.offsets, &case.loads, 1)
            .unwrap()
            .count_surface(&[maximum])
            .unwrap();
        count.advance_build(n);
        let mut witness = vec![0; n];
        for (budget, (score, _, _)) in answers.iter().enumerate() {
            let budget = [budget as u32];
            assert_eq!(surface.query(&budget, &mut witness), Ok(score[0] as u32));
            assert_eq!(count.query(&budget, &mut witness), Ok(score[0] as u32));
        }
    }
}

#[test]
fn incremental_build_refuses_queries_until_complete() {
    let families: [&[(u32, &[i64])]; 4] = [
        &[(3, &[1, 5]), (4, &[1, 6])],
        &[],
        &[(4, &[1, 7])],
        &[(2, &[0, 3])],
    ];
    // An odd family count puts the final layer of witness retention in slot 1.
    for n in [4, 3] {
        let case = Case::new(2, &families[..n]);
        for retention in RETENTIONS {
            let mut whole = ScoreSurface::new(&case.instance(), 9, retention).unwrap();
            whole.build();
            let mut surface = ScoreSurface::new(&case.instance(), 9, retention).unwrap();
            let mut score = [0; 2];
            let mut witness = vec![0; n];
            for split in 0..=n {
                surface.reset_build();
                assert!(!surface.advance_build(0));
                assert_eq!(surface.advance_build(split), split == n);
                assert_eq!(surface.completed_jobs(), split);
                if split < n {
                    assert_eq!(
                        surface.query(9, &mut score, &mut witness),
                        Err(SurfaceError::NotBuilt)
                    );
                }
                assert!(surface.advance_build(n));
                assert_eq!(surface.transitions(), whole.transitions());
                for budget in 0..=9 {
                    assert_eq!(answer(&surface, budget, 2, n), answer(&whole, budget, 2, n));
                }
            }
            assert_eq!(
                surface.query(10, &mut score, &mut witness),
                Err(SurfaceError::Shape)
            );
            assert_eq!(
                surface.query(9, &mut score[..1], &mut witness),
                Err(SurfaceError::Shape)
            );
            assert_eq!(
                surface.query(9, &mut score, &mut witness[1..]),
                Err(SurfaceError::Shape)
            );
        }
    }
}

#[test]
fn build_and_query_are_allocation_free() {
    for k in 1..=3u32 {
        let case = Case::new(
            k,
            &[
                &[
                    (3, &[5, -1, 2][..k as usize]),
                    (4, &[6, 0, 1][..k as usize]),
                ],
                &[],
                &[(4, &[7, 2, 0][..k as usize])],
                &[(0, &[1, 1, 1][..k as usize]), (2, &[3, 0, 0][..k as usize])],
            ],
        );
        for retention in RETENTIONS {
            let mut surface = ScoreSurface::new(&case.instance(), 11, retention).unwrap();
            let mut score = vec![0; k as usize];
            let mut witness = vec![0; 4];
            let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
                for _ in 0..3 {
                    surface.reset_build();
                    while !surface.advance_build(1) {}
                    for budget in 0..=11 {
                        surface.query(budget, &mut score, &mut witness).unwrap();
                    }
                    surface.build();
                }
            });
            assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        }
    }
}

/// Two single-option families with loads at the maximum 1, priority 2.
fn pair(first: [i64; 2], second: [i64; 2]) -> Case {
    Case::singles(2, &[(1, &first), (1, &second)])
}

/// `case` admitted or refused, also with an empty family appended and with an
/// inert option of each extreme score added to every family.
fn assert_range(case: &Case, admitted: bool) {
    let maximum = 1;
    let outcome = |c: &Case| c.shape(maximum, ScoreRetention::Witness).map(|_| ());
    let expected = if admitted {
        Ok(())
    } else {
        Err(SurfaceError::ScoreRange)
    };
    assert_eq!(outcome(case), expected);
    let mut spaced = case.clone();
    spaced.offsets.insert(1, spaced.offsets[1]);
    assert_eq!(outcome(&spaced), expected);
    for extreme in [i64::MAX, i64::MIN] {
        let mut inert = case.clone();
        for family in 0..inert.families() {
            inert = inert.with_option(family, maximum + 1, &vec![extreme; inert.priority as usize]);
        }
        assert_eq!(outcome(&inert), expected);
    }
}

#[test]
fn score_range_refusals() {
    assert_range(&pair([HALF - 1, 0], [HALF, 0]), true);
    assert_range(&pair([HALF, 0], [HALF, 0]), false);
    assert_range(&pair([1, -HALF], [1, -HALF]), true);
    assert_range(&pair([1, -HALF], [1, -HALF - 1]), false);
    // Families with both signs: the positive sums fit while the negative does not.
    let mixed = |least: i64| {
        Case::new(
            1,
            &[
                &[(1, &[HALF]), (1, &[-HALF])],
                &[(1, &[HALF - 1]), (1, &[least])],
            ],
        )
    };
    assert_range(&mixed(-HALF), true);
    assert_range(&mixed(-HALF - 1), false);
    // Extremes within one family do not add.
    let both = Case::new(1, &[&[(1, &[i64::MAX]), (1, &[i64::MIN])]]);
    assert_range(&both, true);
    // Each family's extremes start from zero, since it may choose no option.
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let options: [(u32, &[i64]); 3] = [(1, &[HALF]), (1, &[HALF]), (1, &[-1])];
        assert_range(&Case::singles(1, &order.map(|i| options[i])), false);
    }
    assert_range(
        &Case::singles(1, &[(1, &[-1]), (1, &[HALF]), (1, &[HALF - 1])]),
        true,
    );
    // Inert options take no part in the proof.
    let inert = Case::singles(1, &[(1, &[HALF]), (1, &[HALF])]);
    assert_eq!(inert.shape(0, ScoreRetention::Witness).map(|_| ()), Ok(()));
}

#[test]
fn work_limit_boundary() {
    // 512 families of 128 undominated options: 2^33 transitions of 2 words at
    // the maximum 131327, then one more. The loads add up to 512 * 4 * 8128 +
    // 128 * 1024 = 65536 * 256, and 65536 * (131328 - 256) = 2^33.
    let retention = ScoreRetention::Checkpoints;
    let mut case = Case::new(1, &[]);
    for family in 0..512u32 {
        let base = match family {
            510 => 1,
            511 => 1023,
            _ => 0,
        };
        for option in 0..128 {
            case.loads.push(base + 4 * option);
            case.scores.push(i64::from(option) + 1);
        }
        case.offsets.push(case.loads.len() as u32);
    }
    let maximum = 131_327;
    let shape = case.shape(maximum, retention).unwrap();
    assert_eq!((shape.cells, shape.updates), (131_328, 1 << 33));
    let inert = case.with_option(3, maximum + 1, &[1 << 40]);
    assert_eq!(inert.shape(maximum, retention).unwrap().updates, 1 << 33);
    let at = case.loads.len() - 128;
    case.loads[at] -= 1;
    for case in [&case, &case.with_option(3, maximum + 1, &[1 << 40])] {
        assert_eq!(
            case.shape(maximum, retention).map(|_| ()),
            Err(SurfaceError::WorkLimit)
        );
    }
}

/// `families` copies of options (1, 1) and (maximum, 2), at `maximum`.
fn shape_at(
    families: usize,
    maximum: u32,
    retention: ScoreRetention,
) -> Result<SurfaceShape, SurfaceError> {
    let family: &[(u32, &[i64])] = &[(1, &[1]), (maximum, &[2])];
    let case = Case::new(1, &vec![family; families]);
    let plain = case.shape(maximum, retention);
    let inert = case
        .with_option(0, maximum + 1, &[5])
        .shape(maximum, retention);
    assert_eq!(
        plain.map(|s| (s.cells, s.updates)),
        inert.map(|s| (s.cells, s.updates))
    );
    plain
}

#[test]
fn workspace_ceilings() {
    let witness = ScoreRetention::Witness;
    // Cells per layer.
    assert_eq!(shape_at(1, 1_999_999, witness).unwrap().cells, 2_000_000);
    assert_eq!(
        shape_at(1, 2_000_000, witness).map(|_| ()),
        Err(SurfaceError::WorkspaceLimit)
    );
    // Choice cells over all layers.
    assert_eq!(shape_at(16, 1_999_999, witness).unwrap().cells, 2_000_000);
    let shape = shape_at(17, 1_882_351, witness).unwrap();
    assert_eq!(
        shape.workspace_bytes,
        17 * 2 * 24 + 17 * 8 + 17 * 1_882_352 + 2 * 1_882_352 * 16
    );
    assert_eq!(shape.certificate_bytes, 0);
    assert_eq!(
        shape_at(17, 1_882_352, witness).map(|_| ()),
        Err(SurfaceError::WorkspaceLimit)
    );
    // Certificate bytes: 88 + 44 + 8 + 8 * 7 + 8 * cells * 20 against 256 MiB of payload.
    let certificate = ScoreRetention::Certificate;
    let shape = shape_at(7, 1_677_719, certificate).unwrap();
    assert_eq!(shape.certificate_bytes, 88 + 108 + 160 * 1_677_720);
    assert!(shape.workspace_bytes < 256 << 20);
    assert_eq!(
        shape_at(7, 1_677_720, certificate).map(|_| ()),
        Err(SurfaceError::WorkspaceLimit)
    );
}

#[test]
fn workspace_byte_boundary() {
    // Priority 4, 3968 families of 128 undominated options, certificate
    // retention: the workspace passes 256 MiB between 1499 and 1500 cells
    // while the certificate still fits.
    let families = 3968u64;
    let mut case = Case::new(4, &[]);
    for _ in 0..families {
        for option in 1..=128 {
            case.loads.push(option);
            case.scores.extend([i64::from(option), 0, 0, 0]);
        }
        case.offsets.push(case.loads.len() as u32);
    }
    let workspace = |cells: u64| {
        128 * families * 48 + 8 * families + families * cells + (families + 1) * cells * 40
    };
    let certificate = ScoreRetention::Certificate;
    let shape = case.shape(1498, certificate).unwrap();
    assert_eq!(shape.workspace_bytes as u64, workspace(1499));
    assert!(workspace(1499) <= 256 << 20 && workspace(1500) > 256 << 20);
    assert!(44 + 32 + 8 * families + (families + 1) * 1500 * 44 <= 256 << 20);
    assert_eq!(
        case.shape(1499, certificate).map(|_| ()),
        Err(SurfaceError::WorkspaceLimit)
    );
    let inert = case.with_option(0, 1500, &[9, 9, 9, 9]);
    assert!(inert.shape(1498, certificate).is_ok());
    assert_eq!(
        inert.shape(1499, certificate).map(|_| ()),
        Err(SurfaceError::WorkspaceLimit)
    );
}

#[test]
fn pruning_keeps_only_undominated_options() {
    let case = Case::new(
        2,
        &[&[
            (0, &[0, 0]),  // extended value zero
            (1, &[0, -1]), // extended value below zero
            (2, &[3, 1]),  // kept
            (2, &[3, 1]),  // only an earlier option is no worse at no greater load
            (4, &[5, 0]),  // only option 5 is strictly better at a smaller load
            (3, &[5, 1]),  // kept
            (6, &[6, 0]),  // kept
            (9, &[9, 9]),  // inert above the maximum 8
        ]],
    );
    let surface = ScoreSurface::new(&case.instance(), 8, ScoreRetention::Witness).unwrap();
    let sources: Vec<u8> = surface.options.iter().map(|o| o.source).collect();
    assert_eq!(sources, [2, 5, 6]);
    assert_eq!(solve_all(&case, 8), enumerate(&case, 8));
}

/// The suffix-bound certificate of `budget` read from a built surface prepared
/// with certificate retention, layer `j` in slot `j`, as breakpoints up to the
/// top capacity `min(budget / divisor, top)`.
fn certificate(surface: &ScoreSurface, instance: &Instance, budget: u32) -> Certificate {
    let (k, n) = (surface.priority, surface.jobs());
    let (width, cells) = (k + 1, surface.top as usize + 1);
    let top = (budget / surface.divisor).min(surface.top);
    let (score, load, witness) = answer(surface, budget, k, n);
    let mut certificate = Certificate {
        source_id: instance.source_identity(budget),
        version: VERSION,
        priority: k as u32,
        families: n as u32,
        budget,
        divisor: surface.divisor,
        top,
        load: load.into(),
        breakpoints: 0,
        reserved: 0,
        score,
        witness,
        layers: vec![],
        times: vec![],
        values: vec![],
    };
    for layer in surface.values.chunks_exact(cells * width) {
        let before = certificate.times.len();
        for (t, value) in layer.chunks_exact(width).take(top as usize + 1).enumerate() {
            if certificate.times.len() == before
                || *value != certificate.values[certificate.values.len() - width..]
            {
                certificate.times.push(t as u32);
                certificate.values.extend_from_slice(value);
            }
        }
        certificate
            .layers
            .push((certificate.times.len() - before) as u32);
    }
    certificate.breakpoints = certificate.times.len() as u32;
    certificate
}

#[test]
fn surface_certificates_pass_the_checker() {
    let mut state = 0x51ed_270b_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    let mut saturated = 0;
    for trial in 0..120 {
        let case = random_case(trial, &mut random);
        let maximum = random(14);
        let instance = case.instance();
        let mut surface =
            ScoreSurface::new(&instance, maximum, ScoreRetention::Certificate).unwrap();
        surface.build();
        for budget in 0..=maximum {
            let certificate = certificate(&surface, &instance, budget);
            assert_eq!(certificate.layers.len(), surface.jobs() + 1);
            // The dense adapter emits the same certificate.
            let mut buffer = vec![0; surface.shape().certificate_bytes];
            let payload =
                crate::selection_dense::Payload::new(&surface, &instance, budget).unwrap();
            let (_, bytes) = SliceSink::new(&mut buffer).finish(&payload).unwrap();
            let identity = instance.source_identity(budget);
            assert_eq!(
                crate::selection_dense::from_bytes(bytes, &identity).unwrap(),
                certificate
            );
            saturated += usize::from(certificate.top < budget / certificate.divisor);
            let checked = check(&instance, &certificate).unwrap();
            assert_eq!(checked.score(), certificate.score.as_slice());
            assert_eq!(checked.witness(), certificate.witness.as_slice());
            assert_eq!(checked.load(), certificate.load);
            assert_eq!(checked.budget(), budget);
            // Every emitted bound is exact, so lowering any word breaks an
            // inequality, unless the breakpoint no longer exceeds its
            // predecessor in the same layer, which breaks the structure.
            let width = certificate.priority as usize + 1;
            let mut first = 0;
            for &count in &certificate.layers {
                for point in first..first + count as usize {
                    for word in point * width..(point + 1) * width {
                        let mut lowered = certificate.clone();
                        lowered.values[word] -= 1;
                        let row = &lowered.values[point * width..(point + 1) * width];
                        let reason = if point > first
                            && row <= &lowered.values[(point - 1) * width..point * width]
                        {
                            Error::Structure
                        } else {
                            Error::Bound
                        };
                        let refused = check(&instance, &lowered).err();
                        assert_eq!(refused, Some(reason), "trial {trial} word {word}");
                    }
                }
                first += count as usize;
            }
        }
    }
    assert!(saturated > 0);
}

/// A bound above every value of the tests, with room to add to it.
const POISON: i64 = i64::MAX / 4;

impl ScoreSurface {
    /// Overwrite the rows that a segment has to build before it reads them:
    /// the layers that are not kept, and all choices. A walk that reads one of
    /// these choices leaves the list of options.
    pub(super) fn poison(&mut self) {
        let len = (self.top as usize + 1) * (self.priority + 1);
        self.values[self.layout.marks * len..].fill(POISON);
        self.choices.fill(u8::MAX);
    }
}

/// A built surface that keeps the choices of `segment` families.
fn checkpointed(case: &Case, maximum: u32, segment: usize) -> ScoreSurface {
    let instance = case.instance();
    let mut admission = admit(&instance, maximum, ScoreRetention::Witness).unwrap();
    admission.retention = ScoreRetention::Checkpoints;
    admission.layout = Layout::checkpoints(case.families(), segment);
    let mut surface = ScoreSurface::allocate(&instance, maximum, admission).unwrap();
    surface.build();
    surface
}

/// `answers` at `budgets`, one entry each, and the updates it repeated.
fn batch(surface: &mut ScoreSurface, budgets: &[u32]) -> (Vec<Answer>, u64) {
    let (k, n, count) = (surface.priority, surface.jobs(), budgets.len());
    let (mut scores, mut loads) = (vec![0; count * k], vec![0; count]);
    let mut choices = vec![0; count * n];
    let repeated = surface
        .answers(budgets, &mut scores, &mut loads, &mut choices, |_| true)
        .unwrap();
    let answers = (0..count).map(|i| {
        let score = scores[i * k..][..k].to_vec();
        (score, loads[i], choices[i * n..][..n].to_vec())
    });
    (answers.collect(), repeated)
}

#[test]
fn every_segment_length_gives_the_enumerated_answers() {
    let mut state = 0x1f83_d9ab_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    let mut banded = 0;
    for trial in 0..60 {
        let case = random_case(trial, &mut random);
        let (n, maximum) = (case.families(), random(24));
        let expected = enumerate(&case, maximum);
        for segment in 1..=n.max(1) {
            let mut surface = checkpointed(&case, maximum, segment);
            let kept = surface.layout.marks * (surface.top as usize + 1) * (surface.priority + 1);
            let layers = surface.values[..kept].to_vec();
            let updates = surface.transitions();
            let mut ask = |budgets: &[u32]| {
                let (found, repeated) = batch(&mut surface, budgets);
                let wanted: Vec<_> = budgets
                    .iter()
                    .map(|&b| expected[b as usize].clone())
                    .collect();
                assert_eq!(
                    found, wanted,
                    "trial {trial}, segment {segment}, {budgets:?}"
                );
                // The kept layers are written again with what they held.
                assert_eq!(surface.values[..kept], layers);
                assert_eq!(surface.transitions(), updates);
                assert!(repeated <= updates);
                banded += usize::from(repeated < updates);
            };
            for budget in 0..=maximum {
                ask(&[budget]);
            }
            let several: Vec<_> = (0..3).map(|_| random(maximum + 1)).collect();
            ask(&several);
            ask(&(0..=maximum).rev().collect::<Vec<_>>());
            ask(&[]);
        }
    }
    assert!(banded > 0);
}

#[test]
fn a_rebuild_covers_only_what_a_walk_can_reach() {
    // Eight groups with one option of cost 2 and value 1, in segments of four,
    // at budget 100: the table has capacities 0 to 8 in units of 2, and each
    // group's build updates 8 of them. All eight options fit. The walk is at 8
    // before the first segment, whose layers are needed from 5, 6, 7 and 8, and
    // at 4 before the second, whose layers are needed from 1, 2, 3 and 4.
    let case = Case::singles(1, &[(2, &[1][..]); 8]);
    let mut surface = checkpointed(&case, 100, 4);
    assert_eq!((surface.top, surface.transitions()), (8, 64));
    let (found, repeated) = batch(&mut surface, &[100]);
    assert_eq!(found, [(vec![8], 16, vec![0; 8])]);
    assert_eq!(repeated, 2 * (4 + 3 + 2 + 1));
    // With budget 0 beside it, everything up to its capacity is needed.
    let (found, repeated) = batch(&mut surface, &[0, 100]);
    assert_eq!(found[0], (vec![0], 0, vec![NONE; 8]));
    assert_eq!(repeated, 4 * 8 + 4 * 4);
}

#[test]
fn answers_check_their_buffers_and_agree_with_every_retention() {
    let case = Case::new(1, &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[3])]]);
    let whole = RETENTIONS.map(|r| ScoreSurface::new(&case.instance(), 7, r).unwrap());
    for mut surface in whole.into_iter().chain([checkpointed(&case, 7, 2)]) {
        surface.build();
        // From the first hand example.
        let (found, _) = batch(&mut surface, &[5, 7]);
        assert_eq!(found[0], (vec![8], 5, vec![0, NONE, 0]));
        assert_eq!(found[1], (vec![12], 7, vec![0, 0, NONE]));
        let mut refusal = |budget, scores, loads, choices| {
            let (mut s, mut l, mut c) = (vec![0; scores], vec![0; loads], vec![0; choices]);
            surface
                .answers(&[budget], &mut s, &mut l, &mut c, |_| true)
                .err()
        };
        assert_eq!(refusal(7, 1, 1, 3), None);
        for (budget, scores, loads, choices) in
            [(8, 1, 1, 3), (7, 2, 1, 3), (7, 1, 0, 3), (7, 1, 1, 2)]
        {
            let found = refusal(budget, scores, loads, choices);
            assert_eq!(found, Some(SurfaceError::Shape));
        }
        surface.reset_build();
        surface.advance_build(2);
        let mut row = [0; 3];
        let found = surface.answers(&[7], &mut [0], &mut [0], &mut row, |_| true);
        assert_eq!(found, Err(SurfaceError::NotBuilt));
    }
    // `query` refuses the retention, also where the whole table is kept.
    let instance = case.instance();
    let mut whole = ScoreSurface::new(&instance, 7, ScoreRetention::Checkpoints).unwrap();
    whole.build();
    assert_eq!(whole.layout.marks, 0);
    for surface in [checkpointed(&case, 7, 2), whole] {
        let found = surface.query(7, &mut [0], &mut [0; 3]);
        assert_eq!(found, Err(SurfaceError::Unsupported));
    }
}

#[test]
fn building_and_walking_checkpoints_allocates_nothing() {
    let options: [(u32, &[i64]); 5] = [(3, &[5]), (4, &[6]), (4, &[7]), (2, &[3]), (1, &[1])];
    let mut surface = checkpointed(&Case::singles(1, &options), 11, 2);
    let (mut scores, mut loads, mut choices) = ([0; 3], [0; 3], [0; 15]);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..3 {
            surface.build();
            surface
                .answers(&[11, 4, 7], &mut scores, &mut loads, &mut choices, |_| true)
                .unwrap();
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn checkpoints_are_limited_by_bytes() {
    let checkpoints = ScoreRetention::Checkpoints;
    // 4096 families: 256 choices, 16 + 1 kept layers and 2 others of two words,
    // 560 bytes for each capacity, and 2 options of 24 bytes and 8 bytes for
    // each family. 268435456 - 4096 * 56 = 268206080 holds 478939 capacities.
    let shape = shape_at(4096, 478_938, checkpoints).unwrap();
    assert_eq!(shape.workspace_bytes, 4096 * 56 + 478_939 * 560);
    assert_eq!((shape.cells, shape.certificate_bytes), (478_939, 0));
    assert_eq!(
        shape_at(4096, 478_939, checkpoints).map(|_| ()),
        Err(SurfaceError::WorkspaceLimit)
    );
    // For few families all choices take less: a byte and two layers.
    let shape = shape_at(1, 7_000_000, checkpoints).unwrap();
    assert_eq!(shape.workspace_bytes, 56 + 33 * 7_000_001);
}

/// The claims that `answers` stand for at budgets `0..`.
fn claims(answers: &[Answer]) -> Vec<Claim<'_>> {
    let budgets = (0..).zip(answers);
    budgets
        .map(|(budget, (score, load, witness))| Claim {
            budget,
            score,
            load: (*load).into(),
            witness,
        })
        .collect()
}

#[test]
fn a_second_build_proves_the_answers_of_every_layout() {
    let mut state = 0x5be0_cd19_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    for trial in 0..40 {
        let case = random_case(trial, &mut random);
        let (n, maximum) = (case.families(), random(20));
        let instance = case.instance();
        let expected = enumerate(&case, maximum);
        let whole = RETENTIONS.map(|r| ScoreSurface::new(&instance, maximum, r).unwrap());
        let segments = [1, 2, n.max(1)].map(|segment| checkpointed(&case, maximum, segment));
        for mut surface in whole.into_iter().chain(segments) {
            let checked = surface
                .prove(&instance, &claims(&expected), |_| true)
                .unwrap();
            for (checked, (score, load, witness)) in checked.iter().zip(&expected) {
                assert_eq!(checked.score(), score);
                assert_eq!(
                    (checked.load(), checked.witness()),
                    (u64::from(*load), &witness[..])
                );
            }
            // The surface is built again and answers as before.
            assert_eq!(surface.transitions(), surface.shape().updates);
            let budgets: Vec<_> = (0..=maximum).collect();
            assert_eq!(batch(&mut surface, &budgets).0, expected);
        }
    }
}

#[test]
fn claims_that_are_not_the_answers_are_not_proved() {
    // Costs 3 and 2 with values 5 and 3: at budget 4 the first alone is best,
    // and at budget 5 both fit.
    let case = Case::singles(1, &[(3, &[5]), (2, &[3])]);
    let instance = case.instance();
    let mut surface = checkpointed(&case, 5, 1);
    let mut verdict = |budget, value: i64, load, witness: [u32; 2]| {
        let claim = Claim {
            budget,
            score: &[value],
            load,
            witness: &witness,
        };
        surface.prove(&instance, &[claim], |_| true).err()
    };
    assert_eq!(verdict(4, 5, 3, [0, NONE]), None);
    assert_eq!(verdict(5, 8, 5, [0, 0]), None);
    for (budget, value, load, witness, reason) in [
        (4, 3, 2, [NONE, 0], Error::Witness), // fits, but is not the best
        (4, 8, 5, [0, 0], Error::Witness),    // the best at budget 5, too dear here
        (4, 6, 3, [0, NONE], Error::Witness), // a value the choices do not reach
        (5, 5, 3, [0, NONE], Error::Witness), // the best at budget 4 only
        (6, 8, 5, [0, 0], Error::Binding),    // above the surface's maximum
    ] {
        assert_eq!(verdict(budget, value, load, witness), Some(reason));
    }
    // Another instance with other loads, scores or shape is not proved.
    for other in [
        Case::singles(1, &[(2, &[5]), (2, &[3])]),
        Case::singles(1, &[(3, &[5]), (2, &[4])]),
        Case::singles(1, &[(3, &[5])]),
        Case::singles(2, &[(3, &[5, 0]), (2, &[3, 0])]),
    ] {
        let answers = enumerate(&other, 5);
        let instance = other.instance();
        let found = surface.prove(&instance, &claims(&answers), |_| true);
        assert!(found.is_err(), "{other:?}");
    }
}

#[test]
fn memory_refused_to_a_certificate_is_an_error() {
    use crate::scheduler_dominance::tests::with_refusals;
    use crate::selection_dense::Payload;
    let case = Case::singles(1, &[(3, &[5]), (2, &[3])]);
    let instance = case.instance();
    let mut surface = ScoreSurface::new(&instance, 5, ScoreRetention::Certificate).unwrap();
    surface.build();
    let payload = || Payload::new(&surface, &instance, 5);
    let built = payload().unwrap();
    // The witness and the layer counts, then the breakpoints and their values.
    for list in [1, 2] {
        let (found, _) = with_refusals(list, || payload().err());
        assert_eq!(found, Some(SurfaceError::MemoryRefused));
        let (found, _) = with_refusals(list, || built.certificate().err());
        assert_eq!(found, Some(SurfaceError::MemoryRefused));
    }
    let (found, _) = with_refusals(4, || payload().and_then(|payload| payload.certificate()));
    assert_eq!(found.err(), Some(SurfaceError::MemoryRefused));
}

#[test]
fn a_proof_allocates_as_often_for_many_families_as_for_few() {
    let allocations = |families: usize| {
        let case = Case::singles(1, &vec![(2, &[1][..]); families]);
        let instance = case.instance();
        let mut surface = checkpointed(&case, 9, 2);
        // Four options of cost 2 fit; the last ones are the smallest choice.
        let mut witness = vec![NONE; families];
        witness[families.saturating_sub(4)..].fill(0);
        let taken = families.min(4) as u32;
        let answer = [(vec![i64::from(taken)], 2 * taken, witness)];
        let claim = Claim {
            budget: 9,
            ..claims(&answer)[0]
        };
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            assert_eq!(
                surface.prove(&instance, &[claim], |_| true).unwrap().len(),
                1
            );
        });
        events
    };
    let few = allocations(3);
    // Two lists of the maker, the verifier's walks, its two and its result.
    assert_eq!((few.allocations, few.reallocations), (6, 0));
    assert_eq!(allocations(300), few);
}

/// Stop `work` at each of its questions in turn, and return their number once
/// it ends without a stop. `stopped` looks at what each stop returned.
fn at_every_stop<T, E: std::fmt::Debug>(
    mut work: impl FnMut(&mut dyn FnMut(u64) -> bool) -> Result<T, E>,
    mut stopped: impl FnMut(E),
) -> usize {
    (0..)
        .find(|&questions| {
            work(&mut stop_after(questions))
                .map_err(&mut stopped)
                .is_ok()
        })
        .unwrap()
}

#[test]
fn a_build_asks_before_each_option() {
    // From the first hand example: two options that both stay, one and one, and
    // a group without any, at capacities 0 to 7.
    let case = Case::new(
        1,
        &[&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[3])], &[]],
    );
    let mut surface = ScoreSurface::new(&case.instance(), 7, ScoreRetention::Witness).unwrap();
    let mut asked = vec![];
    let built = surface.build_while(|work| {
        asked.push(work);
        true
    });
    assert_eq!((built, asked), (Ok(()), vec![8; 5]));
    let stops = at_every_stop(
        |proceed| surface.build_while(proceed),
        |error| assert_eq!(error, SurfaceError::Stopped),
    );
    assert_eq!(stops, 5);
}

#[test]
fn a_stop_leaves_no_table_and_a_new_build_answers() {
    let mut state = 0x6a09_e667_u32;
    let mut random = |n: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % n
    };
    let mut walks = 0;
    for trial in 0..12 {
        let case = random_case(trial, &mut random);
        let (n, k) = (case.families(), case.priority as usize);
        let instance = case.instance();
        let expected = enumerate(&case, 12);
        let budgets: Vec<_> = (0..=12).collect();
        let whole = ScoreSurface::new(&instance, 12, ScoreRetention::Witness).unwrap();
        for surface in [
            whole,
            checkpointed(&case, 12, 1),
            checkpointed(&case, 12, 2),
        ] {
            let surface = std::cell::RefCell::new(surface);
            // Nothing can be read after a stop. A new build answers as ever.
            let unbuilt = || {
                let mut surface = surface.borrow_mut();
                assert_eq!(surface.load(12), Err(SurfaceError::NotBuilt));
                assert_eq!((surface.completed_jobs(), surface.transitions()), (0, 0));
                surface.advance_build(n);
                assert_eq!(batch(&mut surface, &budgets).0, expected, "trial {trial}");
            };
            at_every_stop(
                |proceed| surface.borrow_mut().build_while(proceed),
                |error| {
                    assert_eq!(error, SurfaceError::Stopped);
                    unbuilt();
                },
            );
            let (mut scores, mut loads) = (vec![0; 13 * k], [0; 13]);
            let mut choices = vec![0; 13 * n];
            walks += at_every_stop(
                |proceed| {
                    let mut surface = surface.borrow_mut();
                    surface.answers(&budgets, &mut scores, &mut loads, &mut choices, proceed)
                },
                |error| {
                    assert_eq!(error, SurfaceError::Stopped);
                    unbuilt();
                },
            );
            at_every_stop(
                |proceed| {
                    let mut surface = surface.borrow_mut();
                    let proved = surface.prove(&instance, &claims(&expected), proceed);
                    proved.map(|checked| assert_eq!(checked.len(), 13))
                },
                |error| {
                    assert_eq!(error, Error::Stopped);
                    let mut surface = surface.borrow_mut();
                    surface.build();
                    assert_eq!(batch(&mut surface, &budgets).0, expected, "trial {trial}");
                },
            );
        }
    }
    assert!(walks > 0);
}

#[test]
fn a_panic_of_the_caller_leaves_no_table() {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    // The first hand example, three times over, and its answers at budget 5
    // and at budget 7, which leave the later groups out.
    let groups: [&[(u32, &[i64])]; 3] = [&[(3, &[5]), (4, &[6])], &[(4, &[7])], &[(2, &[3])]];
    let case = Case::new(1, &groups.repeat(3));
    let instance = case.instance();
    let expected = enumerate(&case, 7);
    let budgets: Vec<_> = (0..=7).collect();
    let panic_after = |questions| {
        let mut proceed = stop_after(questions);
        move |work| {
            assert!(proceed(work), "a panic for the test");
            true
        }
    };
    let whole = ScoreSurface::new(&instance, 7, ScoreRetention::Witness).unwrap();
    let mut panics = [0; 3];
    for mut surface in [whole, checkpointed(&case, 7, 1), checkpointed(&case, 7, 2)] {
        let (mut scores, mut loads, mut choices) = ([0; 8], [0; 8], [0; 72]);
        for (stage, count) in panics.iter_mut().enumerate() {
            for questions in 0.. {
                surface.build();
                let proceed = panic_after(questions);
                let work = AssertUnwindSafe(|| match stage {
                    0 => surface.build_while(proceed).unwrap(),
                    1 => {
                        let found = surface.answers(
                            &budgets,
                            &mut scores,
                            &mut loads,
                            &mut choices,
                            proceed,
                        );
                        found.map(drop).unwrap();
                    }
                    _ => drop(
                        surface
                            .prove(&instance, &claims(&expected), proceed)
                            .unwrap(),
                    ),
                });
                if catch_unwind(work).is_ok() {
                    break;
                }
                *count += 1;
                // A proof may be stopped when its table is whole again.
                if stage == 2 && surface.load(7).is_ok() {
                    assert_eq!(batch(&mut surface, &budgets).0, expected);
                    continue;
                }
                assert_eq!(surface.load(7), Err(SurfaceError::NotBuilt));
                assert!(surface.completed_jobs() < 9);
                // Going on without a reset must not make a wrong table.
                if surface.advance_build(9) {
                    assert_eq!(batch(&mut surface, &budgets).0, expected);
                }
            }
        }
    }
    assert!(panics.iter().all(|&count| count > 9), "{panics:?}");
}
