use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use ergodis::composition_io::{compose, FieldSpec, MatrixSpec};
#[cfg(test)]
use ergodis::composition_io::{ComposeInput, CostEntrySpec, CostTableSpec};
use ergodis::{
    azure_lrc_12_2_2_counted, ceph_xor_repair_family, ceph_xor_repair_supports,
    compile_binary_rank_one, compile_binary_target_subspace, confinement_by_generators_field,
    gpu_checkpoint_mds_recovery, gpu_checkpoint_mds_same_rack_recovery, minimum_node_span_repair,
    parse_ceph_xor_layers, schedule_repair_dag, solve_hall, verify_hall_certificate, CephXorLayer,
    CoefficientWitness, CompositionTower, ConfinementSector, DenseHallGraph, FiniteField, Gf4,
    GpuCheckpointCapacities, HallWorkspace, MatrixCoefficientWitness, Prime, QcLdpcCode,
    RepairTask, ScheduleLimits, SchedulerError, TowerLevel, TowerWitness, WeightedRepairProblem,
    WeightedRepairWorkspace, WeightedSchedulerBackend,
};
use ergodis_sat::outcome::{Refusal, Resource};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

mod bench_kernels;
mod binary_linear_distance;
mod css_automorphism_adapter;
mod css_distance_native;
#[cfg(feature = "parallel")]
mod css_distance_random;
mod css_distance_shard_ledger;
#[path = "ergodis/css_io.rs"]
mod css_io;
mod css_isomorphism_adapter;

#[derive(Debug, Parser)]
#[command(
    name = "ergodis",
    version,
    about = "Structure-aware exact finite-domain solver for recovery and algebraic optimization"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run a deterministic kernel benchmark workload.
    BenchKernels(bench_kernels::Args),
    /// Find the exact minimum nonzero weight of a small-rank binary linear code.
    BinaryLinearDistance(binary_linear_distance::Args),
    /// Exhaust connected-support CSS distance classes.
    CssDistance(css_distance_native::Args),
    /// Search for a CSS logical witness with random information sets.
    #[cfg(feature = "parallel")]
    CssDistanceRandom(css_distance_random::Args),
    /// Verify a complete collection of compatible CSS search shards.
    CssDistanceShardLedger(css_distance_shard_ledger::Args),
    /// Independently admit proposed CSS coordinate symmetries.
    CssAutomorphism(css_automorphism_adapter::Args),
    /// Independently admit a proposed equivalence between two CSS inputs.
    CssIsomorphism(css_isomorphism_adapter::Args),
    /// Compose labelled inner recovery costs through outer linear blocks.
    Compose {
        /// JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Use the optional parallel composition kernel.
        #[arg(long)]
        parallel: bool,
        /// Number of workers; defaults to available parallelism.
        #[arg(long, requires = "parallel")]
        threads: Option<NonZeroUsize>,
    },
    /// Analyze exact rank-one transfer from represented binary inner encoders.
    Transfer {
        /// JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
    },
    /// Analyze an explicit normalized target subspace and its exact transfer.
    TransferSubspace {
        /// JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
    },
    /// Compile represented recovery data through a tower and replay its witness tree.
    TransferTower {
        /// JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Use the optional parallel composition kernel.
        #[arg(long)]
        parallel: bool,
        /// Number of workers; defaults to available parallelism.
        #[arg(long, requires = "parallel")]
        threads: Option<NonZeroUsize>,
    },
    /// Maximize the number of demands assigned an option under resource capacities.
    ///
    /// A run stopped by `--max-transitions` or `--timeout` prints
    /// `{"refused": LIMIT, "limit": N}` instead of an answer and exits with an
    /// error; LIMIT is `max-transitions` (N in transitions) or `timeout` (N
    /// in milliseconds).
    Schedule {
        /// JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Use parallel Pareto kernels when the selected backend benefits.
        #[arg(long)]
        parallel: bool,
        /// Number of workers; defaults to available parallelism.
        #[arg(long, requires = "parallel")]
        threads: Option<NonZeroUsize>,
        /// Transitions the search may examine; `transitions_examined` counts
        /// the same work. Each demand layer is charged before it runs, so
        /// there a stopped search examines no more than this; the
        /// counted-type scan is charged after each block of states and can
        /// pass the limit by up to one block.
        #[arg(long)]
        max_transitions: Option<u64>,
        /// Seconds the search may run, from the start of the solve. The clock
        /// is read between layers, every few thousand transitions, so a stop
        /// can run past the limit by up to one layer's work, including its
        /// dominance pruning, which is not counted as transitions.
        #[arg(long)]
        timeout: Option<f64>,
    },
    /// Run a bundled domain demo model (storage, repair-DAG, QC-LDPC, vector-code, or GPU recovery).
    DemoApp {
        /// Tagged JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
    },
    /// Decide a finite Hall restriction graph and emit an exact obstruction or matching.
    Hall {
        /// JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Optional create-only path for the streamed binary certificate.
        #[arg(long)]
        certificate: Option<PathBuf>,
    },
    /// Independently replay a streamed Hall certificate.
    VerifyHall {
        /// JSON graph input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Binary Hall certificate to replay.
        #[arg(long)]
        certificate: PathBuf,
    },
    /// Evaluate a finite weighted/Boolean rule program and emit a checked JSON certificate.
    RulesCert {
        /// JSON program input file (`finite-min-plus-rules.v1`), or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Emit a one-pass support certificate (values, derivation ranks, and rule witnesses).
        #[arg(long)]
        support: bool,
    },
    /// Run an incremental SMT-LIB2 (`QF_UFLIA`) script using the CDCL(T) solver and verifier.
    ///
    /// The search has no fixed branch budget: it runs until it decides, until
    /// its learned clauses and proofs would exceed three quarters of the memory
    /// available at start, or until the optional timeout, and then answers
    /// `unknown`. Every answer's certificate is checked independently before
    /// it is printed.
    Smt {
        /// SMT-LIB2 input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Seconds from start after which reading and lowering stop and each
        /// check, or its certificate check, answers `unknown`.
        #[arg(long)]
        timeout: Option<f64>,
        /// Print answers without checking their certificates, for timing the
        /// solver alone.
        #[arg(long)]
        no_check: bool,
        /// Print `solve_ns=N check_ns=M` on standard error: time spent
        /// solving and checking certificates, apart from reading and output.
        #[arg(long)]
        check_time: bool,
        /// Print the latest check's work on standard error: decisions,
        /// simplex pivots, congruence steps, the theory lemmas and learned
        /// clauses of an `unsat` proof, and a hash of the answer with its
        /// model or proof. A diagnostic for comparing search paths; the
        /// hash compares only builds made by one compiler release.
        #[arg(long, hide = true)]
        work: bool,
        /// When the search checks congruence of function applications. The
        /// answers are the same either way; the search path, and so the
        /// time, differs per input. By default the class of each check's
        /// input chooses; giving this sets every check, and the class's
        /// other settings still apply.
        #[arg(long, value_enum)]
        congruence: Option<SmtCongruence>,
        /// Seed of the decision order: it breaks ties between equally active
        /// variables. Two seeds never give different answers, but the search
        /// path differs, so the time does, and one seed can answer `unknown`
        /// at a limit another stays within.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Decide each check with two searches on two threads, returning
        /// the first answer; each gets half the memory budget and its own
        /// decision and pivot limits. Needs two threads, so it cannot be
        /// given with `--threads 1`.
        #[arg(long)]
        race: bool,
        /// Threads a check may use; one by default. With two or more, a plan
        /// may race the congruence modes on inputs where that pays.
        #[arg(long)]
        threads: Option<NonZeroUsize>,
        /// Whether each check's search settings come from the class of its
        /// assertions, and lowering shares identical integer `ite` terms and
        /// folds constant comparisons; on by default. `off` runs every check
        /// with the search the other flags give and lowers each term as
        /// written, for comparing the two.
        #[arg(long, value_enum, hide = true)]
        plan: Option<SmtPlanMode>,
        /// Write each check's dense certificate, format `smt-check.le.v1`,
        /// to `DIR/check-N.dense`, numbering checks from zero; `DIR` must
        /// already exist. Encoding each into a reused memory buffer is timed
        /// as `emit_ns` on the `--check-time` line, and the files are written
        /// after that clock stops.
        #[arg(long, value_name = "DIR")]
        dense_out: Option<PathBuf>,
    },
}

/// Values of `ergodis smt --plan`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum SmtPlanMode {
    On,
    Off,
}

/// Values of `ergodis smt --congruence`.
#[derive(Clone, Copy, Debug, ValueEnum)]
enum SmtCongruence {
    /// At each complete Boolean assignment.
    Complete,
    /// After every propagation fixpoint, keeping the closure across checks.
    Early,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HallInput {
    left_count: u32,
    right_count: u32,
    edges: Vec<[u32; 2]>,
}

impl HallInput {
    fn into_graph(self) -> Result<DenseHallGraph> {
        DenseHallGraph::new(
            self.left_count,
            self.right_count,
            self.edges.into_iter().map(|edge| (edge[0], edge[1])),
        )
        .context("invalid Hall restriction graph")
    }
}

#[derive(Debug, Serialize)]
struct HallOutput {
    saturated: bool,
    cardinality: u32,
    deficiency: u32,
    matching: Vec<Option<u32>>,
    deficient_left: Vec<u32>,
    deficient_right: Vec<u32>,
}

fn default_candidate_budget() -> u64 {
    1 << 20
}

fn default_witness_node_budget() -> u64 {
    1 << 20
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EncoderSpec {
    name: String,
    columns: Vec<u8>,
    target_coordinate: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferInput {
    field: FieldSpec,
    base_prime: u8,
    inner_encoders: Vec<EncoderSpec>,
    outer_functional_dual_basis: MatrixSpec,
    target_block: usize,
    #[serde(default = "default_candidate_budget")]
    candidate_budget: u64,
    #[serde(default = "default_candidate_budget")]
    outer_functional_budget: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferSubspaceInput {
    field: FieldSpec,
    base_prime: u8,
    columns: Vec<u8>,
    target_coordinates: Vec<usize>,
    target_normalization: MatrixSpec,
    outer_functional_dual_basis: MatrixSpec,
    target_block: usize,
    #[serde(default = "default_candidate_budget")]
    ordinary_candidate_budget: u64,
    #[serde(default = "default_candidate_budget")]
    target_candidate_budget: u64,
    #[serde(default = "default_candidate_budget")]
    outer_functional_budget: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TowerLevelSpec {
    outer_blocks: Vec<MatrixSpec>,
    target_block: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferTowerInput {
    field: FieldSpec,
    base_prime: u8,
    columns: Vec<u8>,
    target_coordinates: Vec<usize>,
    target_normalization: MatrixSpec,
    levels: Vec<TowerLevelSpec>,
    final_label: MatrixSpec,
    #[serde(default = "default_candidate_budget")]
    ordinary_candidate_budget: u64,
    #[serde(default = "default_candidate_budget")]
    target_candidate_budget: u64,
    #[serde(default = "default_witness_node_budget")]
    witness_node_budget: u64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum ApplicationInput {
    CephXor {
        coordinate_count: usize,
        #[serde(default)]
        layers: Vec<CephLayerSpec>,
        #[serde(default)]
        patterns: Vec<String>,
        target: usize,
        unavailable: Vec<usize>,
        #[serde(default = "default_candidate_budget")]
        budget: u64,
        #[serde(default)]
        exact_reliability: bool,
        #[serde(default)]
        resource_of_coordinate: Option<Vec<u8>>,
        #[serde(default)]
        capacities: Option<Vec<u32>>,
        #[serde(default)]
        demand_count: usize,
        #[serde(default = "default_candidate_budget_usize")]
        frontier_budget: usize,
    },
    AzureLrc {
        capacities: Vec<u32>,
        demand_count: usize,
    },
    RepairDag {
        capacities: Vec<u16>,
        tasks: Vec<RepairTaskSpec>,
        #[serde(default = "default_candidate_budget")]
        budget: u64,
    },
    QcLdpc {
        check_groups: usize,
        variable_groups: usize,
        lift: usize,
        shifts: Vec<Option<u16>>,
        objective: QcObjective,
        size: usize,
        #[serde(default)]
        maximum_odd_checks: usize,
        #[serde(default = "default_candidate_budget")]
        budget: u64,
    },
    VectorRepair {
        field: FieldSpec,
        generator: MatrixSpec,
        coordinate_nodes: Vec<u16>,
        target: MatrixSpec,
        #[serde(default = "default_candidate_budget_usize")]
        state_budget: usize,
    },
    GpuCheckpoint {
        data_shards: usize,
        shard_nodes: Vec<u16>,
        node_racks: Vec<u16>,
        failed_shards: Vec<usize>,
        replacement_nodes: Vec<u16>,
        capacities: Vec<u32>,
        #[serde(default = "default_candidate_budget")]
        option_budget: u64,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CephLayerSpec {
    parity: u8,
    data: Vec<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepairTaskSpec {
    predecessors: u64,
    loads: Vec<u16>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum QcObjective {
    Stopping,
    Trapping,
}

fn default_candidate_budget_usize() -> usize {
    1 << 20
}

#[derive(Debug, Serialize)]
struct LabelCostOutput {
    label: u8,
    cost: u32,
    coefficients: Vec<u8>,
}

#[derive(Debug, Serialize)]
struct BlockWitnessOutput {
    block: usize,
    label: u8,
    cost: u32,
    coefficients: Vec<u8>,
}

#[derive(Debug, Serialize)]
struct ZeroSectorWitnessOutput {
    target_coefficients: Vec<u8>,
    escaping_block: usize,
    inner_dual_coefficients: Vec<u8>,
}

#[derive(Debug, Serialize)]
struct AssociatedPairOutput {
    k_p: MatrixSpec,
    d_p: MatrixSpec,
    quotient_dimension: usize,
}

#[derive(Debug, Serialize)]
struct TransferAnalysisOutput {
    name: String,
    associated_pair: AssociatedPairOutput,
    relative_weight_hierarchy: Vec<u32>,
    recovery_cost: u32,
    inner_dual_distance: u32,
    scalar_escape_cost: u32,
    ordinary_costs: Vec<LabelCostOutput>,
    target_normalized_costs: Vec<LabelCostOutput>,
    zero_functional_cost: u32,
    nonzero_functional_cost: Option<u32>,
    gamma: u32,
    maximum_confined_radius: Option<u32>,
    rank_one_controls_all_recoverable_ranks: bool,
    winning_sector: &'static str,
    outer_functional_coefficients: Option<MatrixSpec>,
    block_labels: Vec<u8>,
    block_witnesses: Vec<BlockWitnessOutput>,
    zero_sector_witness: ZeroSectorWitnessOutput,
    candidates_examined: u64,
    outer_functionals_examined: u64,
}

#[derive(Debug, Serialize)]
struct TransferOutput {
    field: &'static str,
    base_field: &'static str,
    comparison: TransferComparisonOutput,
    analyses: Vec<TransferAnalysisOutput>,
}

#[derive(Debug, Serialize)]
struct TransferComparisonOutput {
    all_recovery_costs_equal: bool,
    all_inner_dual_distances_equal: bool,
    all_scalar_escape_costs_equal: bool,
    gamma_values_differ: bool,
}

#[derive(Debug, Serialize)]
struct MatrixLabelCostOutput {
    label: MatrixSpec,
    cost: u32,
    coefficients: MatrixSpec,
}

#[derive(Debug, Serialize)]
struct MatrixBlockWitnessOutput {
    block: usize,
    label: MatrixSpec,
    cost: u32,
    coefficients: MatrixSpec,
}

#[derive(Debug, Serialize)]
struct TransferSubspaceOutput {
    field: &'static str,
    base_field: &'static str,
    demand_dimension: usize,
    target_union_cost: u32,
    inner_dual_distance: u32,
    ordinary_costs: Vec<MatrixLabelCostOutput>,
    target_normalized_costs: Vec<MatrixLabelCostOutput>,
    zero_functional_cost: u32,
    nonzero_functional_cost: Option<u32>,
    gamma: u32,
    maximum_confined_radius: Option<u32>,
    winning_sector: &'static str,
    outer_functional_coefficients: Option<MatrixSpec>,
    block_witnesses: Vec<MatrixBlockWitnessOutput>,
    zero_target_coefficients: MatrixSpec,
    zero_escape_inner_dual_coefficients: Vec<u8>,
    ordinary_candidates_examined: u64,
    target_candidates_examined: u64,
    outer_functionals_examined: u64,
}

#[derive(Debug, Serialize)]
struct TowerWitnessOutput {
    label: MatrixSpec,
    cost: u32,
    target_normalized: bool,
    coefficient_witness: Option<MatrixSpec>,
    children: Vec<TowerWitnessOutput>,
}

#[derive(Debug, Serialize)]
struct TransferTowerOutput {
    field: &'static str,
    base_field: &'static str,
    demand_dimension: usize,
    target_union_cost: u32,
    levels: usize,
    final_label: MatrixSpec,
    cost: u32,
    witness_nodes: u64,
    witness: TowerWitnessOutput,
    ordinary_candidates_examined: u64,
    target_candidates_examined: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleInput {
    capacities: Vec<u32>,
    families: Vec<Vec<Vec<u32>>>,
    #[serde(default)]
    positive_grading: Option<Vec<u32>>,
}

#[derive(Debug, Serialize)]
struct ScheduleChoiceOutput {
    demand: u32,
    loads: Vec<u32>,
}

/// The limit that stopped a schedule search, named by its flag.
#[derive(Debug, Serialize)]
struct ScheduleRefusal {
    refused: &'static str,
    limit: u64,
}

#[derive(Debug, Serialize)]
struct ScheduleOutput {
    repaired_count: usize,
    complete: bool,
    assignment: Vec<ScheduleChoiceOutput>,
    unmatched_demands: Vec<u32>,
    total_loads: Vec<u64>,
    backend: &'static str,
    transitions_examined: u64,
    peak_pareto_states: u32,
}

fn read_input_bytes(path: &Path) -> Result<Vec<u8>> {
    if path == Path::new("-") {
        let mut bytes = Vec::new();
        io::stdin()
            .read_to_end(&mut bytes)
            .context("failed to read standard input")?;
        Ok(bytes)
    } else {
        std::fs::read(path).with_context(|| format!("failed to read input file {}", path.display()))
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let bytes = read_input_bytes(path)?;
    serde_json::from_slice(&bytes).context("invalid JSON input")
}

fn rules_cert(path: &Path, support: bool) -> Result<Value> {
    let raw = read_input_bytes(path)?;
    let source = ergodis_contract::rule_contract::decode_program(&raw)
        .map_err(|err| anyhow::anyhow!("invalid finite weighted-rule program: {err:?}"))?;
    let plan = ergodis_rules::WeightedRulePlan::new(source)
        .map_err(|err| anyhow::anyhow!("failed to compile weighted-rule plan: {err:?}"))?;
    let mut workspace = plan.workspace();
    let certificate = plan
        .certificate(&mut workspace)
        .map_err(|err| anyhow::anyhow!("failed to evaluate weighted-rule certificate: {err:?}"))?;
    plan.verify(&certificate)
        .map_err(|err| anyhow::anyhow!("certificate verification failed: {err:?}"))?;
    if support {
        let support_cert = plan
            .support_certificate(&workspace)
            .map_err(|err| anyhow::anyhow!("failed to build support certificate: {err:?}"))?;
        plan.verify_support(&support_cert)
            .map_err(|err| anyhow::anyhow!("support certificate verification failed: {err:?}"))?;
        serde_json::to_value(&support_cert).context("failed to serialize support certificate")
    } else {
        serde_json::to_value(&certificate).context("failed to serialize certificate")
    }
}

fn write_json<T: Serialize>(value: &T) -> Result<()> {
    serde_json::to_writer_pretty(io::stdout().lock(), value)
        .context("failed to write JSON output")?;
    println!();
    Ok(())
}

fn label_costs(entries: &[Option<CoefficientWitness>]) -> Vec<LabelCostOutput> {
    entries
        .iter()
        .enumerate()
        .filter_map(|(label, witness)| {
            witness.as_ref().map(|witness| LabelCostOutput {
                label: label as u8,
                cost: witness.cost,
                coefficients: witness.coefficients.to_vec(),
            })
        })
        .collect()
}

fn transfer(input: TransferInput) -> Result<TransferOutput> {
    if input.base_prime != 2 {
        bail!("the rank-one transfer front end currently requires base_prime 2");
    }
    match &input.field {
        FieldSpec::BinaryExtension { degree: 2, modulus } if modulus.as_slice() == [1, 1, 1] => {}
        _ => {
            bail!("the rank-one transfer front end currently requires GF(4) with modulus [1, 1, 1]")
        }
    }
    if input.inner_encoders.is_empty() {
        bail!("transfer input needs at least one inner encoder");
    }
    let functional_dual_basis = input
        .outer_functional_dual_basis
        .into_matrix_field::<Gf4>()?;
    let block_count = functional_dual_basis.cols();
    if block_count < 2 || input.target_block >= block_count {
        bail!("transfer needs at least two outer blocks and a valid target block");
    }
    let outer_functional_count = 4u64
        .checked_pow(
            u32::try_from(functional_dual_basis.rows())
                .context("outer functional-dual rank exceeds u32")?,
        )
        .context("outer functional enumeration count overflow")?;
    if outer_functional_count > input.outer_functional_budget {
        bail!(
            "outer functional enumeration needs {outer_functional_count} candidates but the budget is {}",
            input.outer_functional_budget
        );
    }

    let mut analyses = Vec::with_capacity(input.inner_encoders.len());
    for encoder in input.inner_encoders {
        let profile = compile_binary_rank_one::<Gf4>(
            &encoder.columns,
            encoder.target_coordinate,
            input.candidate_budget,
        )
        .with_context(|| format!("failed to compile inner encoder '{}'", encoder.name))?;
        let inner_dual = profile
            .inner_dual()
            .context("the current transfer front end requires a nontrivial inner dual")?;
        let (ordinary, target) = profile.cost_tables::<Gf4>()?;
        let answer = confinement_by_generators_field::<Gf4>(
            &functional_dual_basis,
            block_count,
            &ordinary,
            &target,
            input.target_block,
            inner_dual.cost,
        )?;
        let mut block_witnesses = Vec::new();
        if answer.sector == ConfinementSector::Nonzero {
            for (block, label) in answer.block_labels.iter().enumerate() {
                let label = label.as_slice()[0];
                let table = if block == input.target_block {
                    profile.target_normalized()
                } else {
                    profile.ordinary()
                };
                let witness = table[label as usize]
                    .as_ref()
                    .context("winning block label has no compiled coefficient witness")?;
                block_witnesses.push(BlockWitnessOutput {
                    block,
                    label,
                    cost: witness.cost,
                    coefficients: witness.coefficients.to_vec(),
                });
            }
        }
        let target_zero = profile.target_normalized()[0]
            .as_ref()
            .context("target zero label has no recovery witness")?;
        let escaping_block = (0..block_count)
            .find(|&block| block != input.target_block)
            .expect("block count was checked above");
        let scalar_escape_cost = profile
            .recovery_cost()
            .checked_add(inner_dual.cost)
            .context("scalar escape cost overflow")?;
        if answer.zero_cost != scalar_escape_cost {
            bail!("internal zero-sector cost mismatch");
        }
        analyses.push(TransferAnalysisOutput {
            name: encoder.name,
            associated_pair: AssociatedPairOutput {
                k_p: MatrixSpec::from_matrix(profile.k_p()),
                d_p: MatrixSpec::from_matrix(profile.d_p()),
                quotient_dimension: profile.quotient_dimension(),
            },
            relative_weight_hierarchy: vec![profile.recovery_cost()],
            recovery_cost: profile.recovery_cost(),
            inner_dual_distance: inner_dual.cost,
            scalar_escape_cost,
            ordinary_costs: label_costs(profile.ordinary()),
            target_normalized_costs: label_costs(profile.target_normalized()),
            zero_functional_cost: answer.zero_cost,
            nonzero_functional_cost: answer.nonzero_cost,
            gamma: answer.cost,
            maximum_confined_radius: answer.cost.checked_sub(1),
            rank_one_controls_all_recoverable_ranks: profile.quotient_dimension() == 1,
            winning_sector: match answer.sector {
                ConfinementSector::Zero => "zero",
                ConfinementSector::Nonzero => "nonzero",
            },
            outer_functional_coefficients: answer
                .functional_coefficients
                .as_ref()
                .map(MatrixSpec::from_matrix),
            block_labels: answer
                .block_labels
                .iter()
                .map(|label| label.as_slice()[0])
                .collect(),
            block_witnesses,
            zero_sector_witness: ZeroSectorWitnessOutput {
                target_coefficients: target_zero.coefficients.to_vec(),
                escaping_block,
                inner_dual_coefficients: inner_dual.coefficients.to_vec(),
            },
            candidates_examined: profile.candidates_examined(),
            outer_functionals_examined: answer.transitions,
        });
    }
    let first = &analyses[0];
    let comparison = TransferComparisonOutput {
        all_recovery_costs_equal: analyses
            .iter()
            .all(|analysis| analysis.recovery_cost == first.recovery_cost),
        all_inner_dual_distances_equal: analyses
            .iter()
            .all(|analysis| analysis.inner_dual_distance == first.inner_dual_distance),
        all_scalar_escape_costs_equal: analyses
            .iter()
            .all(|analysis| analysis.scalar_escape_cost == first.scalar_escape_cost),
        gamma_values_differ: analyses
            .iter()
            .any(|analysis| analysis.gamma != first.gamma),
    };
    Ok(TransferOutput {
        field: "GF(4) = GF(2)[a]/(a^2+a+1)",
        base_field: "GF(2)",
        comparison,
        analyses,
    })
}

fn matrix_label_costs(entries: &[MatrixCoefficientWitness]) -> Vec<MatrixLabelCostOutput> {
    entries
        .iter()
        .map(|entry| MatrixLabelCostOutput {
            label: MatrixSpec::from_matrix(&entry.label),
            cost: entry.cost,
            coefficients: MatrixSpec::from_matrix(&entry.coefficients),
        })
        .collect()
}

fn transfer_subspace(input: TransferSubspaceInput) -> Result<TransferSubspaceOutput> {
    if input.base_prime != 2 {
        bail!("the target-subspace front end currently requires base_prime 2");
    }
    match &input.field {
        FieldSpec::BinaryExtension { degree: 2, modulus } if modulus.as_slice() == [1, 1, 1] => {}
        _ => bail!("the target-subspace front end currently requires GF(4) with modulus [1, 1, 1]"),
    }
    let normalization = input.target_normalization.into_matrix_field::<Prime<2>>()?;
    let profile = compile_binary_target_subspace::<Gf4>(
        &input.columns,
        &input.target_coordinates,
        &normalization,
        input.ordinary_candidate_budget,
        input.target_candidate_budget,
    )?;
    let inner_dual = profile
        .inner_dual()
        .context("the current target-subspace front end requires a nontrivial inner dual")?;
    let functional_dual_basis = input
        .outer_functional_dual_basis
        .into_matrix_field::<Gf4>()?;
    let block_count = functional_dual_basis.cols();
    if block_count < 2 || input.target_block >= block_count {
        bail!("transfer needs at least two outer blocks and a valid target block");
    }
    let outer_exponent = functional_dual_basis
        .rows()
        .checked_mul(profile.demand_dimension())
        .context("outer functional enumeration exponent overflow")?;
    let outer_functional_count = 4u64
        .checked_pow(u32::try_from(outer_exponent).context("outer exponent exceeds u32")?)
        .context("outer functional enumeration count overflow")?;
    if outer_functional_count > input.outer_functional_budget {
        bail!(
            "outer functional enumeration needs {outer_functional_count} candidates but the budget is {}",
            input.outer_functional_budget
        );
    }
    let (ordinary, target) = profile.cost_tables::<Gf4>()?;
    let answer = confinement_by_generators_field::<Gf4>(
        &functional_dual_basis,
        block_count,
        &ordinary,
        &target,
        input.target_block,
        inner_dual.cost,
    )?;
    let mut block_witnesses = Vec::new();
    if answer.sector == ConfinementSector::Nonzero {
        for (block, label) in answer.block_labels.iter().enumerate() {
            let entries = if block == input.target_block {
                profile.target_normalized()
            } else {
                profile.ordinary()
            };
            let witness = entries
                .iter()
                .find(|entry| entry.label == *label)
                .context("winning block label has no coefficient witness")?;
            block_witnesses.push(MatrixBlockWitnessOutput {
                block,
                label: MatrixSpec::from_matrix(label),
                cost: witness.cost,
                coefficients: MatrixSpec::from_matrix(&witness.coefficients),
            });
        }
    }
    let target_zero = profile
        .target_normalized()
        .iter()
        .find(|entry| entry.label.as_slice().iter().all(|&value| value == 0))
        .context("zero target label has no coefficient witness")?;
    Ok(TransferSubspaceOutput {
        field: "GF(4) = GF(2)[a]/(a^2+a+1)",
        base_field: "GF(2)",
        demand_dimension: profile.demand_dimension(),
        target_union_cost: profile.target_union_cost(),
        inner_dual_distance: inner_dual.cost,
        ordinary_costs: matrix_label_costs(profile.ordinary()),
        target_normalized_costs: matrix_label_costs(profile.target_normalized()),
        zero_functional_cost: answer.zero_cost,
        nonzero_functional_cost: answer.nonzero_cost,
        gamma: answer.cost,
        maximum_confined_radius: answer.cost.checked_sub(1),
        winning_sector: match answer.sector {
            ConfinementSector::Zero => "zero",
            ConfinementSector::Nonzero => "nonzero",
        },
        outer_functional_coefficients: answer
            .functional_coefficients
            .as_ref()
            .map(MatrixSpec::from_matrix),
        block_witnesses,
        zero_target_coefficients: MatrixSpec::from_matrix(&target_zero.coefficients),
        zero_escape_inner_dual_coefficients: inner_dual.coefficients.to_vec(),
        ordinary_candidates_examined: profile.ordinary_candidates_examined(),
        target_candidates_examined: profile.target_candidates_examined(),
        outer_functionals_examined: answer.transitions,
    })
}

fn tower_witness_output(
    profile: &ergodis::BinaryTargetProfile,
    witness: &TowerWitness,
) -> Result<TowerWitnessOutput> {
    let coefficient_witness = if witness.children.is_empty() {
        let entries = if witness.target_normalized {
            profile.target_normalized()
        } else {
            profile.ordinary()
        };
        let entry = entries
            .iter()
            .find(|entry| entry.label == witness.label)
            .context("tower leaf label has no coefficient witness")?;
        if entry.cost != witness.cost {
            bail!("tower leaf cost does not match its coefficient witness");
        }
        Some(MatrixSpec::from_matrix(&entry.coefficients))
    } else {
        None
    };
    let children = witness
        .children
        .iter()
        .map(|child| tower_witness_output(profile, child))
        .collect::<Result<Vec<_>>>()?;
    Ok(TowerWitnessOutput {
        label: MatrixSpec::from_matrix(&witness.label),
        cost: witness.cost,
        target_normalized: witness.target_normalized,
        coefficient_witness,
        children,
    })
}

fn transfer_tower(input: TransferTowerInput, parallel: bool) -> Result<TransferTowerOutput> {
    if input.base_prime != 2 {
        bail!("the represented-tower front end currently requires base_prime 2");
    }
    match &input.field {
        FieldSpec::BinaryExtension { degree: 2, modulus } if modulus.as_slice() == [1, 1, 1] => {}
        _ => {
            bail!("the represented-tower front end currently requires GF(4) with modulus [1, 1, 1]")
        }
    }
    if input.levels.is_empty() {
        bail!("the represented tower needs at least one outer level");
    }
    let normalization = input.target_normalization.into_matrix_field::<Prime<2>>()?;
    let profile = compile_binary_target_subspace::<Gf4>(
        &input.columns,
        &input.target_coordinates,
        &normalization,
        input.ordinary_candidate_budget,
        input.target_candidate_budget,
    )?;
    let (ordinary, target) = profile.cost_tables::<Gf4>()?;
    let levels = input
        .levels
        .into_iter()
        .map(|level| {
            let outer_blocks = level
                .outer_blocks
                .into_iter()
                .map(MatrixSpec::into_matrix_field::<Gf4>)
                .collect::<Result<Vec<_>>>()?
                .into_boxed_slice();
            Ok(TowerLevel {
                outer_blocks,
                target_block: level.target_block,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let tower = if parallel {
        #[cfg(feature = "parallel")]
        {
            CompositionTower::compile_parallel_field::<Gf4>(&ordinary, &target, &levels)?
        }
        #[cfg(not(feature = "parallel"))]
        {
            bail!("parallel execution requires building ergodis with --features parallel")
        }
    } else {
        CompositionTower::compile_field::<Gf4>(&ordinary, &target, &levels)?
    };
    let final_label = input.final_label.into_matrix_field::<Gf4>()?;
    let answer = tower
        .answer_target_field::<Gf4>(&final_label, input.witness_node_budget)?
        .context("the requested final tower label is infeasible")?;
    let witness = tower_witness_output(&profile, &answer.witness)?;
    Ok(TransferTowerOutput {
        field: "GF(4) = GF(2)[a]/(a^2+a+1)",
        base_field: "GF(2)",
        demand_dimension: profile.demand_dimension(),
        target_union_cost: profile.target_union_cost(),
        levels: levels.len(),
        final_label: MatrixSpec::from_matrix(&final_label),
        cost: answer.cost,
        witness_nodes: answer.witness_nodes,
        witness,
        ordinary_candidates_examined: profile.ordinary_candidates_examined(),
        target_candidates_examined: profile.target_candidates_examined(),
    })
}

fn schedule(
    input: ScheduleInput,
    parallel: bool,
    limits: ScheduleLimits,
) -> Result<Result<ScheduleOutput, ScheduleRefusal>> {
    let problem = match input.positive_grading {
        Some(weights) => WeightedRepairProblem::from_families_with_positive_grading(
            &input.capacities,
            &input.families,
            &weights,
        ),
        None => WeightedRepairProblem::from_families(&input.capacities, &input.families),
    }
    .context("failed to compile repair scheduler")?;
    let backend = match problem.recommended_backend() {
        WeightedSchedulerBackend::SparsePareto => "sparse-pareto",
        WeightedSchedulerBackend::DenseLattice => "dense-lattice",
    };
    let mut workspace = WeightedRepairWorkspace::new();
    let answer = if parallel {
        #[cfg(feature = "parallel")]
        {
            problem.solve_adaptive_parallel_limited_with_workspace(&mut workspace, limits)
        }
        #[cfg(not(feature = "parallel"))]
        {
            bail!("parallel execution requires building ergodis with --features parallel")
        }
    } else {
        problem.solve_adaptive_limited_with_workspace(&mut workspace, limits)
    };
    let refusal = |refused, limit| Ok(Err(ScheduleRefusal { refused, limit }));
    let answer = match answer {
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::Work,
            limit,
        })) => return refusal("max-transitions", limit),
        Err(SchedulerError::Refused(Refusal::Capacity {
            resource: Resource::WallTime,
            limit,
        })) => return refusal("timeout", limit),
        answer => answer.context("failed to solve repair scheduler")?,
    };
    Ok(Ok(ScheduleOutput {
        repaired_count: answer.repaired_count(),
        complete: answer.complete(),
        assignment: answer
            .assignment
            .iter()
            .map(|choice| ScheduleChoiceOutput {
                demand: choice.demand,
                loads: choice.loads.to_vec(),
            })
            .collect(),
        unmatched_demands: answer.unmatched_demands.to_vec(),
        total_loads: answer.total_loads.to_vec(),
        backend,
        transitions_examined: answer.transitions_examined,
        peak_pareto_states: answer.peak_pareto_states,
    }))
}

fn application_schedule_output(problem: WeightedRepairProblem) -> Result<Value> {
    let backend = match problem.recommended_backend() {
        WeightedSchedulerBackend::SparsePareto => "sparse-pareto",
        WeightedSchedulerBackend::DenseLattice => "dense-lattice",
    };
    let answer = problem
        .solve_adaptive()
        .context("failed to solve application scheduler")?;
    Ok(json!({
        "repaired_count": answer.repaired_count(),
        "complete": answer.complete(),
        "assignment": answer.assignment.iter().map(|choice| json!({
            "demand": choice.demand,
            "loads": choice.loads,
        })).collect::<Vec<_>>(),
        "unmatched_demands": answer.unmatched_demands,
        "total_loads": answer.total_loads,
        "backend": backend,
        "transitions_examined": answer.transitions_examined,
        "peak_pareto_states": answer.peak_pareto_states,
    }))
}

fn node_span_output<F: FiniteField>(
    generator: MatrixSpec,
    coordinate_nodes: Vec<u16>,
    target: MatrixSpec,
    state_budget: usize,
) -> Result<Value> {
    let generator = generator.into_matrix_field::<F>()?;
    let target = target.into_matrix_field::<F>()?;
    let answer =
        minimum_node_span_repair::<F>(&generator, &coordinate_nodes, &target, state_budget)?;
    Ok(match answer {
        Some(answer) => json!({
            "feasible": true,
            "node_cost": answer.node_cost,
            "nodes": answer.nodes,
            "generated_spans": answer.generated_spans,
            "transitions": answer.transitions,
        }),
        None => json!({"feasible": false}),
    })
}

fn application(input: ApplicationInput) -> Result<Value> {
    match input {
        ApplicationInput::CephXor {
            coordinate_count,
            layers,
            patterns,
            target,
            unavailable,
            budget,
            exact_reliability,
            resource_of_coordinate,
            capacities,
            demand_count,
            frontier_budget,
        } => {
            if layers.is_empty() == patterns.is_empty() {
                bail!("declare exactly one of Ceph 'layers' or 'patterns'");
            }
            let layers: Vec<_> = if patterns.is_empty() {
                layers
                    .into_iter()
                    .map(|layer| CephXorLayer {
                        parity: layer.parity,
                        data: layer.data.into_boxed_slice(),
                    })
                    .collect()
            } else {
                parse_ceph_xor_layers(coordinate_count, &patterns)?
            };
            match (resource_of_coordinate, capacities) {
                (None, None) if !exact_reliability => {
                    let answer = ceph_xor_repair_supports(
                        coordinate_count,
                        &layers,
                        target,
                        &unavailable,
                        budget,
                    )?;
                    Ok(json!({
                        "application": "ceph-recursive-lrc",
                        "supports": answer.supports,
                        "closure_rounds": answer.closure_rounds,
                        "combinations_examined": answer.combinations_examined,
                    }))
                }
                (resources, capacities) => {
                    if resources.is_some() != capacities.is_some() {
                        bail!("resource_of_coordinate and capacities must be supplied together");
                    }
                    let node_budget = usize::try_from(budget)
                        .context("Ceph compressed node budget does not fit usize")?;
                    let mut family = ceph_xor_repair_family(
                        coordinate_count,
                        &layers,
                        target,
                        &unavailable,
                        node_budget,
                    )?;
                    let reliability = exact_reliability
                        .then(|| family.reliability_polynomial())
                        .transpose()?
                        .map(|polynomial| {
                            json!({
                                "variable_count": polynomial.variable_count(),
                                "success_counts_by_available": polynomial
                                    .success_counts_by_available
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>(),
                            })
                        });
                    let scheduling = resources
                        .zip(capacities)
                        .map(|(resources, capacities)| -> Result<Value> {
                            let aggregated = family.aggregate_for_scheduler(
                                &resources,
                                &capacities,
                                demand_count,
                                frontier_budget,
                            )?;
                            let answer = aggregated.problem.solve_adaptive()?;
                            let options = aggregated
                                .options
                                .iter()
                                .map(|option| {
                                    json!({
                                        "loads": option.loads,
                                        "representative_support": option.representative_support,
                                    })
                                })
                                .collect::<Vec<_>>();
                            let assignment = answer
                                .assignment
                                .iter()
                                .map(|choice| {
                                    json!({
                                        "demand": choice.demand,
                                        "loads": choice.loads,
                                        "representative_support": aggregated
                                            .representative_support(&choice.loads),
                                    })
                                })
                                .collect::<Vec<_>>();
                            Ok(json!({
                                "aggregate_options": options,
                                "repaired_count": answer.repaired_count(),
                                "complete": answer.complete(),
                                "assignment": assignment,
                                "total_loads": answer.total_loads,
                                "transitions_examined": answer.transitions_examined,
                                "peak_pareto_states": answer.peak_pareto_states,
                            }))
                        })
                        .transpose()?;
                    Ok(json!({
                        "application": "ceph-recursive-lrc-compressed",
                        "reliability": reliability,
                        "scheduling": scheduling,
                    }))
                }
            }
        }
        ApplicationInput::AzureLrc {
            capacities,
            demand_count,
        } => {
            let capacities: [u32; 9] = capacities
                .try_into()
                .map_err(|_| anyhow::anyhow!("Azure LRC needs nine upgrade-domain capacities"))?;
            let answer = azure_lrc_12_2_2_counted(&capacities, demand_count);
            Ok(json!({
                "application": "azure-lrc-12-2-2",
                "backend": "counted-load-types",
                "repaired_count": answer.repaired_count,
                "complete": answer.repaired_count == demand_count as u64,
                "mode_counts": answer.mode_counts,
                "total_loads": answer.total_loads,
                "totals_checked": answer.totals_checked,
            }))
        }
        ApplicationInput::RepairDag {
            capacities,
            tasks,
            budget,
        } => {
            let tasks: Vec<_> = tasks
                .into_iter()
                .map(|task| RepairTask {
                    predecessors: task.predecessors,
                    loads: task.loads.into_boxed_slice(),
                })
                .collect();
            let answer = schedule_repair_dag(&capacities, &tasks, budget)?;
            Ok(json!({
                "application": "full-node-repair-dag",
                "slots": answer.slots,
                "task_batches": answer.task_batches,
                "states_examined": answer.states_examined,
            }))
        }
        ApplicationInput::QcLdpc {
            check_groups,
            variable_groups,
            lift,
            shifts,
            objective,
            size,
            maximum_odd_checks,
            budget,
        } => {
            let code = QcLdpcCode::new(check_groups, variable_groups, lift, shifts)?;
            let answer = match objective {
                QcObjective::Stopping => code.find_stopping_set(size, budget)?,
                QcObjective::Trapping => {
                    code.find_trapping_set(size, maximum_odd_checks, budget)?
                }
            };
            Ok(match answer {
                Some(answer) => json!({
                    "application": "qc-ldpc",
                    "found": true,
                    "variables": answer.variables,
                    "odd_checks": answer.odd_checks,
                    "candidates_examined": answer.candidates_examined,
                    "cyclic_normalization_factor": answer.cyclic_normalization_factor,
                }),
                None => json!({"application": "qc-ldpc", "found": false}),
            })
        }
        ApplicationInput::VectorRepair {
            field,
            generator,
            coordinate_nodes,
            target,
            state_budget,
        } => match field {
            FieldSpec::Prime { order: 2 } => {
                node_span_output::<Prime<2>>(generator, coordinate_nodes, target, state_budget)
            }
            FieldSpec::Prime { order: 3 } => {
                node_span_output::<Prime<3>>(generator, coordinate_nodes, target, state_budget)
            }
            FieldSpec::Prime { order: 5 } => {
                node_span_output::<Prime<5>>(generator, coordinate_nodes, target, state_budget)
            }
            FieldSpec::Prime { order: 7 } => {
                node_span_output::<Prime<7>>(generator, coordinate_nodes, target, state_budget)
            }
            FieldSpec::Prime { order: 11 } => {
                node_span_output::<Prime<11>>(generator, coordinate_nodes, target, state_budget)
            }
            FieldSpec::Prime { order: 13 } => {
                node_span_output::<Prime<13>>(generator, coordinate_nodes, target, state_budget)
            }
            FieldSpec::BinaryExtension { degree: 2, modulus }
                if modulus.as_slice() == [1, 1, 1] =>
            {
                node_span_output::<Gf4>(generator, coordinate_nodes, target, state_budget)
            }
            unsupported => bail!("unsupported vector-repair field {unsupported:?}"),
        },
        ApplicationInput::GpuCheckpoint {
            data_shards,
            shard_nodes,
            node_racks,
            failed_shards,
            replacement_nodes,
            capacities,
            option_budget,
        } => {
            let common_rack = replacement_nodes
                .first()
                .and_then(|&node| node_racks.get(usize::from(node)))
                .copied();
            let one_replacement_rack = replacement_nodes.is_empty()
                || common_rack.is_some_and(|rack| {
                    replacement_nodes
                        .iter()
                        .all(|&node| node_racks.get(usize::from(node)).copied() == Some(rack))
                });
            let all_helpers_remote = shard_nodes.iter().enumerate().all(|(shard, node)| {
                failed_shards.contains(&shard) || !replacement_nodes.contains(node)
            });
            if capacities.len() == node_racks.len() + 2
                && one_replacement_rack
                && all_helpers_remote
            {
                let node_count = node_racks.len();
                if let Some(answer) = gpu_checkpoint_mds_same_rack_recovery(
                    data_shards,
                    &shard_nodes,
                    &node_racks,
                    &failed_shards,
                    &replacement_nodes,
                    GpuCheckpointCapacities {
                        nodes: &capacities[..node_count],
                        same_rack: capacities[node_count],
                        cross_rack: capacities[node_count + 1],
                    },
                )? {
                    let mut helper_shards = Vec::with_capacity(answer.failure_count as usize);
                    for failure in 0..answer.failure_count as usize {
                        let mut helpers = Vec::with_capacity(answer.data_shards as usize);
                        for slot in 0..answer.data_shards as usize {
                            let Some(shard) = answer.helper_shard(failure, slot) else {
                                bail!("compiled GPU-checkpoint witness is incomplete");
                            };
                            helpers.push(shard);
                        }
                        helper_shards.push(helpers);
                    }
                    return Ok(json!({
                        "application": "gpu-checkpoint-mds",
                        "backend": "aggregate-capacity-cyclic-witness",
                        "complete": true,
                        "repaired_count": answer.failure_count,
                        "helper_shards": helper_shards,
                        "node_loads": answer.node_loads,
                        "same_rack_load": answer.same_rack_load,
                        "cross_rack_load": answer.cross_rack_load,
                        "assignments": answer.assignments,
                    }));
                }
            }
            application_schedule_output(gpu_checkpoint_mds_recovery(
                data_shards,
                &shard_nodes,
                &node_racks,
                &failed_shards,
                &replacement_nodes,
                &capacities,
                option_budget,
            )?)
        }
    }
}

fn run_with_threads<T: Send>(
    parallel: bool,
    threads: Option<NonZeroUsize>,
    operation: impl FnOnce() -> Result<T> + Send,
) -> Result<T> {
    if !parallel {
        return operation();
    }
    #[cfg(feature = "parallel")]
    {
        let threads = threads.map_or_else(
            || std::thread::available_parallelism().map_or(1, NonZeroUsize::get),
            NonZeroUsize::get,
        );
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .context("failed to create parallel worker pool")?
            .install(operation)
    }
    #[cfg(not(feature = "parallel"))]
    {
        let _ = threads;
        bail!("parallel execution requires building ergodis with --features parallel")
    }
}

fn hall(input: HallInput, certificate: Option<&Path>) -> Result<HallOutput> {
    let graph = input.into_graph()?;
    let mut workspace = HallWorkspace::new(graph.left_count(), graph.right_count())
        .context("failed to allocate Hall workspace")?;
    let result = solve_hall(&graph, &mut workspace).context("Hall solve failed")?;
    if let Some(path) = certificate {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("failed to create Hall certificate {}", path.display()))?;
        let mut writer = BufWriter::new(file);
        result
            .write_certificate(&mut writer)
            .context("failed to stream Hall certificate")?;
        writer.flush().context("failed to flush Hall certificate")?;
    }
    Ok(HallOutput {
        saturated: result.is_saturated(),
        cardinality: result.cardinality(),
        deficiency: result.deficiency(),
        matching: (0..graph.left_count())
            .map(|left| result.matched_right(left))
            .collect(),
        deficient_left: (0..graph.left_count())
            .filter(|&left| result.deficient_left_contains(left))
            .collect(),
        deficient_right: (0..graph.right_count())
            .filter(|&right| result.deficient_right_contains(right))
            .collect(),
    })
}

fn verify_hall(input: HallInput, certificate: &Path) -> Result<Value> {
    let graph = input.into_graph()?;
    let file = File::open(certificate)
        .with_context(|| format!("failed to open Hall certificate {}", certificate.display()))?;
    verify_hall_certificate(&graph, BufReader::new(file))
        .context("Hall certificate replay failed")?;
    Ok(json!({"verified": true}))
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::BenchKernels(args) => {
            bench_kernels::run(args);
            Ok(())
        }
        Command::BinaryLinearDistance(args) => binary_linear_distance::run(args),
        Command::CssDistance(args) => css_distance_native::run(args),
        #[cfg(feature = "parallel")]
        Command::CssDistanceRandom(args) => css_distance_random::run(args),
        Command::CssDistanceShardLedger(args) => css_distance_shard_ledger::run(args),
        Command::CssAutomorphism(args) => css_automorphism_adapter::run(args),
        Command::CssIsomorphism(args) => css_isomorphism_adapter::run(args),
        Command::Compose {
            input,
            parallel,
            threads,
        } => {
            let input = read_json(&input)?;
            write_json(&run_with_threads(parallel, threads, || {
                compose(input, parallel)
            })?)
        }
        Command::Transfer { input } => {
            let input = read_json(&input)?;
            write_json(&transfer(input)?)
        }
        Command::TransferSubspace { input } => {
            let input = read_json(&input)?;
            write_json(&transfer_subspace(input)?)
        }
        Command::TransferTower {
            input,
            parallel,
            threads,
        } => {
            let input = read_json(&input)?;
            write_json(&run_with_threads(parallel, threads, || {
                transfer_tower(input, parallel)
            })?)
        }
        Command::Schedule {
            input,
            parallel,
            threads,
            max_transitions,
            timeout,
        } => {
            let limits = ScheduleLimits {
                max_transitions: max_transitions.unwrap_or(u64::MAX),
                timeout: timeout_seconds(timeout)?,
            };
            let input = read_json(&input)?;
            match run_with_threads(parallel, threads, || schedule(input, parallel, limits))? {
                Ok(output) => write_json(&output),
                Err(refusal) => {
                    write_json(&refusal)?;
                    bail!(
                        "the schedule search stopped at its --{} limit",
                        refusal.refused
                    )
                }
            }
        }
        Command::DemoApp { input } => {
            let input = read_json(&input)?;
            write_json(&application(input)?)
        }
        Command::Hall { input, certificate } => {
            let input = read_json(&input)?;
            write_json(&hall(input, certificate.as_deref())?)
        }
        Command::VerifyHall { input, certificate } => {
            let input = read_json(&input)?;
            write_json(&verify_hall(input, &certificate)?)
        }
        Command::RulesCert { input, support } => write_json(&rules_cert(&input, support)?),
        Command::Smt {
            input,
            timeout,
            no_check,
            check_time,
            work,
            congruence,
            seed,
            race,
            threads,
            plan,
            dense_out,
        } => {
            let script = read_text(&input)?;
            // The script is hashed only for dense output.
            let dense_out = match dense_out {
                Some(dir) => {
                    if !dir.is_dir() {
                        anyhow::bail!("--dense-out {} is not an existing directory", dir.display());
                    }
                    let source = ergodis::smt_dense::SmtScriptSource::new(script.as_bytes());
                    Some((dir, source))
                }
                None => None,
            };
            let (mut dense, mut emit_ns, mut dense_error) = (Vec::new(), 0u64, None);
            let timeout = timeout_seconds(timeout)?;
            let mut options =
                ergodis_ufidl::SmtOptions::new(ergodis_ufidl::SolveLimits::governed(timeout));
            options.checking = !no_check;
            options.timing = check_time;
            options.search.seed = seed;
            options.race = race;
            if race && threads.is_some_and(|t| t.get() < 2) {
                anyhow::bail!("--race runs two threads, so it needs --threads 2 or more");
            }
            options.parallel = threads.is_some_and(|t| t.get() >= 2);
            let on = plan != Some(SmtPlanMode::Off);
            options.routing = on;
            options.simplify = on;
            options.pinned_congruence = congruence.is_some();
            options.search.congruence = match congruence {
                None | Some(SmtCongruence::Complete) => ergodis_ufidl::CongruenceMode::Complete,
                Some(SmtCongruence::Early) => ergodis_ufidl::CongruenceMode::Early,
            };
            // The times of every check, and the race and work of the latest.
            let mut total = ergodis_ufidl::SmtTimes::default();
            let (mut last_race, mut last_work) = (None, None);
            let result =
                ergodis_ufidl::SmtSession::new(options).run_script_with(&script, &mut |check| {
                    total.solve_ns += check.times.solve_ns;
                    total.check_ns += check.times.check_ns;
                    // The command line prints no race line for a rejected
                    // answer, as it always has.
                    last_race = check.race.filter(|_| check.answer.is_ok());
                    if work {
                        last_work = check
                            .result
                            .map(|res| (ergodis_ufidl::SmtWork::of(res), check.plan));
                    }
                    if let (Some((dir, source)), None) = (&dense_out, &dense_error) {
                        let emitted = emit_dense(source, check, &mut dense);
                        dense_error = emitted
                            .and_then(|ns| {
                                emit_ns += ns;
                                let path = dir.join(format!("check-{}.dense", check.index));
                                std::fs::write(&path, &dense)
                                    .with_context(|| format!("Failed to write {}", path.display()))
                            })
                            .err();
                    }
                });
            if let Some(e) = dense_error {
                return Err(e);
            }
            if check_time {
                let emit = dense_out.map(|_| format!(" emit_ns={emit_ns}"));
                eprintln!(
                    "solve_ns={} check_ns={}{}",
                    total.solve_ns,
                    total.check_ns,
                    emit.unwrap_or_default()
                );
                // The latest check's race alone; the line above is the
                // session's total.
                if let Some(r) = last_race {
                    let [first, second] = r.arms;
                    eprintln!(
                        "race answered={:?} thread_ns={} first_decisions={} first_pivots={} \
                         second_decisions={} second_pivots={}",
                        r.answered,
                        r.thread_ns,
                        first.branches_explored,
                        first.simplex_pivots,
                        second.branches_explored,
                        second.simplex_pivots
                    );
                }
            }
            if let Some((w, plan)) = last_work {
                eprintln!(
                    "decisions={} pivots={} congruence_steps={} lemmas={} learned_clauses={} \
                     fingerprint={:016x} plan={} signature={:04x} route={}",
                    w.stats.branches_explored,
                    w.stats.simplex_pivots,
                    w.stats.congruence_steps,
                    w.lemmas,
                    w.learned_clauses,
                    w.fingerprint,
                    if plan.applied { plan.class } else { "off" },
                    plan.signature,
                    plan.outcome
                );
            }
            let (lines, refusal) = match result {
                Ok(lines) => (lines, None),
                Err(mut e) => (std::mem::take(&mut e.output), Some(e)),
            };
            for line in lines {
                println!("{line}");
            }
            refusal.map_or(Ok(()), |e| Err(anyhow::anyhow!("{e}")))
        }
    }
}

/// Encode one check's dense certificate into `buffer`, sized beforehand,
/// and return the nanoseconds from building the payload to the flush.
fn emit_dense(
    source: &ergodis::smt_dense::SmtScriptSource,
    check: &ergodis_ufidl::SmtCheck<'_>,
    buffer: &mut Vec<u8>,
) -> Result<u64> {
    use ergodis::smt_dense::SmtCheckPayload;
    use ergodis_certificate_codec::{artifact_bytes, completion::publish_into};
    let (index, answer, result) = (check.index, check.answer.ok(), check.result);
    let bytes = artifact_bytes(&SmtCheckPayload::new(source, index, answer, result))?;
    buffer.clear();
    buffer.reserve(usize::try_from(bytes)?);
    let start = std::time::Instant::now();
    let payload = SmtCheckPayload::new(source, index, answer, result);
    let done = publish_into(buffer, &payload, || start.elapsed())?;
    Ok(u64::try_from(done.stopped.as_nanos()).unwrap_or(u64::MAX))
}

/// Parse a `--timeout` value given in seconds.
fn timeout_seconds(seconds: Option<f64>) -> Result<Option<std::time::Duration>> {
    seconds
        .map(std::time::Duration::try_from_secs_f64)
        .transpose()
        .context("--timeout must be a non-negative number of seconds")
}

fn read_text(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .context("Failed to read stdin")?;
        Ok(buf)
    } else {
        std::fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))
    }
}

#[cfg(test)]
#[path = "ergodis/tests.rs"]
mod tests;
