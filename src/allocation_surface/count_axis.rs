//! Exact count/resource envelope for independent optional families.
use super::{AllocationSource, SurfaceError};
// A finite cost is at most 4096 * u32::MAX. Adding one option to INF is
// representable and remains above INF, so unreachable cells never improve.
const INF: u64 = 1 << 63;
#[derive(Clone, Copy, Debug)]
pub struct CountShape {
    pub cells: usize,
    pub updates: u64,
    pub workspace_bytes: usize,
}
impl AllocationSource {
    fn count_axes(&self, maxima: &[u32]) -> Result<(bool, usize, usize, usize), SurfaceError> {
        if maxima.len() != self.dimensions {
            return Err(SurfaceError::Shape);
        }
        if self.varying.len() > 2 {
            return Err(SurfaceError::Unsupported);
        }
        let a = self.varying.first().map_or(0, |&r| maxima[r]) as usize;
        let b = self.varying.get(1).map_or(0, |&r| maxima[r]) as usize;
        let count = self
            .uniform
            .iter()
            .fold(self.jobs(), |k, &(r, q)| k.min((maxima[r] / q) as usize));
        Ok((a > b, a.min(b), a.max(b), count))
    }
    pub fn count_shape(&self, maxima: &[u32]) -> Result<CountShape, SurfaceError> {
        let (swap, a, b, k) = self.count_axes(maxima)?;
        let width = a.checked_add(1).ok_or(SurfaceError::WorkspaceLimit)?;
        let cells = width
            .checked_mul(k + 1)
            .ok_or(SurfaceError::WorkspaceLimit)?;
        let choices = cells
            .checked_mul(self.jobs())
            .ok_or(SurfaceError::WorkspaceLimit)?;
        if cells > 2_000_000 || choices > 32_000_000 {
            return Err(SurfaceError::WorkspaceLimit);
        }
        let mut updates = 0u64;
        for (j, f) in self.families.iter().enumerate() {
            for o in &self.options[f.start as usize..f.end as usize] {
                let (x, y) = if swap { (o.b, o.a) } else { (o.a, o.b) };
                if x as usize <= a && y as usize <= b {
                    updates += ((a - x as usize + 1) * (j + 1).min(k)) as u64;
                }
            }
        }
        Ok(CountShape {
            cells,
            updates,
            workspace_bytes: 16 * cells + choices + 4 * maxima.len(),
        })
    }
    pub fn count_surface(mut self, maxima: &[u32]) -> Result<CountSurface, SurfaceError> {
        let shape = self.count_shape(maxima)?;
        let (swap, a, b, k) = self.count_axes(maxima)?;
        if swap {
            for o in &mut self.options {
                std::mem::swap(&mut o.a, &mut o.b);
            }
            // One varying coordinate becomes the stored cost, with a singleton
            // budget axis. Keep explicit axis IDs rather than inserting a fake.
        }
        let first = self.varying.first().copied();
        let second = self.varying.get(1).copied();
        let (axis, cost_axis) = if swap {
            (second, first)
        } else {
            (first, second)
        };
        let choices = shape.cells * self.jobs();
        let mut previous = vec![INF; shape.cells].into_boxed_slice();
        previous[..a + 1].fill(0);
        Ok(CountSurface {
            source: self,
            maxima: maxima.into(),
            axis,
            cost_axis,
            a,
            b,
            k,
            width: a + 1,
            previous,
            next: vec![INF; shape.cells].into_boxed_slice(),
            choices: vec![0; choices].into_boxed_slice(),
            completed: 0,
            transitions: 0,
            shape,
        })
    }
}
/// Presized worker-owned workspace. Every transition reads the previous layer.
pub struct CountSurface {
    source: AllocationSource,
    maxima: Box<[u32]>,
    axis: Option<usize>,
    cost_axis: Option<usize>,
    a: usize,
    b: usize,
    k: usize,
    width: usize,
    previous: Box<[u64]>,
    next: Box<[u64]>,
    choices: Box<[u8]>,
    completed: usize,
    transitions: u64,
    shape: CountShape,
}
impl CountSurface {
    pub fn jobs(&self) -> usize {
        self.source.jobs()
    }
    pub fn completed_jobs(&self) -> usize {
        self.completed
    }
    pub fn transitions(&self) -> u64 {
        self.transitions
    }
    pub fn shape(&self) -> CountShape {
        self.shape
    }
    pub fn reset_build(&mut self) {
        self.previous.fill(INF);
        self.previous[..self.width].fill(0);
        self.next.fill(INF);
        self.choices.fill(0);
        self.completed = 0;
        self.transitions = 0;
    }
    pub fn advance_build(&mut self, layers: usize) -> bool {
        let cells = self.previous.len();
        let end = self.completed.saturating_add(layers).min(self.jobs());
        for j in self.completed..end {
            self.next.copy_from_slice(&self.previous);
            let choices = &mut self.choices[j * cells..(j + 1) * cells];
            let f = &self.source.families[j];
            for o in &self.source.options[f.start as usize..f.end as usize] {
                let a = o.a as usize;
                let b = o.b as usize;
                if a > self.a || b > self.b {
                    continue;
                }
                let levels = (j + 1).min(self.k);
                self.transitions += ((self.a - a + 1) * levels) as u64;
                for k in 1..=levels {
                    let base = k * self.width;
                    for x in a..=self.a {
                        let cell = base + x;
                        let value = self.previous[cell - self.width - a] + b as u64;
                        if value < self.next[cell] {
                            self.next[cell] = value;
                            choices[cell] = (o.source + 1) as u8;
                        }
                    }
                }
            }
            std::mem::swap(&mut self.previous, &mut self.next);
        }
        self.completed = end;
        end == self.jobs()
    }
    pub fn query(&self, capacities: &[u32], choices: &mut [u32]) -> Result<u32, SurfaceError> {
        if self.completed != self.jobs() {
            return Err(SurfaceError::NotBuilt);
        }
        if capacities.len() != self.maxima.len()
            || choices.len() != self.jobs()
            || capacities.iter().zip(&self.maxima).any(|(c, m)| c > m)
        {
            return Err(SurfaceError::Shape);
        }
        let mut k = self
            .source
            .uniform
            .iter()
            .fold(self.k, |k, &(r, q)| k.min((capacities[r] / q) as usize));
        let mut a = self.axis.map_or(0, |r| capacities[r] as usize);
        let b = self.cost_axis.map_or(0, |r| u64::from(capacities[r]));
        while k > 0 && self.previous[k * self.width + a] > b {
            k -= 1;
        }
        let count = k as u32;
        choices.fill(u32::MAX);
        let cells = self.previous.len();
        for j in (0..self.jobs()).rev() {
            let chosen = self.choices[j * cells + k * self.width + a];
            if chosen != 0 {
                let source = u32::from(chosen - 1);
                let f = &self.source.families[j];
                let o = &self.source.options[f.start as usize + source as usize];
                choices[j] = source;
                a -= o.a as usize;
                k -= 1;
            }
        }
        debug_assert_eq!(k, 0);
        Ok(count)
    }
}
#[cfg(feature = "parallel")]
impl CountSurface {
    pub fn parallel_workspace_bytes(&self) -> usize {
        self.previous.len().div_ceil(super::parallel::TILE)
            * std::mem::size_of::<super::parallel::Tile<u64>>()
    }
    pub fn parallel_workspace(&self) -> super::SurfaceParallelWorkspace<u64> {
        super::SurfaceParallelWorkspace::new(self.previous.len())
    }
    /// Advance at most `layers` with a presized workspace and a ready Rayon pool.
    /// Preserves sequential tie order and transition counts; zero is a no-op.
    ///
    /// # Panics
    /// Panics if `scratch` was sized for a different number of surface cells.
    pub fn advance_build_parallel(
        &mut self,
        layers: usize,
        scratch: &mut super::SurfaceParallelWorkspace<u64>,
    ) -> bool {
        use super::parallel::TILE;
        use rayon::prelude::*;
        let cells = self.previous.len();
        assert_eq!(scratch.cells, cells);
        let end = self.completed.saturating_add(layers).min(self.jobs());
        for j in self.completed..end {
            let f = &self.source.families[j];
            let options = &self.source.options[f.start as usize..f.end as usize];
            let levels = (j + 1).min(self.k);
            for o in options {
                let a = o.a as usize;
                if a <= self.a && o.b as usize <= self.b {
                    self.transitions += ((self.a - a + 1) * levels) as u64;
                }
            }
            let previous = &self.previous;
            let width = self.width;
            let xmax = self.a;
            let ymax = self.b;
            scratch.tiles.par_iter_mut().enumerate().for_each(|(i, t)| {
                let start = i * TILE;
                let stop = (start + TILE).min(cells);
                let len = stop - start;
                t.values[..len].copy_from_slice(&previous[start..stop]);
                t.choices[..len].fill(0);
                for o in options {
                    let a = o.a as usize;
                    let b = o.b as usize;
                    if a > xmax || b > ymax {
                        continue;
                    }
                    for k in (start / width).max(1)..=((stop - 1) / width).min(levels) {
                        let lo = (k * width + a).max(start);
                        let hi = ((k + 1) * width).min(stop);
                        for cell in lo..hi {
                            let value = previous[cell - width - a] + b as u64;
                            let at = cell - start;
                            if value < t.values[at] {
                                t.values[at] = value;
                                t.choices[at] = (o.source + 1) as u8;
                            }
                        }
                    }
                }
            });
            let choices = &mut self.choices[j * cells..(j + 1) * cells];
            for (i, t) in scratch.tiles.iter().enumerate() {
                let start = i * TILE;
                let stop = (start + TILE).min(cells);
                self.next[start..stop].copy_from_slice(&t.values[..stop - start]);
                choices[start..stop].copy_from_slice(&t.choices[..stop - start]);
            }
            std::mem::swap(&mut self.previous, &mut self.next);
        }
        self.completed = end;
        end == self.jobs()
    }
}

#[cfg(test)]
mod tests;
