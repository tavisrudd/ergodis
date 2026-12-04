use super::super::*;

// Independent reference for the fitted point and snapped prices.
pub(super) fn fit(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    iterations: u32,
) -> Result<(LagrangianDual, Vec<u64>), BoundError> {
    let width = capacities.len();
    if width > MAX_BOUND_RESOURCES || families.len() > MAX_BOUND_DEMANDS {
        return Err(BoundError::TooLarge);
    }
    if families
        .iter()
        .any(|options| options.is_empty() || options.iter().any(|option| option.len() != width))
    {
        return Err(BoundError::Malformed);
    }

    // If the starting resource prices alone exceed the trivial all-demand
    // bound, use capacity-scaled coordinates rather than an oversized step.
    let capacity_mass: u64 = capacities.iter().map(|&capacity| u64::from(capacity)).sum();
    if !families.is_empty() && capacity_mass >= 20 * families.len() as u64 {
        return fit_normalized(capacities, families, iterations);
    }

    let mut point = vec![0.05_f64; width];
    let mut subgradient = vec![0.0_f64; width];
    let mut best_point = point.clone();
    let mut best_value = lagrangian(capacities, families, &point);
    for step_index in 0..iterations {
        subgradient_at(capacities, families, &point, &mut subgradient);
        let step = 0.005 / (1.0 + f64::from(step_index)).sqrt();
        for (coordinate, &slope) in point.iter_mut().zip(subgradient.iter()) {
            *coordinate = (*coordinate - step * slope).max(0.0);
        }
        let value = lagrangian(capacities, families, &point);
        if value < best_value {
            best_value = value;
            best_point.copy_from_slice(&point);
        }
    }

    let multipliers: Vec<i64> = best_point
        .iter()
        .map(|&coordinate| {
            let scaled = (coordinate * DUAL_DENOMINATOR as f64).round();
            if scaled.is_finite() && scaled > 0.0 {
                (scaled as i64).min(DUAL_DENOMINATOR)
            } else {
                0
            }
        })
        .collect();
    Ok((
        LagrangianDual::from_multipliers(&multipliers, families)?,
        best_point.iter().map(|value| value.to_bits()).collect(),
    ))
}

pub(super) fn fit_normalized(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    iterations: u32,
) -> Result<(LagrangianDual, Vec<u64>), BoundError> {
    let width = capacities.len();
    let scales: Vec<f64> = capacities
        .iter()
        .map(|&capacity| f64::from(capacity.max(1)))
        .collect();
    let (lower, _, _) = greedy_seed(capacities, families, &scales);

    let mut point = vec![1.0_f64; width];
    let mut best_point = point.clone();
    let mut prices: Vec<f64> = scales.iter().map(|&scale| 1.0 / scale).collect();
    let mut gradient = vec![0.0_f64; width];
    let mut snapped = vec![0_i64; width];
    let mut best_prices = vec![0_i64; width];
    let mut best_value = lagrangian(capacities, families, &prices);
    let mut checkpoint = best_value;
    let mut delta = ((best_value - f64::from(lower)) / 4.0).max(0.01);
    let mut best_numerator = i64::MAX;
    for step_index in 0..=iterations {
        for ((price, &coordinate), &scale) in prices.iter_mut().zip(&point).zip(&scales) {
            *price = coordinate / scale;
        }
        let value = lagrangian(capacities, families, &prices);
        if step_index == 0 || value < best_value {
            best_value = value;
            best_point.copy_from_slice(&point);
            for (numerator, &price) in snapped.iter_mut().zip(&prices) {
                *numerator = (price * DUAL_DENOMINATOR as f64)
                    .round()
                    .clamp(0.0, DUAL_DENOMINATOR as f64) as i64;
            }
            let numerator = grid_bound(capacities, families, &snapped);
            if numerator < best_numerator {
                best_numerator = numerator;
                best_prices.copy_from_slice(&snapped);
            }
        }
        if step_index == iterations {
            break;
        }
        for (slope, &capacity) in gradient.iter_mut().zip(capacities) {
            *slope = f64::from(capacity);
        }
        for options in families {
            let mut best_slack = 0.0;
            let mut active = None;
            for option in options {
                let slack = 1.0 - dual_load(option, &prices);
                if slack > best_slack {
                    best_slack = slack;
                    active = Some(option);
                }
            }
            if let Some(option) = active {
                for (slope, &load) in gradient.iter_mut().zip(option) {
                    *slope -= f64::from(load);
                }
            }
        }
        let mut norm = 0.0;
        for (slope, &scale) in gradient.iter_mut().zip(&scales) {
            *slope /= scale;
            norm += *slope * *slope;
        }
        if norm == 0.0 {
            break;
        }
        let step = ((value - best_value + delta) / norm).max(0.0);
        for (coordinate, &slope) in point.iter_mut().zip(&gradient) {
            *coordinate = (*coordinate - step * slope).max(0.0);
        }
        for ((price, &coordinate), &scale) in prices.iter_mut().zip(&point).zip(&scales) {
            *price = coordinate / scale;
        }
        let next_value = lagrangian(capacities, families, &prices);
        if next_value < best_value {
            best_value = next_value;
            best_point.copy_from_slice(&point);
            for (numerator, &price) in snapped.iter_mut().zip(&prices) {
                *numerator = (price * DUAL_DENOMINATOR as f64)
                    .round()
                    .clamp(0.0, DUAL_DENOMINATOR as f64) as i64;
            }
            let numerator = grid_bound(capacities, families, &snapped);
            if numerator < best_numerator {
                best_numerator = numerator;
                best_prices.copy_from_slice(&snapped);
            }
        }
        if (step_index + 1) % 50 == 0 {
            if checkpoint - best_value < delta / 4.0 {
                delta /= 2.0;
            }
            checkpoint = best_value;
            point.copy_from_slice(&best_point);
        }
    }
    Ok((
        LagrangianDual::from_multipliers(&best_prices, families)?,
        best_point.iter().map(|value| value.to_bits()).collect(),
    ))
}

pub(super) fn lagrangian(capacities: &[u32], families: &[Vec<Vec<u32>>], point: &[f64]) -> f64 {
    let mut total: f64 = capacities
        .iter()
        .zip(point.iter())
        .map(|(&capacity, &coordinate)| f64::from(capacity) * coordinate)
        .sum();
    for options in families {
        let mut slack = 0.0_f64;
        for option in options {
            slack = slack.max(1.0 - dual_load(option, point));
        }
        total += slack;
    }
    total
}

pub(super) fn greedy_seed(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    scales: &[f64],
) -> (u32, Vec<(usize, usize)>, u64) {
    let mut residual = capacities.to_vec();
    let mut selected = vec![false; families.len()];
    let mut lower = 0_u32;
    let mut sequence = Vec::new();
    let mut checks = 0;
    loop {
        let mut cheapest = None;
        let mut cheapest_score = f64::INFINITY;
        for (demand, options) in families.iter().enumerate() {
            if selected[demand] {
                continue;
            }
            for (option_index, option) in options.iter().enumerate() {
                checks += 1;
                if option
                    .iter()
                    .zip(&residual)
                    .any(|(&load, &capacity)| load > capacity)
                {
                    continue;
                }
                let score: f64 = option
                    .iter()
                    .zip(scales)
                    .map(|(&load, &scale)| f64::from(load) / scale)
                    .sum();
                if score < cheapest_score {
                    cheapest_score = score;
                    cheapest = Some((demand, option_index, option));
                }
            }
        }
        let Some((demand, option_index, option)) = cheapest else {
            break;
        };
        sequence.push((demand, option_index));
        selected[demand] = true;
        lower += 1;
        for (remaining, &load) in residual.iter_mut().zip(option) {
            *remaining -= load;
        }
    }

    (lower, sequence, checks)
}

pub(super) fn subgradient_at(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    point: &[f64],
    subgradient: &mut [f64],
) {
    for (slope, &capacity) in subgradient.iter_mut().zip(capacities) {
        *slope = f64::from(capacity);
    }
    for options in families {
        let mut best_slack = 0.0_f64;
        let mut argmax: Option<&Vec<u32>> = None;
        for option in options {
            let slack = 1.0 - dual_load(option, point);
            if slack > best_slack {
                best_slack = slack;
                argmax = Some(option);
            }
        }
        if let Some(option) = argmax {
            for (entry, &load) in subgradient.iter_mut().zip(option.iter()) {
                *entry -= f64::from(load);
            }
        }
    }
}
