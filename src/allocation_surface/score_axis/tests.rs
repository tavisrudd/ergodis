use super::*;
use crate::allocation_surface::AllocationSource;
use ergodis_certificate_codec::SliceSink;
use ergodis_contract::capacity_selection::{Certificate, Error, VERSION};
use ergodis_verify::capacity_selection::check;
use std::cmp::Reverse;

const HALF: i64 = i64::MAX / 2 + 1;
const RETENTIONS: [ScoreRetention; 2] = [ScoreRetention::Witness, ScoreRetention::Certificate];

/// Owned flat arrays of one instance.
#[derive(Clone)]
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
    // 512 families of 128 undominated options: 2^31 transitions of 2 words at
    // the maximum 32831, then one more.
    let mut case = Case::new(1, &[]);
    for family in 0..512u32 {
        let base = if family == 511 { 256 } else { 0 };
        for option in 0..128 {
            case.loads.push(base + option);
            case.scores.push(i64::from(option) + 1);
        }
        case.offsets.push(case.loads.len() as u32);
    }
    let maximum = 32_831;
    let shape = case.shape(maximum, ScoreRetention::Witness).unwrap();
    assert_eq!((shape.cells, shape.updates), (32_832, 1 << 31));
    let inert = case.with_option(3, maximum + 1, &[1 << 40]);
    assert_eq!(
        inert
            .shape(maximum, ScoreRetention::Witness)
            .unwrap()
            .updates,
        1 << 31
    );
    let at = case.loads.len() - 128;
    case.loads[at] -= 1;
    for case in [&case, &case.with_option(3, maximum + 1, &[1 << 40])] {
        assert_eq!(
            case.shape(maximum, ScoreRetention::Witness).map(|_| ()),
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
