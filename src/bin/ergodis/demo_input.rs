//! Refuse a `demo-app` document whose parts do not fit together, naming the
//! place. The models check the same conditions, but answer every one of them
//! with the same words.

use super::ApplicationInput;
use anyhow::{bail, ensure, Result};
use ergodis::composition_io::{counted, MatrixSpec};

/// The most tasks of a repair plan, one bit of `predecessors` for each.
const MAX_TASKS: usize = 63;

pub(crate) fn check(input: &ApplicationInput) -> Result<()> {
    match input {
        ApplicationInput::CephXor {
            coordinate_count,
            layers,
            patterns,
            target,
            unavailable,
            resource_of_coordinate,
            capacities,
            exact_reliability,
            ..
        } => {
            let count = *coordinate_count;
            // The list of supports is kept in 128-bit sets, and the
            // compressed form that the other questions use is not.
            let listed = resource_of_coordinate.is_none() && capacities.is_none();
            let most = if listed && !exact_reliability {
                128
            } else {
                256
            };
            ensure!(
                count <= most,
                "coordinate_count is {count}, but it can be at most {most}"
            );
            below("target", *target, "coordinate_count", count)?;
            all_below("unavailable", unavailable, "coordinate_count", count)?;
            for (index, layer) in layers.iter().enumerate() {
                let place = format!("layers[{index}]");
                below(
                    &format!("{place}.parity"),
                    layer.parity.into(),
                    "coordinate_count",
                    count,
                )?;
                all_below(
                    &format!("{place}.data"),
                    &layer.data,
                    "coordinate_count",
                    count,
                )?;
                let mut seen = vec![layer.parity];
                for &coordinate in &layer.data {
                    ensure!(
                        !seen.contains(&coordinate),
                        "{place} has coordinate {coordinate} twice"
                    );
                    seen.push(coordinate);
                }
            }
            for (index, pattern) in patterns.iter().enumerate() {
                check_pattern(&format!("patterns[{index}]"), pattern, count)?;
            }
            if let (Some(resources), Some(capacities)) = (resource_of_coordinate, capacities) {
                same_length(
                    "resource_of_coordinate",
                    resources.len(),
                    "coordinate_count",
                    count,
                )?;
                let limit = "the number of capacities";
                all_below("resource_of_coordinate", resources, limit, capacities.len())?;
            }
            Ok(())
        }
        ApplicationInput::AzureLrc { .. } => Ok(()),
        ApplicationInput::RepairDag {
            capacities, tasks, ..
        } => {
            let count = tasks.len();
            ensure!(
                count <= MAX_TASKS,
                "there are {count} tasks, but there can be at most {MAX_TASKS}"
            );
            for (index, task) in tasks.iter().enumerate() {
                let given = counted(task.loads.len() as u128, "load", "loads");
                if task.loads.len() != capacities.len() {
                    let are = if capacities.len() == 1 { "is" } else { "are" };
                    let needed = counted(capacities.len() as u128, "capacity", "capacities");
                    bail!("tasks[{index}] has {given}, but there {are} {needed}");
                }
                let pairs = task.loads.iter().zip(capacities).enumerate();
                for (at, (load, capacity)) in pairs {
                    ensure!(
                        load <= capacity,
                        "tasks[{index}].loads[{at}] is {load}, but capacities[{at}] is {capacity}, \
                         so the task never fits"
                    );
                }
                let unknown = task.predecessors >> count;
                ensure!(
                    unknown == 0,
                    "tasks[{index}].predecessors is {}, which names task {}, but the last task is {}; \
                     bit i of the number stands for task i",
                    task.predecessors,
                    count + unknown.trailing_zeros() as usize,
                    count - 1
                );
            }
            let predecessors: Vec<_> = tasks.iter().map(|task| task.predecessors).collect();
            match cycle(&predecessors).as_deref() {
                None => Ok(()),
                Some([task]) => bail!("tasks[{task}] names itself as a predecessor"),
                Some(tasks) => {
                    let chain: Vec<_> = tasks.iter().map(ToString::to_string).collect();
                    let chain = chain.join(", which waits for ");
                    bail!(
                        "the predecessors form a cycle: task {chain}, which waits for {}",
                        tasks[0]
                    )
                }
            }
        }
        ApplicationInput::QcLdpc {
            check_groups,
            variable_groups,
            lift,
            shifts,
            ..
        } => {
            for (name, value) in [
                ("check_groups", check_groups),
                ("variable_groups", variable_groups),
                ("lift", lift),
            ] {
                ensure!(*value > 0, "{name} is 0, but it must be 1 or more");
            }
            let needed = check_groups.saturating_mul(*variable_groups);
            same_length(
                "shifts",
                shifts.len(),
                "check_groups times variable_groups",
                needed,
            )?;
            for (index, shift) in shifts.iter().enumerate() {
                if let Some(shift) = shift {
                    below(&format!("shifts[{index}]"), (*shift).into(), "lift", *lift)?;
                }
            }
            Ok(())
        }
        ApplicationInput::VectorRepair {
            generator,
            coordinate_nodes,
            target,
            ..
        } => {
            let MatrixSpec { rows, cols, .. } = generator;
            same_length(
                "coordinate_nodes",
                coordinate_nodes.len(),
                "the columns of generator",
                *cols,
            )?;
            ensure!(
                target.rows == *rows,
                "target has {}, but generator has {rows}",
                counted(target.rows as u128, "row", "rows")
            );
            Ok(())
        }
        ApplicationInput::GpuCheckpoint {
            data_shards,
            shard_nodes,
            node_racks,
            failed_shards,
            replacement_nodes,
            capacities,
            ..
        } => {
            let (shards, nodes) = (shard_nodes.len(), node_racks.len());
            ensure!(
                *data_shards > 0,
                "data_shards is 0, but it must be 1 or more"
            );
            ensure!(
                shards <= 1 << 16,
                "there are {shards} shards, but there can be at most 65536"
            );
            all_below("shard_nodes", shard_nodes, "the number of nodes", nodes)?;
            all_below(
                "replacement_nodes",
                replacement_nodes,
                "the number of nodes",
                nodes,
            )?;
            all_below(
                "failed_shards",
                failed_shards,
                "the number of shards",
                shards,
            )?;
            let failed = failed_shards.len();
            same_length(
                "replacement_nodes",
                replacement_nodes.len(),
                "the failed shards",
                failed,
            )?;
            ensure!(
                capacities.len() == nodes + 2,
                "capacities has {}, but it needs {}: one for each node, one within a rack \
                 and one between racks",
                counted(capacities.len() as u128, "item", "items"),
                nodes + 2
            );
            let surviving = (0..shards)
                .filter(|shard| !failed_shards.contains(shard))
                .count();
            ensure!(
                surviving >= *data_shards,
                "data_shards is {data_shards}, but only {} did not fail",
                counted(surviving as u128, "shard", "shards")
            );
            Ok(())
        }
    }
}

/// Refuse a number that is not below `limit`, which `what` names.
fn below(place: &str, value: usize, what: &str, limit: usize) -> Result<()> {
    ensure!(
        value < limit,
        "{place} is {value}, but it must be below {what}, which is {limit}"
    );
    Ok(())
}

fn all_below<N: Copy>(place: &str, values: &[N], what: &str, limit: usize) -> Result<()>
where
    usize: TryFrom<N>,
{
    for (index, &value) in values.iter().enumerate() {
        // Every type of index here fits.
        let value = usize::try_from(value).unwrap_or(usize::MAX);
        below(&format!("{place}[{index}]"), value, what, limit)?;
    }
    Ok(())
}

fn same_length(place: &str, found: usize, what: &str, needed: usize) -> Result<()> {
    let found_items = counted(found as u128, "item", "items");
    ensure!(
        found == needed,
        "{place} has {found_items}, but it needs {needed}, {what}"
    );
    Ok(())
}

/// Check one of Ceph's layer strings: runs of `c` and `D` between underscores.
fn check_pattern(place: &str, pattern: &str, count: usize) -> Result<()> {
    let found = counted(pattern.chars().count() as u128, "character", "characters");
    if let Some((at, other)) = pattern
        .chars()
        .enumerate()
        .find(|(_, c)| !"cD_".contains(*c))
    {
        bail!("{place} has {other:?} at position {at}, but it can hold only 'c', 'D' and '_'");
    }
    ensure!(
        pattern.len() == count,
        "{place} has {found}, but coordinate_count is {count}"
    );
    for run in pattern.split('_').filter(|run| !run.is_empty()) {
        ensure!(
            run.matches('c').count() == 1 && run.contains('D'),
            "{place} has the layer {run:?}, but a layer has one 'c' and at least one 'D'"
        );
    }
    Ok(())
}

/// Tasks of which each waits for the next and the last for the first, if any.
/// Bit `i` of `predecessors[task]` says that the task waits for task `i`.
fn cycle(predecessors: &[u64]) -> Option<Vec<usize>> {
    let mut waiting: u64 = predecessors
        .iter()
        .enumerate()
        .fold(0, |all, (i, _)| all | 1 << i);
    // Take away tasks that wait for none of the rest, until none is left or
    // every one waits for another.
    loop {
        let ready = predecessors.iter().enumerate();
        let ready = ready.filter(|(i, before)| waiting >> i & 1 == 1 && **before & waiting == 0);
        let ready = ready.fold(0, |all, (i, _)| all | 1 << i);
        if ready == 0 {
            break;
        }
        waiting &= !ready;
    }
    if waiting == 0 {
        return None;
    }
    let mut chain = vec![waiting.trailing_zeros() as usize];
    loop {
        let next = (predecessors[chain[chain.len() - 1]] & waiting).trailing_zeros() as usize;
        if let Some(start) = chain.iter().position(|&task| task == next) {
            return Some(chain.split_off(start));
        }
        chain.push(next);
    }
}
