//! Dutertre-de Moura exact-rational Dual Simplex with Bland's rule and direct
//! Farkas-lemma UNSAT witness extraction.

use crate::rat::ExactRat;

/// Maximum bit width allowed for any rational numerator/denominator inside a tableau.
pub const MAX_RAT_BITS: u64 = 1024;

/// Canonical linear inequality row: `sum (coeff * x_term) <= bound`, with `term >= 1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinearRow {
    pub terms: Vec<(u32, i64)>,
    pub bound: i64,
}

/// Outcome of one Dual Simplex LRA check.
#[derive(Clone, Debug)]
pub enum SimplexOutcome {
    /// Feasible rational assignment `vals[0..n_terms]` with `vals[0] == 0`.
    Feasible(Vec<ExactRat>),
    /// Farkas multipliers `(row_idx, lambda > 0)` proving `0 <= -c` with `c > 0`.
    Unsat(Vec<(usize, ExactRat)>),
    /// Pivot limit or rational bit-width cap was exceeded.
    BudgetExceeded,
}

/// Solve `rows` over rational variables `x_1 .. x_{n_terms - 1}` (with `x_0 == 0`).
pub fn solve_dual_simplex(
    n_terms: usize,
    rows: &[LinearRow],
    max_pivots: u32,
    pivots_used: &mut u32,
) -> SimplexOutcome {
    // Check trivial constant rows first.
    for (idx, row) in rows.iter().enumerate() {
        if row.terms.is_empty() && row.bound < 0 {
            return SimplexOutcome::Unsat(vec![(idx, ExactRat::ONE)]);
        }
    }

    let n_prob = n_terms.saturating_sub(1);
    let active_rows: Vec<(usize, &LinearRow)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.terms.is_empty())
        .collect();
    let m = active_rows.len();
    if m == 0 {
        return SimplexOutcome::Feasible(vec![ExactRat::ZERO; n_terms]);
    }

    let total_vars = n_prob + m;
    // Problem vars `0..n_prob` are free (`hi = None`); slack vars `n_prob..total_vars`
    // have upper bound `Some(bound)`.
    let mut hi: Vec<Option<ExactRat>> = vec![None; total_vars];
    let mut val: Vec<ExactRat> = vec![ExactRat::ZERO; total_vars];
    let mut basic: Vec<usize> = (n_prob..total_vars).collect();
    let mut nonbasic: Vec<usize> = (0..n_prob).collect();
    let mut tab: Vec<Vec<ExactRat>> = vec![vec![ExactRat::ZERO; n_prob]; m];

    for (r_idx, &(_, row)) in active_rows.iter().enumerate() {
        hi[n_prob + r_idx] = Some(ExactRat::from_i64(row.bound));
        for &(term, coeff) in &row.terms {
            if term == 0 || coeff == 0 {
                continue;
            }
            let col = (term as usize) - 1;
            let cur = &tab[r_idx][col];
            tab[r_idx][col] = cur + &ExactRat::from_i64(coeff);
        }
    }

    loop {
        // Bland's rule: choose violating basic variable with smallest variable index.
        let mut pivot_row: Option<(usize, usize)> = None; // (row_idx, var_id)
        for (r_idx, &b_var) in basic.iter().enumerate() {
            if let Some(ref upper) = hi[b_var] {
                if val[b_var] > *upper {
                    match pivot_row {
                        None => pivot_row = Some((r_idx, b_var)),
                        Some((_, best_var)) if b_var < best_var => pivot_row = Some((r_idx, b_var)),
                        _ => {}
                    }
                }
            }
        }

        let Some((p_row, b_var)) = pivot_row else {
            // All basic variables satisfy their upper bounds!
            let mut out = vec![ExactRat::ZERO; n_terms];
            out[1..n_terms].clone_from_slice(&val[..(n_terms - 1)]);
            return SimplexOutcome::Feasible(out);
        };

        // Bland's rule: choose suitable non-basic variable with smallest variable index
        // that can decrease `b_var`.
        let mut pivot_col: Option<(usize, usize)> = None; // (col_idx, var_id)
        for (c_idx, &nb_var) in nonbasic.iter().enumerate() {
            let a = &tab[p_row][c_idx];
            if a.is_zero() {
                continue;
            }
            let can_move = match &hi[nb_var] {
                None => true, // Free problem variable can move in either direction.
                Some(u_nb) => {
                    // Slack variable can always decrease (decreases b_var if a > 0),
                    // or increase if val[nb_var] < u_nb (decreases b_var if a < 0).
                    a.is_positive() || (a.is_negative() && val[nb_var] < *u_nb)
                }
            };
            if can_move {
                match pivot_col {
                    None => pivot_col = Some((c_idx, nb_var)),
                    Some((_, best_var)) if nb_var < best_var => pivot_col = Some((c_idx, nb_var)),
                    _ => {}
                }
            }
        }

        let Some((p_col, nb_var)) = pivot_col else {
            // Unsatisfiable! Extract exact Farkas multipliers directly from `p_row`.
            let mut farkas = Vec::new();
            let orig_b_row = active_rows[b_var - n_prob].0;
            farkas.push((orig_b_row, ExactRat::ONE));
            for (c_idx, &col_var) in nonbasic.iter().enumerate() {
                let a = &tab[p_row][c_idx];
                if a.is_negative() {
                    let orig_row = active_rows[col_var - n_prob].0;
                    farkas.push((orig_row, -a));
                }
            }
            return SimplexOutcome::Unsat(farkas);
        };

        *pivots_used = pivots_used.saturating_add(1);
        if *pivots_used > max_pivots {
            return SimplexOutcome::BudgetExceeded;
        }

        // Move `b_var` to its upper bound and update `nb_var` and all other basic vars.
        let upper = hi[b_var].as_ref().expect("violating var has upper bound");
        let delta_b = upper - &val[b_var];
        let coeff = tab[p_row][p_col].clone();
        let delta_nb = &delta_b / &coeff;

        val[b_var] = upper.clone();
        val[nb_var] = &val[nb_var] + &delta_nb;
        if val[nb_var].max_bits() > MAX_RAT_BITS {
            return SimplexOutcome::BudgetExceeded;
        }
        for (r_idx, &other_b) in basic.iter().enumerate() {
            if r_idx == p_row {
                continue;
            }
            let f = &tab[r_idx][p_col];
            if !f.is_zero() {
                let inc = f * &delta_nb;
                val[other_b] = &val[other_b] + &inc;
                if val[other_b].max_bits() > MAX_RAT_BITS {
                    return SimplexOutcome::BudgetExceeded;
                }
            }
        }

        // Gauss-Jordan pivot on (p_row, p_col).
        basic[p_row] = nb_var;
        nonbasic[p_col] = b_var;

        let inv_coeff = &ExactRat::ONE / &coeff;
        tab[p_row][p_col] = inv_coeff.clone();
        for (c_idx, cell) in tab[p_row].iter_mut().enumerate().take(n_prob) {
            if c_idx == p_col {
                continue;
            }
            if !cell.is_zero() {
                let updated = &(-&*cell) * &inv_coeff;
                if updated.max_bits() > MAX_RAT_BITS {
                    return SimplexOutcome::BudgetExceeded;
                }
                *cell = updated;
            }
        }

        let pivot_row_snapshot = tab[p_row].clone();
        for (r_idx, row) in tab.iter_mut().enumerate().take(m) {
            if r_idx == p_row {
                continue;
            }
            let f = row[p_col].clone();
            if f.is_zero() {
                continue;
            }
            row[p_col] = &f * &inv_coeff;
            if row[p_col].max_bits() > MAX_RAT_BITS {
                return SimplexOutcome::BudgetExceeded;
            }
            for (c_idx, cell) in row.iter_mut().enumerate().take(n_prob) {
                if c_idx == p_col {
                    continue;
                }
                if !pivot_row_snapshot[c_idx].is_zero() {
                    let prod = &f * &pivot_row_snapshot[c_idx];
                    let updated = &*cell + &prod;
                    if updated.max_bits() > MAX_RAT_BITS {
                        return SimplexOutcome::BudgetExceeded;
                    }
                    *cell = updated;
                }
            }
        }
    }
}
