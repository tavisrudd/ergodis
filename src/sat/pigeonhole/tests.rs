use super::*;
use crate::sat::xor::tests::cnf;
use ergodis_sat::outcome::Refusal;
use ergodis_test_alloc::{measure_allocations, AllocationEvents, XorShift};

type Clauses = Vec<Vec<i32>>;

fn source(clauses: &[Vec<i32>]) -> Vec<u8> {
    let variables = clauses.iter().flatten().map(|l| l.unsigned_abs()).max();
    cnf(variables.unwrap_or(0) as usize, clauses)
}

fn checks(clauses: &[Vec<i32>], certificate: &Certificate) -> bool {
    let source = source(clauses);
    let formula = Cnf::parse(&source, source.len()).unwrap();
    verify(&formula, certificate).is_ok()
}

/// What the search finds, which must pass the checker.
fn search(clauses: &[Vec<i32>], limits: Limits) -> Result<Option<Certificate>, StructuredSatError> {
    let found = {
        let source = source(clauses);
        certify(&Cnf::parse(&source, source.len()).unwrap(), limits)?
    };
    assert!(found.iter().all(|found| checks(clauses, found)));
    Ok(found)
}

fn finds(clauses: &[Vec<i32>]) -> bool {
    search(clauses, Limits::default()).unwrap().is_some()
}

/// Whether some values satisfy the clauses over at most 16 variables.
fn satisfiable(clauses: &[Vec<i32>]) -> bool {
    let variables = clauses.iter().flatten().map(|l| l.unsigned_abs()).max();
    (0..1_u32 << variables.unwrap_or(0)).any(|values| {
        clauses.iter().all(|clause| {
            let holds = |l: &i32| (values >> (l.unsigned_abs() - 1) & 1 == 1) == (*l > 0);
            clause.iter().any(holds)
        })
    })
}

/// Each vertex has one of `colors`, and the ends of an edge differ. `name` numbers the variables.
fn coloring(
    vertices: i32,
    colors: i32,
    edges: &[(i32, i32)],
    name: impl Fn(i32, i32) -> i32,
) -> Clauses {
    let mut clauses: Clauses = (0..vertices)
        .map(|v| (0..colors).map(|c| name(v, c)).collect())
        .collect();
    for c in 0..colors {
        clauses.extend(edges.iter().map(|&(v, w)| vec![-name(v, c), -name(w, c)]));
    }
    clauses
}

/// Every pigeon has a hole, and no two have the same one.
fn pigeons(pigeons: i32, holes: i32) -> Clauses {
    let edges: Vec<_> = (0..pigeons)
        .flat_map(|v| (0..v).map(move |w| (w, v)))
        .collect();
    coloring(pigeons, holes, &edges, |v, c| v * holes + c + 1)
}

/// Three pigeons and two holes: `1 2`, `3 4`, `5 6`, then the pairs of 1, 3, 5 and of 2, 4, 6.
fn three_in_two() -> Certificate {
    Certificate {
        clauses: 9,
        chosen: [0, 1, 2].into(),
        colors: [0, 1, 0, 1, 0, 1].into(),
        exclusions: [3, 4, 5, 6, 7, 8].into(),
    }
}

#[test]
fn three_pigeons_have_no_place_in_two_holes() {
    let formula = pigeons(3, 2);
    let expected = Some(three_in_two());
    assert_eq!(search(&formula, Limits::default()).unwrap(), expected);
    // Without any one of its clauses the formula can be satisfied.
    for i in 0..formula.len() {
        let mut rest = formula.clone();
        rest.remove(i);
        assert!(!finds(&rest), "without clause {i}");
    }
}

#[test]
fn formulas_with_enough_colors_are_not_decided() {
    assert!(!finds(&pigeons(3, 3)));
    assert!(!finds(&[]));
    assert!(!finds(&[vec![1, 2], vec![]]));
    // A square needs two colours, and a triangle three.
    let name = |v, c| 2 * v + c + 1;
    let square = [(0, 1), (1, 2), (2, 3), (0, 3)];
    assert!(!finds(&coloring(4, 2, &square, name)));
    assert!(finds(&coloring(4, 2, &[(0, 1), (1, 2), (0, 2)], name)));
}

/// The second copy of a clause must not count as another exclusion.
#[test]
fn repeated_clauses_and_literals_change_nothing() {
    let doubled: Clauses = pigeons(4, 3)
        .into_iter()
        .flat_map(|clause| [clause.clone(), [clause.clone(), clause].concat()])
        .collect();
    assert!(finds(&doubled));
}

/// Literal 3 excludes both literals of the first clause, and 4 both of the third. Each clause as
/// the start then meets a literal that excludes two of its own. The first of them gives the right
/// colour when the first clause is the start.
#[test]
fn a_literal_takes_the_color_of_the_first_literal_that_it_excludes() {
    let mut formula = pigeons(3, 2);
    formula.extend([vec![-2, -3], vec![-4, -5]]);
    assert_eq!(
        search(&formula, Limits::default()).unwrap(),
        Some(Certificate {
            clauses: 11,
            ..three_in_two()
        })
    );
}

/// With `-1 -2`, the clause `1 2` has the form of a clause that fits itself. It must not count
/// twice: beside it only `3` is left, and two clauses are needed.
#[test]
fn a_start_does_not_fit_itself() {
    assert!(!finds(&[
        vec![1, 2],
        vec![3],
        vec![-1, -2],
        vec![-1, -3],
        vec![-2, -3],
    ]));
}

/// A hub joined to a ring of four needs three colours, and three are enough. Three vertices of the
/// ring are neighbours one after the other, but not all of each other.
#[test]
fn neighbors_in_a_ring_are_no_clique() {
    let edges = [
        (0, 1),
        (0, 2),
        (0, 3),
        (0, 4),
        (1, 2),
        (2, 3),
        (3, 4),
        (1, 4),
    ];
    assert!(!finds(&coloring(5, 3, &edges, |v, c| 3 * v + c + 1)));
}

/// More colours than one word of 64 bits holds.
#[test]
fn seventy_pigeons_have_no_place_in_sixty_five_holes() {
    assert!(finds(&pigeons(70, 65)));
}

/// Vertex 0 is joined to all 212 others. The last twelve of them are joined to each other, and
/// twelve colours are too few for these thirteen. Whichever of them is the start, more than 64
/// clauses that fit it stand before the others.
#[test]
fn a_clique_is_found_behind_many_other_clauses() {
    let mut random = XorShift(11);
    let mut edges = Vec::new();
    for v in 0..213 {
        for w in v + 1..213 {
            let percent = match (v, w) {
                (0, _) | (201.., 201..) => 100,
                (_, 201..) => 45,
                _ => 15,
            };
            if random.next_u64() % 100 < percent {
                edges.push((v, w));
            }
        }
    }
    for member in 201..213 {
        let others = edges.iter().filter(|&&(v, w)| w == member && v < 201);
        assert!(others.count() > 64);
    }
    assert!(finds(&coloring(213, 12, &edges, |v, c| 12 * v + c + 1)));
}

/// Twelve vertices, of which six are all joined, and five colours, written in seven ways.
#[test]
fn a_hidden_clique_is_found_in_any_encoding() {
    let mut random = XorShift(3);
    let hidden = [1, 2, 5, 7, 8, 11];
    let mut edges = Vec::new();
    for v in 0..12 {
        for w in 0..v {
            if random.next_u64() % 3 == 0 || hidden.contains(&v) && hidden.contains(&w) {
                edges.push((v, w));
            }
        }
    }
    let shifted = |v, c| 5 * v + c + 2;
    let by_row = coloring(12, 5, &edges, |v, c| 5 * v + c + 1);
    let mut one_color = by_row.clone();
    for v in 0..12 {
        for c in 1..=5 {
            one_color.extend((1..c).map(|d| vec![-(5 * v + c), -(5 * v + d)]));
        }
    }
    let with = |clauses: &Clauses, more: &[&[i32]]| {
        let more = more.iter().map(|clause| clause.to_vec());
        clauses.iter().cloned().chain(more).collect::<Clauses>()
    };
    let offset = coloring(12, 5, &edges, shifted);
    let forms = [
        by_row.clone(),
        coloring(12, 5, &edges, |v, c| 12 * c + v + 1),
        one_color,
        with(&offset, &[&[1]]),
        with(&by_row, &[&[1, 7, 13]]),
        with(&by_row, &[&[1, -7]]),
        with(&offset, &[&[1, 70, 71], &[-70, 71, -72], &[-1, 72, 2]]),
    ];
    for (i, form) in forms.iter().enumerate() {
        assert!(finds(form), "form {i}");
        // The same with other names, signs and orders.
        let mut names: Vec<i32> = (1..=72).collect();
        for i in (1..72).rev() {
            names.swap(i, random.next_u64() as usize % (i + 1));
        }
        names
            .iter_mut()
            .for_each(|name| *name *= [1, -1][random.next_u64() as usize % 2]);
        let mut copy = form.clone();
        for clause in &mut copy {
            clause
                .iter_mut()
                .for_each(|l| *l = l.signum() * names[l.unsigned_abs() as usize - 1]);
            clause.reverse();
        }
        for i in (1..copy.len()).rev() {
            copy.swap(i, random.next_u64() as usize % (i + 1));
        }
        assert!(finds(&copy), "copy of form {i}");
    }
}

/// Two equal literals of one colour can be true together.
#[test]
fn equal_literals_of_one_color_are_refused() {
    let formula = [vec![1], vec![1]];
    assert!(satisfiable(&formula));
    for exclusions in [&[][..], &[0], &[1]] {
        let certificate = Certificate {
            clauses: 2,
            chosen: [0, 1].into(),
            colors: [0, 0].into(),
            exclusions: exclusions.into(),
        };
        assert!(!checks(&formula, &certificate));
    }
}

#[test]
fn a_tautology_is_not_an_empty_clause() {
    let formula = [vec![1, -1]];
    assert!(satisfiable(&formula));
    let certificate = |colors: &[u32]| Certificate {
        clauses: 1,
        chosen: [0].into(),
        colors: colors.into(),
        exclusions: [].into(),
    };
    assert!(!checks(&formula, &certificate(&[])));
    assert!(!checks(&formula, &certificate(&[0, 1])));
    // The parity method answers a formula with an empty clause.
    assert!(!checks(&[vec![]], &certificate(&[])));
}

/// As many clauses of two literals as pairs, but one is there twice and another is missing.
#[test]
fn a_repeated_exclusion_does_not_stand_for_a_missing_one() {
    let mut formula: Clauses = [
        [1, 4],
        [2, 5],
        [3, 6],
        [-1, -2],
        [-1, -2],
        [-1, -3],
        [-4, -5],
        [-4, -6],
        [-5, -6],
    ]
    .map(Vec::from)
    .into();
    assert!(satisfiable(&formula));
    assert!(!finds(&formula));
    let certificate = |third| Certificate {
        clauses: 9,
        chosen: [0, 1, 2].into(),
        colors: [0, 1, 0, 1, 0, 1].into(),
        exclusions: [3, 5, third, 6, 7, 8].into(),
    };
    for third in 0..=9 {
        assert!(!checks(&formula, &certificate(third)));
    }
    formula[4] = vec![-2, -3];
    assert!(checks(&formula, &certificate(4)));
}

#[test]
fn every_changed_entry_of_a_certificate_is_refused() {
    let formula = pigeons(3, 2);
    let right = three_in_two();
    assert!(checks(&formula, &right));
    let refused = |change: &dyn Fn(&mut Certificate)| {
        let mut wrong = right.clone();
        change(&mut wrong);
        assert_ne!(wrong, right);
        assert!(!checks(&formula, &wrong), "{wrong:?}");
    };
    type Part = fn(&mut Certificate) -> &mut Box<[u32]>;
    let parts: [Part; 3] = [|c| &mut c.chosen, |c| &mut c.colors, |c| &mut c.exclusions];
    for part in parts {
        let entries = part(&mut right.clone()).to_vec();
        for (i, &entry) in entries.iter().enumerate() {
            for value in (0..=10).chain([u32::MAX]).filter(|&value| value != entry) {
                refused(&|c| part(c)[i] = value);
            }
            // One entry less, and one twice.
            let mut shorter = entries.clone();
            shorter.remove(i);
            refused(&|c| *part(c) = shorter.clone().into());
            let mut longer = entries.clone();
            longer.insert(i, entry);
            refused(&|c| *part(c) = longer.clone().into());
        }
        refused(&|c| *part(c) = [].into());
    }
    refused(&|c| c.clauses = 8);
    // The first two clauses exchanged, with the exclusions in the order that belongs to it.
    refused(&|c| {
        c.chosen = [1, 0, 2].into();
        c.exclusions = [3, 5, 4, 6, 8, 7].into();
    });
    // The colours exchanged throughout, so that only their numbers are wrong.
    refused(&|c| {
        c.colors.iter_mut().for_each(|color| *color ^= 1);
        c.exclusions = [6, 7, 8, 3, 4, 5].into();
    });
}

/// The rule holds for this certificate, but a clause counts once.
#[test]
fn a_clause_cannot_be_chosen_twice() {
    let formula: Clauses = vec![
        vec![1, 2],
        vec![3, 4],
        vec![-1, -2],
        vec![-1, -3],
        vec![-2, -3],
        vec![-2, -4],
        vec![-1, -4],
    ];
    // The colours are 1, 2 and 3, and 2, 1 and 4.
    let mut certificate = Certificate {
        clauses: 7,
        chosen: [0, 0, 1].into(),
        colors: [0, 1, 1, 0, 0, 1].into(),
        exclusions: [2, 3, 4, 2, 5, 6].into(),
    };
    assert!(!checks(&formula, &certificate));
    // A second copy of the clause can be chosen.
    let mut formula = formula;
    formula.push(vec![1, 2]);
    formula.swap(1, 7);
    certificate = Certificate {
        clauses: 8,
        chosen: [0, 1, 7].into(),
        ..certificate
    };
    assert!(checks(&formula, &certificate));
}

/// A right certificate for as many clauses as colours proves nothing.
#[test]
fn as_many_colors_as_clauses_are_refused() {
    let formula = pigeons(3, 3);
    let certificate = Certificate {
        clauses: 12,
        chosen: [0, 1, 2].into(),
        colors: [0, 1, 2, 0, 1, 2, 0, 1, 2].into(),
        exclusions: (3..12).collect(),
    };
    assert!(!checks(&formula, &certificate));
}

/// The rule allows two literals of one colour in the same clause when a clause forbids both.
#[test]
fn literals_of_one_clause_can_share_a_color() {
    let mut formula: Clauses = vec![
        vec![1, 2],
        vec![3],
        vec![-1, -2],
        vec![-1, -3],
        vec![-2, -3],
    ];
    assert!(!satisfiable(&formula));
    let certificate = Certificate {
        clauses: 5,
        chosen: [0, 1].into(),
        colors: [0, 0, 0].into(),
        exclusions: [2, 3, 4].into(),
    };
    assert!(checks(&formula, &certificate));
    formula[2] = vec![-1, 2];
    assert!(!checks(&formula, &certificate));
}

/// Random small formulas with random colours: nothing satisfiable is ever accepted, neither from
/// the search nor from a certificate that cites every exclusion which the formula has.
#[test]
fn no_satisfiable_formula_is_refuted() {
    let mut random = XorShift(9);
    let mut below = |bound: u64| (random.next_u64() >> 20) % bound;
    let (mut found, mut accepted) = (0, 0);
    for _ in 0..6000 {
        let variables = 2 + below(5);
        let mut literal = |negative: u64| {
            let variable = 1 + below(variables) as i32;
            variable * if below(8) < negative { -1 } else { 1 }
        };
        let choices: Clauses = (0..4)
            .map(|i| (0..1 + i % 2).map(|_| literal(2)).collect())
            .collect();
        let mut formula = choices.clone();
        formula.extend((0..14).map(|_| vec![literal(7), literal(7)]));
        let unsatisfiable = !satisfiable(&formula);
        if finds(&formula) {
            assert!(unsatisfiable, "{formula:?}");
            found += 1;
        }
        // One, two or three of the clauses with colours at random.
        let count = 1 + below(3) as usize;
        let mut members: Vec<Vec<i32>> = Vec::new();
        let mut colors = Vec::new();
        for clause in &choices[..count] {
            let mut clause = clause.clone();
            clause.sort_unstable_by_key(|l| (l.unsigned_abs(), *l));
            clause.dedup();
            for literal in clause {
                let color = below(members.len().min(1) as u64 + 1) as usize;
                if color == members.len() {
                    members.push(Vec::new());
                }
                colors.push(color as u32);
                members[color].push(literal);
            }
        }
        let mut exclusions = Vec::new();
        for literals in &members {
            for (i, &later) in literals.iter().enumerate() {
                for &earlier in &literals[..i] {
                    let cited = formula.iter().position(|clause| {
                        clause[..] == [-earlier, -later] || clause[..] == [-later, -earlier]
                    });
                    exclusions.push(cited.unwrap_or(0) as u32);
                }
            }
        }
        let certificate = Certificate {
            clauses: formula.len() as u32,
            chosen: (0..count as u32).collect(),
            colors: colors.into(),
            exclusions: exclusions.into(),
        };
        if checks(&formula, &certificate) {
            assert!(unsatisfiable, "{formula:?} {certificate:?}");
            accepted += 1;
        }
    }
    assert!(found > 100 && accepted > 100, "{found} {accepted}");
}

fn refusal(result: Result<Option<Certificate>, StructuredSatError>) -> Refusal {
    match result {
        Err(StructuredSatError::Refused(refusal)) => refusal,
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_limit_stops_the_search() {
    let formula = pigeons(5, 4);
    let expected = search(&formula, Limits::default()).unwrap();
    assert!(expected.is_some());
    let mut stopped = 0;
    for work in 0.. {
        let limits = Limits {
            work,
            ..Default::default()
        };
        match search(&formula, limits) {
            Ok(found) => {
                assert_eq!(found, expected);
                break;
            }
            error => assert_eq!(refusal(error), Refusal::capacity(Resource::Work, work)),
        }
        stopped += 1;
    }
    // Each of four fitting clauses visits at least the three others for each of four literals.
    assert!(stopped > 48, "{stopped}");
    let limits = Limits {
        workspace_bytes: 100,
        ..Default::default()
    };
    let expected = Refusal::capacity(Resource::WorkspaceBytes, 100);
    assert_eq!(refusal(search(&formula, limits)), expected);
}

/// The work for three pigeons in two holes, counted by hand. The tables are small, so each entry
/// counts once.
///
/// - The start `1 2` counts 1, and its literals exclude 3 and 5, 4 and 6: 4.
/// - Each of these four occurs in one clause that can be chosen: 2 each, 8. The clauses `3 4` and
///   `5 6` are complete then: 2 each, 4.
/// - Each of the two is compared with both, for one word of colours: 2 * (1 + 1) each, 8. Each of its
///   two literals excludes two others: 4 each, 8. One of the two has the same colour and occurs
///   once: 2 each, 4.
/// - The walk from the first of them looks at 2 clauses and takes 2: 4.
#[test]
fn the_work_is_counted_exactly() {
    let formula = pigeons(3, 2);
    let limited = |work| {
        let limits = Limits {
            work,
            ..Default::default()
        };
        search(&formula, limits)
    };
    assert_eq!(limited(41).unwrap(), Some(three_in_two()));
    let expected = Refusal::capacity(Resource::Work, 40);
    assert_eq!(refusal(limited(40)), expected);
}

/// The memory for three pigeons in two holes, by hand from the sizes of the entries.
#[test]
fn the_memory_is_admitted_exactly() {
    let formula = pigeons(3, 2);
    // Two starts of rows, a mark, a list entry and a clause for each literal and its negation.
    let literals = 2 * 6 * (4 + 4 + 8 + 4 + 4);
    // Two entries for each of nine clauses of two literals, a place for each of their literals,
    // and a record for each clause.
    let clauses = 9 * (2 * 8 + 2 * 4 + 16);
    // Nine clauses that can fit: a word of neighbours, 16 words of colours, and three lists.
    let fitting = 9 * (8 + 16 * 8 + 4 + 8 + 4 + 8);
    let limited = |workspace_bytes| {
        let limits = Limits {
            workspace_bytes,
            ..Default::default()
        };
        search(&formula, limits)
    };
    let enough = literals + clauses + fitting;
    assert_eq!(limited(enough).unwrap(), Some(three_in_two()));
    let expected = Refusal::capacity(Resource::WorkspaceBytes, enough as u64 - 1);
    assert_eq!(refusal(limited(enough - 1)), expected);
}

/// More clauses fit the first one than are compared: it is given up, and the others are tried.
#[test]
fn a_crowded_start_does_not_end_the_search() {
    let mut formula: Clauses = vec![vec![1, 2, 3]];
    for i in 1..=MAX_FITTING as i32 + 1 {
        let own = [1, 2, 3].map(|l| 3 * i + l);
        formula.push(own.into());
        formula.extend((1..).zip(own).map(|(l, own)| vec![-l, -own]));
    }
    let limits = Limits::default();
    let expected = Refusal::capacity(Resource::Work, limits.work);
    assert_eq!(refusal(search(&formula, limits)), expected);
    let last = 3 * MAX_FITTING as i32 + 6;
    let apart = pigeons(3, 2).into_iter();
    let apart = apart.map(|clause| clause.iter().map(|l| l + l.signum() * last).collect());
    formula.extend(apart);
    assert!(finds(&formula));
}

#[test]
fn the_search_and_the_check_allocate_nothing_in_their_loops() {
    let source = source(&pigeons(9, 8));
    let formula = Cnf::parse(&source, source.len()).unwrap();
    let mut search = Search::new(&formula, Limits::default()).unwrap();
    let (start, events) = measure_allocations(|| search.run());
    assert_eq!(events, AllocationEvents::default());
    let certificate = search.certificate(start.unwrap().unwrap());
    let (result, events) = measure_allocations(|| verify(&formula, &certificate));
    assert!(result.is_ok());
    assert_eq!(events, AllocationEvents::default());
}
