use super::*;
use crate::test_cnf::XorShift;

/// Passes for the tests; the small graphs here settle well within it.
const PASSES: u32 = 32;

/// A workspace holding `edges` as `(from, to, weight)`, edge `i` asserted by
/// bound `i`.
fn graph(nodes: usize, edges: &[(u32, u32, i64)]) -> Potentials {
    let mut p = Potentials::with_capacity(nodes, edges.len());
    for (i, &(from, to, weight)) in edges.iter().enumerate() {
        assert!(p.push(from, to, weight, i as u32));
    }
    p
}

fn satisfied(p: &Potentials, edges: &[(u32, u32, i64)]) -> bool {
    let d = p.dist();
    edges
        .iter()
        .all(|&(from, to, w)| d[to as usize] <= d[from as usize] + w)
}

/// The cycle's edges chain end to end and weigh less than zero.
fn negative_cycle(p: &Potentials, edges: &[(u32, u32, i64)]) -> bool {
    let cycle = p.cycle();
    let chained = (0..cycle.len()).all(|k| {
        let next = cycle[(k + 1) % cycle.len()];
        edges[cycle[k] as usize].1 == edges[next as usize].0
    });
    let weight: i64 = cycle.iter().map(|&b| edges[b as usize].2).sum();
    !cycle.is_empty() && chained && weight < 0
}

/// Whether a negative cycle exists, by Bellman-Ford from a virtual source.
fn has_negative_cycle(nodes: usize, edges: &[(u32, u32, i64)]) -> bool {
    let mut d = vec![0i64; nodes];
    for _ in 0..=nodes {
        let mut changed = false;
        for &(from, to, w) in edges {
            if d[from as usize] + w < d[to as usize] {
                d[to as usize] = d[from as usize] + w;
                changed = true;
            }
        }
        if !changed {
            return false;
        }
    }
    true
}

/// `x(i) < x(i+1)` over nodes 1..n, each as `d[i] <= d[i+1] - 1`, listed
/// in the given order.
fn chain(n: u32, ascending: bool) -> Vec<(u32, u32, i64)> {
    let mut edges: Vec<_> = (1..n - 1).map(|i| (i + 1, i, -1)).collect();
    if !ascending {
        edges.reverse();
    }
    edges
}

#[test]
fn a_chain_in_either_order_gets_potentials_one_apart() {
    for ascending in [true, false] {
        let edges = chain(1000, ascending);
        let mut p = graph(1000, &edges);
        assert_eq!(p.solve(PASSES), Solved::Feasible);
        assert!(satisfied(&p, &edges));
        let d = p.dist();
        assert_eq!(d[999] - d[1], 998);
    }
}

#[test]
fn a_closed_chain_is_a_negative_cycle_of_every_edge() {
    let mut edges = chain(50, true);
    edges.push((1, 49, -1));
    let mut p = graph(50, &edges);
    assert_eq!(p.solve(PASSES), Solved::Cycle);
    assert!(negative_cycle(&p, &edges));
    assert_eq!(p.cycle().len(), 49);
}

#[test]
fn an_equality_cycle_of_weight_zero_is_feasible() {
    let edges = [(1, 2, 0), (2, 1, 0), (0, 1, 5), (1, 0, -5)];
    let mut p = graph(3, &edges);
    assert_eq!(p.solve(PASSES), Solved::Feasible);
    assert!(satisfied(&p, &edges));
    assert_eq!(p.dist()[2] - p.dist()[0], 5);
}

#[test]
fn a_full_workspace_refuses_an_edge() {
    let mut p = Potentials::with_capacity(2, 1);
    assert!(p.push(0, 1, 1, 0));
    assert!(!p.push(1, 0, 1, 1));
    p.clear();
    assert!(p.push(1, 0, 1, 1));
}

#[test]
fn sums_beyond_64_bits_give_up() {
    let edges = [(1, 2, i64::MIN + 1), (2, 3, i64::MIN + 1)];
    let mut p = graph(4, &edges);
    assert_eq!(p.solve(PASSES), Solved::GaveUp);
}

#[test]
fn random_graphs_agree_with_bellman_ford() {
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let (mut feasible, mut cycles) = (0, 0);
    for _ in 0..2000 {
        let nodes = 2 + rng.below(8) as usize;
        let m = rng.below(3 * nodes as u64) as usize;
        let edges: Vec<_> = (0..m)
            .map(|_| {
                let from = rng.below(nodes as u64) as u32;
                let to = rng.below(nodes as u64) as u32;
                (from, to, rng.below(9) as i64 - 4)
            })
            .collect();
        let mut p = graph(nodes, &edges);
        match p.solve(PASSES) {
            Solved::Feasible => {
                assert!(!has_negative_cycle(nodes, &edges), "{edges:?}");
                assert!(satisfied(&p, &edges), "{edges:?}");
                feasible += 1;
            }
            Solved::Cycle => {
                assert!(negative_cycle(&p, &edges), "{edges:?}");
                cycles += 1;
            }
            Solved::GaveUp => panic!("small graphs settle: {edges:?}"),
        }
    }
    assert!(feasible > 200 && cycles > 200, "{feasible} {cycles}");
}

#[test]
fn solving_again_allocates_nothing() {
    let mut edges = chain(500, false);
    edges.push((0, 1, 3));
    let mut p = graph(500, &edges);
    assert_eq!(p.solve(PASSES), Solved::Feasible);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..20 {
            p.clear();
            for (i, &(from, to, w)) in edges.iter().enumerate() {
                assert!(p.push(from, to, w, i as u32));
            }
            assert_eq!(p.solve(PASSES), Solved::Feasible);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn the_predicted_room_is_the_room_reserved() {
    for (nodes, edges) in [(1, 0), (4, 8), (1000, 2600)] {
        let p = Potentials::with_capacity(nodes, edges);
        assert_eq!(Potentials::bytes_for(nodes, edges), p.reserved_bytes());
    }
}
