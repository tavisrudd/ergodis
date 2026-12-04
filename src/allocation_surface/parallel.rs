//! Optional aligned output tiles; allocated before advancement, merged after join.
use super::AllocationSurface;
use rayon::prelude::*;
pub(super) const TILE: usize = 8192;
#[repr(C, align(64))]
#[derive(Clone)]
pub(super) struct Tile<T: Copy> {
    pub values: [T; TILE],
    pub choices: [u8; TILE],
}
const _: () =
    assert!(std::mem::size_of::<Tile<u16>>() == 24576 && std::mem::align_of::<Tile<u16>>() == 64);
const _: () =
    assert!(std::mem::size_of::<Tile<u64>>() == 73728 && std::mem::align_of::<Tile<u64>>() == 64);
/// Reusable parallel output storage, sized once for one surface cell count.
///
/// Create the Rayon pool and warm its workers before entering allocation-counted
/// advancement. This storage isolates worker writes; each completed layer is
/// merged by the owner before the next layer reads it.
pub struct SurfaceParallelWorkspace<T: Copy> {
    pub(super) tiles: Box<[Tile<T>]>,
    pub(super) cells: usize,
}
impl<T: Copy + Default> SurfaceParallelWorkspace<T> {
    pub(super) fn new(cells: usize) -> Self {
        Self {
            tiles: vec![
                Tile {
                    values: [T::default(); TILE],
                    choices: [0; TILE]
                };
                cells.div_ceil(TILE)
            ]
            .into_boxed_slice(),
            cells,
        }
    }
    pub fn workspace_bytes(&self) -> usize {
        self.tiles.len() * std::mem::size_of::<Tile<T>>()
    }
}
impl AllocationSurface {
    pub fn parallel_workspace_bytes(&self) -> usize {
        self.previous.len().div_ceil(TILE) * std::mem::size_of::<Tile<u16>>()
    }
    pub fn parallel_workspace(&self) -> SurfaceParallelWorkspace<u16> {
        SurfaceParallelWorkspace::new(self.previous.len())
    }
    /// Advance at most `max_jobs` layers, preserving option tie order and exact
    /// transition counts. A zero budget leaves the surface unchanged.
    ///
    /// Uses the current Rayon pool. Pool creation and worker initialization must
    /// happen before allocation-counted execution.
    ///
    /// # Panics
    /// Panics if `scratch` was sized for a different number of surface cells.
    pub fn advance_build_parallel(
        &mut self,
        max_jobs: usize,
        scratch: &mut SurfaceParallelWorkspace<u16>,
    ) -> bool {
        let cells = self.previous.len();
        assert_eq!(scratch.cells, cells);
        let end = self
            .completed_jobs
            .saturating_add(max_jobs)
            .min(self.jobs());
        for job in self.completed_jobs..end {
            let f = &self.source.families[job];
            let options = &self.source.options[f.start as usize..f.end as usize];
            for o in options {
                let a = o.a as usize;
                let b = o.b as usize;
                if a <= self.a && b <= self.b {
                    self.transitions += ((self.a - a + 1) * (self.b - b + 1)) as u64;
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
                    let delta = a * width + b;
                    for x in (start / width).max(a)..=((stop - 1) / width) {
                        let lo = (x * width + b).max(start);
                        let hi = ((x + 1) * width).min(stop);
                        for cell in lo..hi {
                            let value = previous[cell - delta] + 1;
                            let at = cell - start;
                            if value > t.values[at] {
                                t.values[at] = value;
                                t.choices[at] = (o.source + 1) as u8;
                            }
                        }
                    }
                }
            });
            let choices = &mut self.choices[job * cells..(job + 1) * cells];
            for (i, t) in scratch.tiles.iter().enumerate() {
                let start = i * TILE;
                let stop = (start + TILE).min(cells);
                self.next[start..stop].copy_from_slice(&t.values[..stop - start]);
                choices[start..stop].copy_from_slice(&t.choices[..stop - start]);
            }
            std::mem::swap(&mut self.previous, &mut self.next);
        }
        self.completed_jobs = end;
        self.built = end == self.jobs();
        self.built
    }
}
