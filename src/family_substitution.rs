//! Checked domain-scoped substitution for independent optional resource families.
//! Preserves maximum cardinality and a liftable witness, not labelled optima.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub family: usize,
    pub dominators: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub maxima: Vec<u32>,
    pub weights: Vec<u32>,
    pub upper: usize,
    pub removals: Vec<Removal>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    retained: Vec<usize>,
}
impl Checked {
    pub fn retained(&self) -> &[usize] {
        &self.retained
    }
}
fn valid(f: &[Vec<Vec<u32>>], m: &[u32]) -> bool {
    !m.is_empty()
        && m.len() <= 16
        && f.len() <= 4096
        && f.iter()
            .all(|g| !g.is_empty() && g.len() <= 255 && g.iter().all(|o| o.len() == m.len()))
}
fn charges(f: &[Vec<Vec<u32>>], m: &[u32], w: &[u32]) -> Option<(u64, Vec<u64>)> {
    if w.len() != m.len() {
        return None;
    }
    let dot = |v: &[u32]| {
        v.iter().zip(w).try_fold(0u64, |s, (&x, &y)| {
            s.checked_add(u64::from(x) * u64::from(y))
        })
    };
    let capacity = dot(m)?;
    let minima = f
        .iter()
        .map(|g| {
            g.iter().try_fold(u64::MAX, |minimum, o| {
                dot(o).map(|value| minimum.min(value))
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((capacity, minima))
}
fn upper(f: &[Vec<Vec<u32>>], m: &[u32], w: &[u32]) -> Option<usize> {
    let (capacity, minima) = charges(f, m, w)?;
    let minimum = minima.into_iter().min()?;
    if minimum == 0 {
        return None;
    }
    Some((capacity / minimum).min(f.len() as u64) as usize)
}
fn dominates(f: &[Vec<Vec<u32>>], g: usize, i: usize, budget: &mut usize) -> bool {
    if g == i || f[g].len() != f[i].len() {
        return false;
    }
    let mut strict = false;
    for (a, b) in f[g].iter().flatten().zip(f[i].iter().flatten()) {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        if a > b {
            return false;
        }
        strict |= a < b;
    }
    strict || g < i
}
/// Bounded cheap proposal search. Exhaustion declines the optimization.
/// Equal-length indexed option matching is sufficient, not necessary.
pub fn propose(f: &[Vec<Vec<u32>>], m: &[u32]) -> Option<Certificate> {
    if !valid(f, m) || f.is_empty() {
        return None;
    }
    // Avoid quadratic screens on tiny tables and expensive clean misses.
    let scalars: usize = f.iter().flatten().map(Vec::len).sum();
    if scalars > 1_000_000 {
        return None;
    }
    let mut best = f.len();
    let mut weights = Vec::new();
    let mut masks = vec![vec![1; m.len()]];
    for a in 0..m.len() {
        let mut w = vec![0; m.len()];
        w[a] = 1;
        masks.push(w);
        for b in a + 1..m.len() {
            let mut w = vec![0; m.len()];
            w[a] = 1;
            w[b] = 1;
            masks.push(w);
        }
    }
    for w in masks.into_iter().take((8_000_000 / scalars.max(1)).max(1)) {
        if let Some(b) = upper(f, m, &w) {
            if b < best || weights.is_empty() {
                best = b;
                weights = w;
            }
        }
    }
    if weights.is_empty() {
        return None;
    }
    let (capacity, minima) = charges(f, m, &weights)?;
    let mut budget = 8_000_000;
    let mut removals = Vec::new();
    for i in 0..f.len() {
        let mut dominators = Vec::with_capacity(best.min(f.len()));
        let mut charge = minima[i];
        for (g, &minimum) in minima.iter().enumerate() {
            if charge > capacity {
                break;
            }
            if dominates(f, g, i, &mut budget) {
                dominators.push(g);
                charge = charge.checked_add(minimum)?;
            }
            if budget == 0 {
                return None;
            }
        }
        if charge > capacity {
            removals.push(Removal {
                family: i,
                dominators,
            });
        }
    }
    if removals.is_empty() {
        None
    } else {
        Some(Certificate {
            maxima: m.to_vec(),
            weights,
            upper: best,
            removals,
        })
    }
}
/// Independently checks a proposal against the current source and exact domain.
/// A removed selected family and all its dominators cannot fit together: their
/// minimum weighted charges exceed the domain capacity. Replacement lowers (total source load, source index), so repeated
/// replacement terminates even when dominators were also removed.
pub fn check(f: &[Vec<Vec<u32>>], m: &[u32], c: &Certificate) -> Option<Checked> {
    if !valid(f, m)
        || c.maxima != m
        || upper(f, m, &c.weights)? != c.upper
        || c.removals.len() > f.len()
    {
        return None;
    }
    let (capacity, minima) = charges(f, m, &c.weights)?;
    let mut removed = vec![false; f.len()];
    let mut seen = vec![0u16; f.len()];
    let mut budget = 8_000_000;
    #[cfg(test)]
    let allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for r in &c.removals {
        if r.family >= f.len() || removed[r.family] || r.dominators.len() > c.upper {
            return None;
        }
        removed[r.family] = true;
        // At most 4096 families are admitted, and each is removed at most once.
        // Family index plus one is therefore a unique nonzero stamp for this check.
        let stamp = (r.family + 1) as u16;
        let mut charge = minima[r.family];
        for &g in &r.dominators {
            if g >= f.len() || seen[g] == stamp {
                return None;
            }
            seen[g] = stamp;
            if !dominates(f, g, r.family, &mut budget) {
                return None;
            }
            charge = charge.checked_add(minima[g])?;
        }
        if charge <= capacity {
            return None;
        }
    }
    #[cfg(test)]
    drop(allocation_guard);
    Some(Checked {
        retained: (0..f.len()).filter(|&i| !removed[i]).collect(),
    })
}
#[cfg(test)]
mod tests;
