//! Integer solutions of a system of linear equations, for integer splits.
//!
//! A system `A x = c` with `m` equations over `n` integer unknowns has a
//! unimodular change of unknowns `x = U y` with `A U = [H 0]`, where `H`
//! is in column echelon form of rank `r`. The rows of `W = U^-1` are integer
//! linear forms of `x`, and `y = W x`. Every rational solution of the system
//! gives the first `r` forms the same values, fixed by `H y = c`; the other
//! forms are free parameters of the solutions. Because `U` is integral, a
//! rational solution is integral exactly when every form of `W` is.
//!
//! A split on any integer form is a valid integer split. Splitting on a form
//! of `W` that is fractional at a rational solution therefore either refutes
//! both sides at once (a fixed form whose value is not an integer: the
//! system has no integer solution) or branches on a parameter of the
//! integer solutions, which the equations do not move. Branching on single
//! unknowns instead can run without end on an equation such as
//! `4 y + 5 x + 5 z = 5`, whose rational solutions leave every bound on one
//! unknown through the others.
//!
//! The echelon form is computed with extended-gcd column operations in
//! checked 128-bit arithmetic on a workspace presized for [`MAX_UNKNOWNS`]
//! unknowns and [`MAX_EQUATIONS`] equations. A larger system or an
//! overflowing entry gives no forms, and the caller splits as before.

/// Unknowns of one system.
pub(super) const MAX_UNKNOWNS: usize = 64;
/// Equations of one system.
pub(super) const MAX_EQUATIONS: usize = 64;

/// Passes over the pairs of free columns in [`Lattice::shorten_free`].
const MAX_SHORTEN_ROUNDS: usize = 16;

const NONE: u32 = u32::MAX;
/// Offsets of `W` and `U` in [`Lattice::cells`], and its length.
const W: usize = MAX_EQUATIONS * MAX_UNKNOWNS;
const U: usize = W + MAX_UNKNOWNS * MAX_UNKNOWNS;
const CELLS: usize = U + MAX_UNKNOWNS * MAX_UNKNOWNS;

/// Workspace of one system and its transform, sized when it is built.
pub(super) struct Lattice {
    /// Term of each unknown, in column order.
    unknowns: Vec<u32>,
    /// Column of each term, or [`NONE`]; reset for `unknowns` only.
    column: Vec<u32>,
    /// The equation coefficients from 0, `MAX_UNKNOWNS` per row; `W` from
    /// [`W`], `MAX_UNKNOWNS` per row, row `k` the form of unknown `y_k`; and
    /// `U = W^-1` from [`U`], `MAX_UNKNOWNS` per row, row `i` giving unknown
    /// `i` in the `y_k`. One zeroed allocation, large enough that the
    /// allocator maps fresh pages and the setup writes none of them.
    cells: Vec<i128>,
    equations: usize,
    /// A new column of `U` and row of `W`, for [`Lattice::shorten`].
    scratch: Vec<i128>,
    rank: usize,
}

/// Why a system gives no forms.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Full {
    /// More unknowns or equations than the workspace holds.
    Capacity,
    /// An entry left the 128-bit range.
    Overflow,
}

impl Lattice {
    /// A workspace for systems over terms `0..n_terms`.
    pub(super) fn new(n_terms: usize) -> Self {
        Self {
            unknowns: Vec::with_capacity(MAX_UNKNOWNS),
            column: vec![NONE; n_terms],
            cells: vec![0; CELLS],
            equations: 0,
            scratch: vec![0; 2 * MAX_UNKNOWNS],
            rank: 0,
        }
    }

    /// Bytes [`Lattice::new`] reserves for systems over `n_terms` terms.
    pub(super) fn reserved_bytes(n_terms: usize) -> usize {
        (MAX_UNKNOWNS + n_terms) * size_of::<u32>() + (CELLS + 2 * MAX_UNKNOWNS) * size_of::<i128>()
    }

    /// Start an empty system.
    pub(super) fn clear(&mut self) {
        for &t in &self.unknowns {
            self.column[t as usize] = NONE;
        }
        self.unknowns.clear();
        self.equations = 0;
        self.rank = 0;
    }

    /// Whether term `t` is an unknown of the system.
    pub(super) fn has(&self, t: u32) -> bool {
        self.column[t as usize] != NONE
    }

    /// Add `t` as an unknown, returning its column.
    fn unknown(&mut self, t: u32) -> Result<usize, Full> {
        let c = self.column[t as usize];
        if c != NONE {
            return Ok(c as usize);
        }
        let c = self.unknowns.len();
        if c == MAX_UNKNOWNS {
            return Err(Full::Capacity);
        }
        self.unknowns.push(t);
        self.column[t as usize] = c as u32;
        for row in 0..self.equations {
            self.cells[row * MAX_UNKNOWNS + c] = 0;
        }
        Ok(c)
    }

    /// Add the equation `form = constant`, for any constant: only the
    /// coefficients matter to the forms.
    pub(super) fn add_equation(&mut self, form: &[(u32, i64)]) -> Result<(), Full> {
        if self.equations == MAX_EQUATIONS {
            return Err(Full::Capacity);
        }
        let row = self.equations * MAX_UNKNOWNS;
        self.cells[row..row + MAX_UNKNOWNS].fill(0);
        self.equations += 1;
        for &(t, coeff) in form {
            let c = self.unknown(t)?;
            self.cells[row + c] = i128::from(coeff);
        }
        Ok(())
    }

    /// Compute the echelon form, `W` and `U`.
    pub(super) fn reduce(&mut self) -> Result<(), Full> {
        let n = self.unknowns.len();
        for k in 0..n {
            let row = k * MAX_UNKNOWNS;
            self.cells[W + row..W + row + n].fill(0);
            self.cells[W + row + k] = 1;
            self.cells[U + row..U + row + n].fill(0);
            self.cells[U + row + k] = 1;
        }
        self.rank = 0;
        for i in 0..self.equations {
            let p = self.rank;
            if p == n {
                break;
            }
            for j in p + 1..n {
                if self.cells[i * MAX_UNKNOWNS + j] != 0 {
                    self.combine(i, p, j)?;
                }
            }
            if self.cells[i * MAX_UNKNOWNS + p] != 0 {
                self.rank += 1;
            }
        }
        self.shorten_free();
        self.shorten_fixed();
        Ok(())
    }

    /// Shorten the fixed forms, rows `0..rank` of `W`, by subtracting the
    /// nearest integer multiple of one from another while that shortens it,
    /// with the inverse column operation on `U`. A combination of fixed
    /// forms is fixed, so the forms stay fixed and the transform exact; a
    /// shorter fixed form is a cut whose atoms fit where the echelon form's
    /// do not.
    fn shorten_fixed(&mut self) {
        for _ in 0..MAX_SHORTEN_ROUNDS {
            let mut shorter = false;
            for i in 0..self.rank {
                for j in 0..self.rank {
                    if i != j && self.shorten_form(i, j).unwrap_or(false) {
                        shorter = true;
                    }
                }
            }
            if !shorter {
                return;
            }
        }
    }

    /// Replace row `i` of `W` by `w_i - q w_j` for the nearest integer `q`
    /// to `<w_i, w_j> / <w_j, w_j>` when that is shorter, and column `j` of
    /// `U` by `u_j + q u_i`. Whether it did; `None` on overflow, changing
    /// nothing.
    fn shorten_form(&mut self, i: usize, j: usize) -> Option<bool> {
        let n = self.unknowns.len();
        let (mut dot, mut norm) = (0i128, 0i128);
        for c in 0..n {
            let (wi, wj) = (
                self.cells[W + i * MAX_UNKNOWNS + c],
                self.cells[W + j * MAX_UNKNOWNS + c],
            );
            dot = dot.checked_add(wi.checked_mul(wj)?)?;
            norm = norm.checked_add(wj.checked_mul(wj)?)?;
        }
        let Some(q) = nearest_quotient(dot, norm)? else {
            return Some(false);
        };
        for c in 0..n {
            let (wi, wj) = (
                self.cells[W + i * MAX_UNKNOWNS + c],
                self.cells[W + j * MAX_UNKNOWNS + c],
            );
            self.scratch[c] = wi.checked_sub(q.checked_mul(wj)?)?;
        }
        for r in 0..n {
            let (ui, uj) = (
                self.cells[U + r * MAX_UNKNOWNS + i],
                self.cells[U + r * MAX_UNKNOWNS + j],
            );
            self.scratch[MAX_UNKNOWNS + r] = uj.checked_add(q.checked_mul(ui)?)?;
        }
        for c in 0..n {
            self.cells[W + i * MAX_UNKNOWNS + c] = self.scratch[c];
            self.cells[U + c * MAX_UNKNOWNS + j] = self.scratch[MAX_UNKNOWNS + c];
        }
        Some(true)
    }

    /// Shorten the free columns of `U`, the directions of the integer
    /// solutions, by subtracting the nearest integer multiple of one from
    /// another while that shortens it, with the inverse operation on the
    /// rows of `W`. Rounding the parameters then moves the unknowns less.
    /// Each step strictly shortens a column, so the loop ends; a step that
    /// would overflow is skipped, and the transform stays exact either way.
    fn shorten_free(&mut self) {
        let n = self.unknowns.len();
        for _ in 0..MAX_SHORTEN_ROUNDS {
            let mut shorter = false;
            for i in self.rank..n {
                for j in self.rank..n {
                    if i != j && self.shorten(i, j).unwrap_or(false) {
                        shorter = true;
                    }
                }
            }
            if !shorter {
                return;
            }
        }
    }

    /// Replace column `i` of `U` by `u_i - q u_j` for the nearest integer `q`
    /// to `<u_i, u_j> / <u_j, u_j>` when that is shorter, and row `j` of `W`
    /// by `w_j + q w_i`. Whether it did; `None` on overflow, changing nothing.
    fn shorten(&mut self, i: usize, j: usize) -> Option<bool> {
        let n = self.unknowns.len();
        let (mut dot, mut norm) = (0i128, 0i128);
        for r in 0..n {
            let (ui, uj) = (
                self.cells[U + r * MAX_UNKNOWNS + i],
                self.cells[U + r * MAX_UNKNOWNS + j],
            );
            dot = dot.checked_add(ui.checked_mul(uj)?)?;
            norm = norm.checked_add(uj.checked_mul(uj)?)?;
        }
        let Some(q) = nearest_quotient(dot, norm)? else {
            return Some(false);
        };
        for r in 0..n {
            let (ui, uj) = (
                self.cells[U + r * MAX_UNKNOWNS + i],
                self.cells[U + r * MAX_UNKNOWNS + j],
            );
            self.scratch[r] = ui.checked_sub(q.checked_mul(uj)?)?;
        }
        for c in 0..n {
            let (wi, wj) = (
                self.cells[W + i * MAX_UNKNOWNS + c],
                self.cells[W + j * MAX_UNKNOWNS + c],
            );
            self.scratch[MAX_UNKNOWNS + c] = wj.checked_add(q.checked_mul(wi)?)?;
        }
        for r in 0..n {
            self.cells[U + r * MAX_UNKNOWNS + i] = self.scratch[r];
            self.cells[W + j * MAX_UNKNOWNS + r] = self.scratch[MAX_UNKNOWNS + r];
        }
        Some(true)
    }

    /// Column operation on columns `p` and `j` that leaves the gcd of their
    /// entries in equation `i` in column `p` and zero in column `j`, the same
    /// operation on `U` and the inverse row operation on `W`.
    fn combine(&mut self, i: usize, p: usize, j: usize) -> Result<(), Full> {
        let alpha = self.cells[i * MAX_UNKNOWNS + p];
        let beta = self.cells[i * MAX_UNKNOWNS + j];
        let (g, s, t) = extended_gcd(alpha, beta).ok_or(Full::Overflow)?;
        // `g > 0` divides both entries exactly.
        let (ag, bg) = (alpha / g, beta / g);
        let neg_bg = bg.checked_neg().ok_or(Full::Overflow)?;
        // Columns: `[p, j] <- [p, j] [[s, -bg], [t, ag]]`, determinant
        // `s ag + t bg = 1`. Equations above `i` are zero in both columns.
        for row in i..self.equations {
            let (x, y) = (
                self.cells[row * MAX_UNKNOWNS + p],
                self.cells[row * MAX_UNKNOWNS + j],
            );
            self.cells[row * MAX_UNKNOWNS + p] = lin(s, x, t, y)?;
            self.cells[row * MAX_UNKNOWNS + j] = lin(neg_bg, x, ag, y)?;
        }
        let n = self.unknowns.len();
        for row in 0..n {
            let (x, y) = (
                self.cells[U + row * MAX_UNKNOWNS + p],
                self.cells[U + row * MAX_UNKNOWNS + j],
            );
            self.cells[U + row * MAX_UNKNOWNS + p] = lin(s, x, t, y)?;
            self.cells[U + row * MAX_UNKNOWNS + j] = lin(neg_bg, x, ag, y)?;
        }
        // Rows of `W`: `[p; j] <- [[ag, bg], [-t, s]] [p; j]`.
        let (rp, rj) = (p * MAX_UNKNOWNS, j * MAX_UNKNOWNS);
        for c in 0..n {
            let (x, y) = (self.cells[W + rp + c], self.cells[W + rj + c]);
            self.cells[W + rp + c] = lin(ag, x, bg, y)?;
            self.cells[W + rj + c] = lin(t.checked_neg().ok_or(Full::Overflow)?, x, s, y)?;
        }
        Ok(())
    }

    /// The rank of the system after [`Lattice::reduce`]: forms `0..rank` are
    /// fixed by the equations, the rest are free.
    pub(super) fn rank(&self) -> usize {
        self.rank
    }

    /// The number of unknowns, and so of forms.
    pub(super) fn len(&self) -> usize {
        self.unknowns.len()
    }

    /// Whether unknown `y_k` moves term `t`, an unknown of the system: an
    /// integral `y_k` is then needed for an integral `t`.
    pub(super) fn moves(&self, k: usize, t: u32) -> bool {
        self.cells[U + self.column[t as usize] as usize * MAX_UNKNOWNS + k] != 0
    }

    /// The unknown of term `t`, if it is one.
    pub(super) fn position(&self, t: u32) -> Option<usize> {
        let c = self.column[t as usize];
        (c != NONE).then_some(c as usize)
    }

    /// The term of unknown `i`.
    pub(super) fn term(&self, i: usize) -> u32 {
        self.unknowns[i]
    }

    /// Entry `(i, k)` of `U`: unknown `i` is `sum_k U[i][k] y_k`.
    pub(super) fn transform(&self, i: usize, k: usize) -> i128 {
        self.cells[U + i * MAX_UNKNOWNS + k]
    }

    /// The nonzero coefficients of form `k`, as terms and coefficients.
    pub(super) fn form(&self, k: usize) -> impl Iterator<Item = (u32, i128)> + '_ {
        let at = W + k * MAX_UNKNOWNS;
        let row = &self.cells[at..at + self.unknowns.len()];
        self.unknowns
            .iter()
            .zip(row)
            .filter(|&(_, &c)| c != 0)
            .map(|(&t, &c)| (t, c))
    }

    /// The echelon coefficient of equation `i` and column `k`, for tests.
    #[cfg(test)]
    fn echelon(&self, i: usize, k: usize) -> i128 {
        self.cells[i * MAX_UNKNOWNS + k]
    }
}

/// The nearest integer `q` to `dot / norm`, ties away from zero, when
/// subtracting `q` times a vector of squared length `norm` from one whose
/// product with it is `dot` shortens that vector: `|dot| > norm / 2`.
/// `Some(None)` when it would not; `None` on overflow.
fn nearest_quotient(dot: i128, norm: i128) -> Option<Option<i128>> {
    if norm == 0 || dot.checked_mul(2)?.checked_abs()? <= norm {
        return Some(None);
    }
    let q = dot
        .checked_mul(2)?
        .checked_add(norm.checked_mul(dot.signum())?)?
        / norm.checked_mul(2)?;
    Some(Some(q))
}

/// `a x + b y`, checked.
fn lin(a: i128, x: i128, b: i128, y: i128) -> Result<i128, Full> {
    a.checked_mul(x)
        .zip(b.checked_mul(y))
        .and_then(|(u, v)| u.checked_add(v))
        .ok_or(Full::Overflow)
}

/// `(g, s, t)` with `g = gcd(a, b) > 0` and `s a + t b = g`, for `a` and `b`
/// not both zero; `None` when a value leaves the 128-bit range.
fn extended_gcd(a: i128, b: i128) -> Option<(i128, i128, i128)> {
    let (mut r0, mut r1) = (a, b);
    let (mut s0, mut s1) = (1i128, 0i128);
    let (mut t0, mut t1) = (0i128, 1i128);
    while r1 != 0 {
        let q = r0.checked_div(r1)?;
        (r0, r1) = (r1, r0.checked_sub(q.checked_mul(r1)?)?);
        (s0, s1) = (s1, s0.checked_sub(q.checked_mul(s1)?)?);
        (t0, t1) = (t1, t0.checked_sub(q.checked_mul(t1)?)?);
    }
    if r0 < 0 {
        Some((r0.checked_neg()?, s0.checked_neg()?, t0.checked_neg()?))
    } else if r0 == 0 {
        None
    } else {
        Some((r0, s0, t0))
    }
}

#[cfg(test)]
mod tests;
