use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use ergodis::allocation_io::{
    assign_or_best, schedule, select_within, solve_checked, AssignStop, ScheduleOutput, SelectStop,
};
use ergodis::composition_io::{compose, FieldSpec, MatrixSpec};
#[cfg(test)]
use ergodis::composition_io::{ComposeInput, CostEntrySpec, CostTableSpec};
use ergodis::rule_io::{least_costs, reachable, stopped_after, RuleAnswer, RuleRefusal};
use ergodis::{
    azure_lrc_12_2_2_counted, ceph_xor_repair_family, ceph_xor_repair_supports,
    compile_binary_rank_one, compile_binary_target_subspace, confinement_by_generators_field,
    gpu_checkpoint_mds_recovery, gpu_checkpoint_mds_same_rack_recovery, minimum_node_span_repair,
    parse_ceph_xor_layers, schedule_repair_dag, solve_hall, verify_hall_certificate, CephXorLayer,
    CoefficientWitness, CompositionTower, ConfinementSector, DenseHallGraph, FiniteField, Gf4,
    GpuCheckpointCapacities, HallWorkspace, MatrixCoefficientWitness, Prime, QcLdpcCode,
    RepairTask, ScheduleLimits, TowerLevel, TowerWitness, WeightedRepairProblem,
};
use ergodis_report::{escaped, Diagnostic, Kind, LimitValue, Report};
use ergodis_ufidl::SmtResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, IsTerminal, Read, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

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
#[path = "ergodis/demo_input.rs"]
mod demo_input;
#[path = "ergodis/parent_pipe.rs"]
mod parent_pipe;
#[path = "ergodis/rule_program.rs"]
mod rule_program;
#[path = "ergodis/sat_input.rs"]
mod sat_input;
#[path = "ergodis/smt_input.rs"]
mod smt_input;
#[path = "ergodis/standard_output.rs"]
mod standard_output;

#[derive(Debug, Parser)]
#[command(
    name = "ergodis",
    version,
    about = "Structure-aware exact finite-domain solver for recovery and algebraic optimization"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Exit when the pipe at this descriptor is closed: a caller that runs
    /// the command as a child keeps the write end, so the command ends when
    /// the caller does.
    #[arg(long, global = true, hide = true, value_name = "FD")]
    parent_pipe: Option<u32>,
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
    /// Assign as many jobs as fit the capacities, each by at most one of its options.
    ///
    /// The input is `{"capacities": [5, 4], "jobs": [[[3, 0], [0, 2]], ...]}`:
    /// a job is a list of options, and an option lists the load it puts on
    /// each capacity. All numbers are integers from 0 to 4294967295.
    ///
    /// The answer gives in `choices` the chosen option of each job, counted
    /// from 0, or null for none; `assigned`, the number of jobs assigned,
    /// which no other assignment passes; `all_assigned`; the load on each
    /// capacity; and in `work` the work the search did: a count of search
    /// steps and comparisons. The count repeats exactly for the same input
    /// and options, with any number of threads. It grows with time, but the
    /// time for one unit differs between problems.
    ///
    /// Mistakes in the input and limits are reported on standard error, with
    /// exit status 1 and nothing on standard output. When a limit stops the
    /// search, the best plan found so far is printed on standard output in
    /// the same form, still with exit status 1; another plan may assign more
    /// jobs, but it is proved that none assigns more than `at_most`. A stopped
    /// search whose plan has that many jobs has the answer, so it prints that
    /// plan with exit status 0. A `schedule` document is
    /// accepted too, with `families` for `jobs`.
    Assign {
        #[command(flatten)]
        input: InputFile,
        /// Worker threads, up to 1024; one by default. The answer, its `work`
        /// and where `--max-work` stops the search do not depend on them.
        #[arg(long, allow_negative_numbers = true)]
        threads: Option<i128>,
        /// Work the search may do before it stops and prints the best plan
        /// found so far: a count of search steps and comparisons. `work` in
        /// an answer counts the same. The time for one unit differs between
        /// problems; `--timeout` limits the time.
        /// The limit is checked after each block of work: a layer's
        /// transitions, or a block of pruning of at most about 2^22
        /// comparisons, unless a frontier holds more than 2^22 states, or
        /// 2^24 lattice cells. A stop can pass it by up to one block.
        #[arg(long, allow_negative_numbers = true)]
        max_work: Option<i128>,
        /// Seconds the search may run before it stops and prints the best plan
        /// found so far.
        /// The clock is read after each block of work, at most once per 4096
        /// units, so a stop can come as late as one block takes.
        #[arg(long, allow_negative_numbers = true)]
        timeout: Option<f64>,
        /// How to print an error.
        #[arg(long, value_enum, default_value_t)]
        error_format: ErrorFormat,
    },
    /// Maximize the number of demands assigned an option under resource capacities.
    ///
    /// `assign` solves the same problem with a shorter answer and precise errors.
    ///
    /// The answer's `work` counts the search steps and comparisons it took.
    /// `backend` is `first-fit` when a plan made by adding demands while they
    /// fit, and perhaps improved, was shown optimal and nothing was searched,
    /// otherwise the recommended backend, `sparse-pareto` or `dense-lattice`. A run stopped by
    /// `--max-work` or `--timeout` prints `{"refused": LIMIT, "limit": N}`
    /// instead of an answer and exits with an error; LIMIT is `max-work` (N in
    /// units of work) or `timeout` (N in milliseconds). It is `memory` when the
    /// search needs more memory than there is (N in bytes, or left out when the
    /// system refused it).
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
        /// Work the search may do: a count of search steps and comparisons;
        /// `work` counts the same. The time for one unit differs between
        /// problems; `--timeout` limits the time.
        /// The limit is checked after each block of work: a layer's
        /// transitions, or a block of pruning of at most about 2^22
        /// comparisons, unless a frontier holds more than 2^22 states, or
        /// 2^24 lattice cells. A stop can pass it by up to one block.
        #[arg(long)]
        max_work: Option<u64>,
        /// Seconds the search may run, from the start of the solve.
        /// The clock is read after each block of work, at most once per 4096
        /// units, so a stop can come as late as one block takes.
        #[arg(long, allow_negative_numbers = true)]
        timeout: Option<f64>,
    },
    /// Choose at most one option per group for the greatest total value within a budget.
    ///
    /// The input is `{"budget": 7, "groups": [[{"cost": 3, "value": 5}, ...], ...]}`.
    /// `budget` may be a list, answered from one preparation. `value` may be a
    /// list of up to four values, most important first: a later value only
    /// breaks ties in the earlier ones. Costs and budgets are integers from 0
    /// to 4294967295; values are integers and may be negative. The older names
    /// `families`, `load` and `score` are accepted too.
    ///
    /// Each answer gives in `values` the greatest totals, the smallest `cost`
    /// that reaches them, and in `choices` the chosen option of each group,
    /// counted from 0, or null for none. `certificate_checked` is true when
    /// the independent verifier accepted a proof that the answer is optimal,
    /// and false only with `--no-check` or after a stop at `--timeout`.
    /// `transitions_examined` counts the table updates of the one build that
    /// answers every budget. The check builds the table a second time, which
    /// is not counted.
    ///
    /// There may be 65535 groups. The table has one entry for each unit of
    /// budget in each group, and may need 256 MiB and 2^34 updates divided by
    /// the number of values plus one. The check may make 2^33 comparisons:
    /// at most the budget plus 1 plus the number of budgets, times the number
    /// of options and groups. A budget in fine units, such as cents, meets
    /// these limits quickly. A coarser
    /// unit for the costs and the budget, such as whole dollars, makes the
    /// table smaller: round each cost up and the budget down, so that every
    /// answer stays within the real budget. The best choice for the rounded
    /// costs may differ from the best for the exact ones.
    ///
    /// Mistakes in the input and limits are reported on standard error, with
    /// exit status 1 and nothing on standard output, except after a stop at
    /// `--timeout`. A limit states its number and what the problem needs.
    Select {
        #[command(flatten)]
        input: InputFile,
        /// Answer without making and checking proofs, which take most of the
        /// time on large problems.
        #[arg(long)]
        no_check: bool,
        /// Seconds the solve may take, from the moment the input is read.
        /// Stopped before its answers are found, it prints none. Stopped
        /// during the check, it prints them with `certificate_checked` false.
        /// Both are errors, with exit status 1. The clock is read between
        /// slices of the work on the table and of the check, not while the
        /// table is prepared, which can take half a second for a million
        /// options.
        #[arg(long, allow_negative_numbers = true)]
        timeout: Option<f64>,
        /// How to print an error.
        #[arg(long, value_enum, default_value_t)]
        error_format: ErrorFormat,
    },
    /// Run a bundled domain demo model (storage, repair-DAG, QC-LDPC, vector-code, or GPU recovery).
    DemoApp {
        /// Tagged JSON input file, or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
    },
    /// Decide a finite Hall restriction graph and emit an exact obstruction or matching.
    ///
    /// Each side has at most 16777216 vertices, and the adjacency matrix,
    /// one bit for each left and right pair, at most 1073741824 bytes.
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
    /// Find every fact that follows from rules, such as who can reach whom.
    ///
    /// The input is `{"rules": "path(x, y) :- edge(x, y). path(x, z) :-
    /// path(x, y), edge(y, z).", "facts": {"edge": [["a", "b"], ["b", "c"]]}}`.
    ///
    /// A rule reads "the left side holds if every condition on the right
    /// holds". It ends with a period, has one or two conditions and at most
    /// three variables, and a relation has at most three arguments. Every name
    /// inside brackets is a variable, also `home` in `road(home, y)`. Labels
    /// are all text or all 64-bit integers. A rule can name an integer label
    /// from 0 to 4294967295, as in `road(7, y)`, but no text label. Each
    /// relation of the facts must be used by a rule.
    ///
    /// The answer gives in `relations` the facts of each relation, the given
    /// ones included. `program` is the numeric document that was solved, and
    /// `certificate` its proof, which the independent checker accepted;
    /// `labels` lists what each label number in them stands for, from 0.
    ///
    /// Mistakes in the input and limits are reported on standard error, with
    /// exit status 1 and nothing on standard output.
    Reachable(RuleOptions),
    /// Find the least cost of every fact that follows from rules, such as distances.
    ///
    /// The input is `{"rules": "dist(y) :- dist(x), road(x, y).", "facts":
    /// {"dist": [{"tuple": ["home"], "cost": 0}],
    /// "road": [{"tuple": ["home", "mall"], "cost": 4}]}}`.
    ///
    /// A rule adds the costs of its conditions, and each fact gets the least
    /// cost over all the ways to derive it. Costs are integers from 0 to
    /// 4294967294. A fact given twice has the smaller cost. A least cost above
    /// that range is an error; a fact that is absent from the answer cannot be
    /// derived. The rules, the other fields of the answer and the errors are
    /// those of `reachable`: every name inside brackets is a variable, also
    /// `home` in `road(home, y)`.
    LeastCosts(RuleOptions),
    /// Evaluate a finite weighted/Boolean rule program and emit a checked JSON certificate.
    RulesCert {
        /// JSON program input file (`finite-min-plus-rules.v1`), or '-' for standard input.
        #[arg(short, long, default_value = "-")]
        input: PathBuf,
        /// Emit a one-pass support certificate (values, derivation ranks, and rule witnesses).
        #[arg(long)]
        support: bool,
    },
    /// Solve a parity, pigeonhole or clique formula in DIMACS CNF, and check the answer.
    ///
    /// `sat` solves two kinds of formulas; for any other, use a general SAT
    /// solver such as Kissat or CaDiCaL. A parity formula consists of
    /// constraints that an even, or an odd, number of up to eight variables be
    /// true, each written as all of its clauses. A pigeonhole or clique formula
    /// has a part in which more clauses compete than there are choices for them,
    /// where one clause for each pair says that two do not make the same choice.
    /// Such a formula is unsatisfiable; the search can miss it.
    ///
    /// The answer is `s SATISFIABLE` and a value for every variable on `v`
    /// lines, `s UNSATISFIABLE`, or `s UNKNOWN` with the reason on standard
    /// error. Read the `s` line, not the exit status: the status is 0 for all
    /// three answers, where other SAT solvers use 10 and 20.
    ///
    /// A model is checked against every clause, and a refutation against the
    /// clauses it cites, before the answer is printed. A formula has at most
    /// 64 MiB of text, and solving it may take 512 MiB of memory. A parity
    /// formula has at most 65534 variables and 65535 constraints.
    ///
    /// Mistakes in the file are reported on standard error, with exit status 1
    /// and nothing on standard output.
    Sat {
        #[command(flatten)]
        input: InputFile,
        /// Write a proof of the answer to the new file `PROOF`, for the verified
        /// checker CakePB.
        ///
        /// The proof is text in VeriPB's pseudo-Boolean format, version 3.0. It
        /// can be more than ten times as large as the formula. It is written
        /// before the answer is printed. A file that exists is an error, and
        /// `s UNKNOWN` writes no file.
        #[arg(long, value_name = "PROOF")]
        proof: Option<PathBuf>,
        /// How to print an error. The reason of `s UNKNOWN` is always text.
        #[arg(long, value_enum, default_value_t)]
        error_format: ErrorFormat,
    },
    /// Run an incremental SMT-LIB2 (`QF_UFLIA`) script using the CDCL(T) solver and verifier.
    ///
    /// The search has no fixed branch budget. A check that stops without
    /// deciding answers `unknown`, with one of these reasons: `timeout`, the
    /// time given with `--timeout` ran out; `memory`, its learned clauses and
    /// proofs would pass three quarters of the memory available at start, or
    /// 1 GiB where the system does not report it, as on macOS;
    /// `integer-range`, it needed to split an integer beyond the 64-bit range,
    /// so bounds within that range on the integers can help; `capacity`, a
    /// fixed capacity of the search stopped it (the number of branches or
    /// simplex pivots, the room for learned clauses or in the simplex tableau,
    /// the size of an exact fraction, or the number of splits of a value
    /// whose parts go beyond 64 bits), so please report the script;
    /// `not-recorded`, a check ran two searches and they stopped for
    /// different reasons, where more time can help if one ran out of time;
    /// otherwise, please report the script. Every answer's
    /// certificate is checked independently before it is printed.
    ///
    /// Each command runs as soon as its closing bracket arrives, and each
    /// response is printed and flushed at once, so a program can send one
    /// command and read its answer before it sends the next.
    ///
    /// A mistake or a limit in a command stops the script. The answers before
    /// it are printed, then an error on standard error that marks the place,
    /// counting lines from the start of the input, and the exit status is 1.
    /// After a mistake nothing more is solved, but the rest of the script is
    /// searched for others: the error lists up to five and counts the rest. A
    /// script from a pipe gets only its first.
    ///
    /// With `--format json` or `--dense-out` the whole script is read first.
    /// With `--format json` the answers are data, printed when it ends:
    /// `output` holds the text
    /// printed otherwise, and `checks` the answer of each `check-sat` before
    /// any mistake, with the value of every constant for `sat`. Integers are
    /// plain numbers, so those beyond 2^53 need a JSON reader that keeps them
    /// exact. Values of declared types are numbered across all types: equal
    /// numbers mean equal values.
    Smt {
        #[command(flatten)]
        input: InputFile,
        /// Seconds from start after which reading and lowering stop and each
        /// check, or its certificate check, answers `unknown`. The run ends
        /// within about a tenth of a second of the time, later only by the
        /// time one very large command takes to read and lower.
        #[arg(long, allow_negative_numbers = true)]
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
        #[arg(long, allow_negative_numbers = true)]
        threads: Option<i128>,
        /// Whether each check's search settings come from the class of its
        /// assertions, and lowering shares identical integer `ite` terms and
        /// folds constant comparisons; on by default. `off` runs every check
        /// with the search the other flags give and lowers each term as
        /// written, for comparing the two.
        #[arg(long, value_enum, hide = true)]
        plan: Option<SmtPlanMode>,
        /// Write each check's dense certificate, format `smt-check.le.v1`,
        /// to `DIR/check-N.dense`, numbering checks from zero; `DIR` must
        /// already exist. A model with a value beyond 64 bits has no dense
        /// form and no file: the script runs on, the other checks are
        /// written, and the command then stops with an error. Encoding each into a reused memory buffer is timed
        /// as `emit_ns` on the `--check-time` line, and the files are written
        /// after that clock stops. The whole script is read before the first
        /// check, because each certificate names it by a hash of all of it.
        #[arg(long, value_name = "DIR")]
        dense_out: Option<PathBuf>,
        /// How to print the answers on standard output.
        #[arg(long, value_enum, default_value_t)]
        format: AnswerFormat,
        /// How to print an error. It comes last on standard error.
        #[arg(long, value_enum, default_value_t)]
        error_format: ErrorFormat,
    },
}

/// The input of a command that takes it as `FILE` or as `--input FILE`.
#[derive(Debug, clap::Args)]
struct InputFile {
    /// Input file, or '-' for standard input.
    #[arg(short, long, default_value = "-")]
    input: PathBuf,
    /// Input file; the same as `--input FILE`.
    #[arg(value_name = "FILE", conflicts_with = "input")]
    file: Option<PathBuf>,
}

impl InputFile {
    fn path(&self) -> &Path {
        self.file.as_ref().unwrap_or(&self.input)
    }
}

#[derive(Debug, clap::Args)]
struct RuleOptions {
    #[command(flatten)]
    input: InputFile,
    /// Return the certificate that names a rule for each derived fact.
    #[arg(long)]
    support: bool,
    /// Seconds to find and check the answer once the input is read. When they
    /// have passed, the command stops with an error and prints no answer.
    #[arg(long, allow_negative_numbers = true)]
    timeout: Option<f64>,
    /// How to print an error.
    #[arg(long, value_enum, default_value_t)]
    error_format: ErrorFormat,
}

/// Values of `--error-format`.
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum ErrorFormat {
    /// For reading: the place, what was found and a way forward.
    #[default]
    Text,
    /// For a program: one line of JSON with the same data.
    Json,
}

/// Values of `ergodis smt --format`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
enum AnswerFormat {
    /// The responses SMT-LIB 2 defines.
    #[default]
    Text,
    /// One JSON document, once the script has been read.
    Json,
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

/// The most vertices `hall` takes on each side of the graph.
const MAX_HALL_VERTICES: u32 = 1 << 24;
/// The most bytes of the dense adjacency matrix, one bit for each pair of
/// vertices, that `hall` allocates.
const MAX_HALL_MATRIX_BYTES: u64 = 1 << 30;

impl HallInput {
    /// Refuse a graph whose storage would pass the stated limits, before its
    /// adjacency matrix is allocated.
    fn check_size(&self) -> Result<()> {
        for (name, count) in [
            ("left_count", self.left_count),
            ("right_count", self.right_count),
        ] {
            if count > MAX_HALL_VERTICES {
                bail!("{name} is {count}, but hall takes at most {MAX_HALL_VERTICES} vertices on each side");
            }
        }
        let words_per_row = u64::from(self.right_count).div_ceil(64);
        let bytes = u64::from(self.left_count) * words_per_row * 8;
        if bytes > MAX_HALL_MATRIX_BYTES {
            bail!(
                "a graph of {} by {} vertices needs {bytes} bytes for its adjacency matrix, \
                 but hall allocates at most {MAX_HALL_MATRIX_BYTES}",
                self.left_count,
                self.right_count
            );
        }
        Ok(())
    }

    fn into_graph(self) -> Result<DenseHallGraph> {
        self.check_size()?;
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

fn write_json<T: Serialize>(value: &T) -> Result<()> {
    write_document(false, |out| serde_json::to_writer_pretty(out, value))
}

/// [`write_json`] for a document that the report of a failure follows, which
/// [`fail`] prints.
fn write_json_before_failure<T: Serialize>(value: &T) -> Result<()> {
    write_document(true, |out| serde_json::to_writer_pretty(out, value))
}

/// Whether [`write_document`] held back a line end.
static LINE_END_HELD: AtomicBool = AtomicBool::new(false);

/// Print a record on one line after the files that also hold it; `saved` is
/// how writing them went. A failed file does not lose the record, and a
/// failed standard output does not lose the files.
fn write_saved_json_line<T: Serialize>(value: &T, saved: Result<()>) -> Result<()> {
    let printed = write_document(saved.is_err(), |out| serde_json::to_writer(out, value));
    match (saved, printed) {
        (Err(file), Err(output)) => Err(anyhow::anyhow!("{file:#}; {output:#}")),
        (saved, printed) => saved.and(printed),
    }
}

/// Write one document and a newline to standard output, all of it before this
/// returns, so that a failed write is an error here.
///
/// A caller that watches this process with `--parent-pipe` can lose its exit
/// status, and would take a document for a finished answer if the process
/// were killed before the report of the failure that `fails` announces. For
/// such a caller the line end is held back until the report is written, so a
/// document without one is not an answer.
fn write_document(
    fails: bool,
    document: impl FnOnce(&mut dyn Write) -> serde_json::Result<()>,
) -> Result<()> {
    let held = fails && parent_pipe::is_watched();
    let mut out = standard_output::buffered();
    document(&mut out)
        .map_err(io::Error::from)
        .and_then(|()| if held { Ok(()) } else { writeln!(out) })
        .and_then(|()| out.flush())
        .context("failed to write JSON output")?;
    if held {
        LINE_END_HELD.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// Write one line of text to standard output, as [`write_document`] does.
fn write_line(line: std::fmt::Arguments<'_>) -> Result<()> {
    let mut out = standard_output::lock();
    writeln!(out, "{line}")
        .and_then(|()| out.flush())
        .context("failed to write the output")
}

/// Print a line on standard error. When even that cannot be written there is no
/// place left to say so; the exit status still tells.
fn complain(line: &str) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// Print why the run failed on standard error, and exit with status 1.
fn fail(reason: &str) -> ! {
    complain(reason);
    if LINE_END_HELD.load(Ordering::Relaxed) {
        // The document is whole without it, and the report is out.
        let _ = write_line(format_args!(""));
    }
    std::process::exit(1)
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

fn application_schedule_output(problem: WeightedRepairProblem) -> Result<Value> {
    let answer = solve_checked(&problem).context("failed to solve application scheduler")?;
    serde_json::to_value(ScheduleOutput::new(&problem, &answer))
        .context("failed to serialize application schedule")
}

fn node_span_output<F: FiniteField>(
    generator: MatrixSpec,
    coordinate_nodes: Vec<u16>,
    target: MatrixSpec,
    state_budget: usize,
) -> Result<Value> {
    generator.check("generator", F::ORDER)?;
    target.check("target", F::ORDER)?;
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
    demo_input::check(&input)?;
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
                            let answer = solve_checked(&aggregated.problem)?;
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

/// Print an answer, or report why there is none and exit with status 1.
fn answer_or_report<T: Serialize>(
    answer: Result<T, Report>,
    input: &[u8],
    format: ErrorFormat,
) -> Result<()> {
    match answer {
        Ok(answer) => write_or_report(&answer, format),
        Err(report) => stop(report, input, format),
    }
}

/// Print an answer, or report that it could not be written and exit with
/// status 1.
fn write_or_report<T: Serialize>(answer: &T, format: ErrorFormat) -> Result<()> {
    match write_json(answer) {
        Ok(()) => Ok(()),
        Err(error) => stop(unwritten(&error), &[], format),
    }
}

fn answer_rules(
    solve: fn(&[u8], bool) -> Result<RuleAnswer, RuleRefusal>,
    options: RuleOptions,
) -> Result<()> {
    let format = options.error_format;
    let support = options.support;
    let answer = reported_timeout(options.timeout).and_then(|timeout| {
        let document = read_reported(options.input.path())?;
        match timeout {
            None => Ok(solve(&document, support)),
            Some(timeout) => within(timeout, move || solve(&document, support)),
        }
    });
    match answer {
        Ok(Ok(answer)) => write_or_report(&answer, format),
        Ok(Err(refusal)) => stop(refusal.report, refusal.source.as_bytes(), format),
        Err(report) => stop(report, &[], format),
    }
}

/// Run `solve` on a thread of its own and wait for it no longer than `timeout`.
/// The command exits after the report, which ends the thread.
fn within<T: Send + 'static>(
    timeout: Duration,
    solve: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Report> {
    if timeout.is_zero() {
        return Err(stopped_after(timeout));
    }
    let (sender, receiver) = mpsc::channel();
    let solver = std::thread::Builder::new().spawn(move || sender.send(solve()));
    let solver = solver.map_err(|_| {
        let message = "the system did not start a thread for the timeout";
        Diagnostic::new(Kind::Fault, "threads-unavailable", message)
    })?;
    match receiver.recv_timeout(timeout) {
        Ok(answer) => Ok(answer),
        Err(RecvTimeoutError::Timeout) => Err(stopped_after(timeout)),
        // Only a panic drops the sender before it is used.
        Err(RecvTimeoutError::Disconnected) => match solver.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(_) => Err(Report::fault("the solver sent no answer")),
        },
    }
}

/// Report why there is no answer on standard error and exit with status 1.
fn stop(report: Report, input: &[u8], format: ErrorFormat) -> Result<()> {
    let input = String::from_utf8_lossy(input);
    let text = match format {
        ErrorFormat::Json => escaped(&serde_json::to_string(&report.document(Some(&input)))?),
        ErrorFormat::Text => {
            let plain = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
            let color = !plain && io::stderr().is_terminal();
            report.spelled(flag).text(Some(&input), color)
        }
    };
    fail(&text)
}

/// Print what a stopped command found, if anything, and [`stop`].
fn stop_with<T: Serialize>(
    found: Option<T>,
    mut report: Report,
    input: &[u8],
    format: ErrorFormat,
) -> Result<()> {
    // A result that is lost is reported after the limit.
    if let Some(Err(error)) = found.map(|found| write_json_before_failure(&found)) {
        report.diagnostics.extend(unwritten(&error).diagnostics);
    }
    stop(report, input, format)
}

/// Ends a command that reports only a fault of the solver in this way; any
/// other `error` goes to the caller.
fn stop_on_fault(error: anyhow::Error) -> Result<()> {
    stop(error.downcast::<Report>()?, &[], ErrorFormat::Text)
}

/// The command's spelling of a solver option.
fn flag(option: &str) -> String {
    match option {
        "check" => "--no-check".to_owned(),
        option => format!("--{}", option.replace('_', "-")),
    }
}

/// Read the input of a command that reports its errors.
fn read_reported(path: &Path) -> Result<Vec<u8>, Report> {
    read_input_bytes(path).map_err(|error| unreadable(&error))
}

/// The report of an input that cannot be read.
fn unreadable(error: &anyhow::Error) -> Report {
    Diagnostic::new(Kind::Input, "unreadable-input", format!("{error:#}")).into()
}

/// Refuse an option outside its range; `shown` is the value as given.
fn at_least(option: &'static str, valid: bool, shown: &str, least: &str) -> Result<(), Report> {
    if valid {
        return Ok(());
    }
    let message = format!("{{option}} is {shown}, but it must be {least}");
    let diagnostic = Diagnostic::new(Kind::Input, "option-range", message);
    Err(diagnostic.option(option).into())
}

/// Most worker threads `assign` starts.
const MAX_THREADS: u64 = 1024;

/// The `--timeout` of a command that reports its errors.
fn reported_timeout(timeout: Option<f64>) -> Result<Option<Duration>, Report> {
    let seconds = timeout.unwrap_or_default();
    let least = match seconds.is_finite() {
        true => "0 or more seconds",
        false => "a finite number of seconds",
    };
    let valid = seconds >= 0.0 && seconds.is_finite();
    at_least("timeout", valid, &seconds.to_string(), least)?;
    // A time too long to count sets no limit.
    Ok(timeout.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()))
}

/// The time limit of `smt`, once `--threads` is also found in range.
fn smt_timeout(
    threads: Option<i128>,
    race: bool,
    timeout: Option<f64>,
) -> Result<Option<Duration>, Report> {
    let count = threads.unwrap_or(2);
    at_least("threads", count > 0, &count.to_string(), "1 or more")?;
    let least = "2 or more with --race";
    at_least("threads", !race || count > 1, &count.to_string(), least)?;
    reported_timeout(timeout)
}

/// The report of an answer that cannot be written, or of a `--dense-out`
/// directory or file that cannot be used.
fn unwritten(error: &anyhow::Error) -> Report {
    Diagnostic::new(Kind::Input, "unwritable-output", format!("{error:#}")).into()
}

fn assign_limits(
    threads: i128,
    max_work: Option<i128>,
    timeout: Option<f64>,
) -> Result<(NonZeroUsize, ScheduleLimits), Report> {
    at_least("threads", threads > 0, &threads.to_string(), "1 or more")?;
    let threads_error = |kind, code, message: String| {
        Diagnostic::new(
            kind,
            code,
            format!("{{option}} is {threads}, but {message}"),
        )
        .option("threads")
    };
    if threads > 1 && !cfg!(feature = "parallel") {
        let message = "this build of ergodis has one thread".to_owned();
        let diagnostic = threads_error(Kind::Unsupported, "one-thread", message);
        let help = "build it with the Cargo feature `parallel` for more";
        return Err(diagnostic.help(help).into());
    }
    if threads > MAX_THREADS.into() {
        let message = format!("assign uses at most {MAX_THREADS}");
        let diagnostic = threads_error(Kind::Limit, "threads", message);
        return Err(Report::limit(
            diagnostic,
            Some(LimitValue::Count(MAX_THREADS)),
        ));
    }
    let most = max_work.unwrap_or(u64::MAX.into());
    at_least("max_work", most >= 0, &most.to_string(), "0 or more")?;
    let limits = ScheduleLimits {
        max_work: u64::try_from(most).unwrap_or(u64::MAX),
        timeout: reported_timeout(timeout)?,
    };
    let threads = NonZeroUsize::new(threads as usize).unwrap_or(NonZeroUsize::MIN);
    Ok((threads, limits))
}

fn verify_hall(input: HallInput, certificate: &Path) -> Result<Value> {
    let graph = input.into_graph()?;
    let file = File::open(certificate)
        .with_context(|| format!("failed to open Hall certificate {}", certificate.display()))?;
    verify_hall_certificate(&graph, BufReader::new(file))
        .context("Hall certificate replay failed")?;
    Ok(json!({"verified": true}))
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        fail(&format!("Error: {error:?}"));
    }
}

fn run(cli: Cli) -> Result<()> {
    if let Some(descriptor) = cli.parent_pipe {
        parent_pipe::watch(descriptor)?;
    }
    match cli.command {
        Command::BenchKernels(args) => bench_kernels::run(args),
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
        Command::Assign {
            input,
            threads,
            max_work,
            timeout,
            error_format,
        } => {
            let prepared = assign_limits(threads.unwrap_or(1), max_work, timeout)
                .and_then(|options| Ok((options, read_reported(input.path())?)));
            let ((threads, limits), document) = match prepared {
                Ok(prepared) => prepared,
                Err(report) => return answer_or_report::<()>(Err(report), &[], error_format),
            };
            let parallel = threads.get() > 1;
            let answer = run_with_threads(parallel, Some(threads), || {
                Ok(assign_or_best(&document, parallel, limits))
            });
            // Only starting the threads can fail here.
            let answer = answer.unwrap_or_else(|_| {
                let message = format!("the system did not start {threads} threads");
                let diagnostic = Diagnostic::new(Kind::Fault, "threads-unavailable", message);
                Err(Report::from(diagnostic).into())
            });
            match answer {
                Ok(answer) => write_or_report(&answer, error_format),
                Err(AssignStop { report, best }) => {
                    stop_with(best, report, &document, error_format)
                }
            }
        }
        Command::Schedule {
            input,
            parallel,
            threads,
            max_work,
            timeout,
        } => {
            let timeout = match reported_timeout(timeout) {
                Ok(timeout) => timeout,
                Err(report) => return stop(report, &[], ErrorFormat::Text),
            };
            let limits = ScheduleLimits {
                max_work: max_work.unwrap_or(u64::MAX),
                timeout,
            };
            let input = read_json(&input)?;
            let answer = run_with_threads(parallel, threads, || schedule(&input, parallel, limits));
            match answer {
                Err(error) => stop_on_fault(error),
                Ok(Ok(output)) => write_json(&output),
                Ok(Err(refusal)) => {
                    write_json_before_failure(&refusal)?;
                    match refusal.refused {
                        "memory" => bail!("the schedule search stopped for want of memory"),
                        limit => bail!("the schedule search stopped at its --{limit} limit"),
                    }
                }
            }
        }
        Command::Select {
            input,
            no_check,
            timeout,
            error_format,
        } => {
            let prepared = reported_timeout(timeout)
                .and_then(|timeout| Ok((timeout, read_reported(input.path())?)));
            let (timeout, document) = match prepared {
                Ok(prepared) => prepared,
                Err(report) => return stop(report, &[], error_format),
            };
            match select_within(&document, !no_check, timeout) {
                Ok(answer) => write_or_report(&answer, error_format),
                Err(SelectStop { report, best }) => {
                    stop_with(best, report, &document, error_format)
                }
            }
        }
        Command::DemoApp { input } => {
            let input = read_json(&input)?;
            match application(input) {
                Ok(output) => write_json(&output),
                Err(error) => stop_on_fault(error),
            }
        }
        Command::Hall { input, certificate } => {
            let input = read_json(&input)?;
            write_json(&hall(input, certificate.as_deref())?)
        }
        Command::VerifyHall { input, certificate } => {
            let input = read_json(&input)?;
            write_json(&verify_hall(input, &certificate)?)
        }
        Command::Reachable(options) => answer_rules(reachable, options),
        Command::LeastCosts(options) => answer_rules(least_costs, options),
        Command::RulesCert { input, support } => {
            let program = read_input_bytes(&input)?;
            let certificate = ergodis_rules::certify::certify_json(&program, support);
            write_json(&certificate.map_err(|error| rule_program::explained(&program, error))?)
        }
        Command::Sat {
            input,
            proof,
            error_format,
        } => sat_input::run(input.path(), proof.as_deref(), error_format),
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
            format,
            error_format,
        } => {
            let limit = match smt_timeout(threads, race, timeout) {
                Ok(limit) => limit,
                Err(report) => return stop(report, &[], error_format),
            };
            // The JSON document is printed once, when the script ends, and
            // each dense certificate names the script by a hash of all of it,
            // so both read the whole script first. Otherwise each command
            // runs as soon as it has arrived.
            let json = format == AnswerFormat::Json;
            let arrival = smt_input::Arrival::open(input.path(), json || dense_out.is_some());
            let mut arrival = match arrival {
                Ok(arrival) => arrival,
                Err(error) => return stop(unreadable(&error), &[], error_format),
            };
            let script = match (json, &mut arrival) {
                (true, smt_input::Arrival::Whole(script)) => script.take().unwrap_or_default(),
                _ => Vec::new(),
            };
            let script = match String::from_utf8(script) {
                Ok(script) => script,
                Err(error) => {
                    let (script, at) = (error.as_bytes(), error.utf8_error().valid_up_to());
                    let mistake = Diagnostic::not_utf8("not-text", "script", script, at);
                    return stop(mistake.into(), script, error_format);
                }
            };
            let mut tally = SmtTally {
                checks: json.then(Vec::new),
                work,
                ..SmtTally::default()
            };
            // The script is hashed only for dense output.
            if let Some(dir) = dense_out {
                if !dir.is_dir() {
                    let why = "is not an existing directory";
                    let error = anyhow::anyhow!("--dense-out {} {why}", dir.display());
                    let mut lost = None;
                    if let Some(checks) = tally.checks {
                        let output = String::new();
                        let empty = SmtResult::<JsonInteger> { output, checks };
                        lost = write_json_before_failure(&empty).err();
                    }
                    let mut report = unwritten(&error);
                    let lost = lost.iter().flat_map(|error| unwritten(error).diagnostics);
                    report.diagnostics.extend(lost);
                    return stop(report, &[], error_format);
                }
                let whole = match &arrival {
                    smt_input::Arrival::Whole(Some(text)) if !json => text.as_slice(),
                    _ => script.as_bytes(),
                };
                let source = ergodis::smt_dense::SmtScriptSource::new(whole);
                tally.dense = Some((dir, source));
            }
            let mut options =
                ergodis_ufidl::SmtOptions::new(ergodis_ufidl::SolveLimits::governed(limit));
            options.checking = !no_check;
            options.timing = check_time;
            options.search.seed = seed;
            options.race = race;
            options.parallel = threads.is_some_and(|threads| threads > 1);
            let on = plan != Some(SmtPlanMode::Off);
            options.routing = on;
            options.simplify = on;
            options.pinned_congruence = congruence.is_some();
            options.search.congruence = match congruence {
                None | Some(SmtCongruence::Complete) => ergodis_ufidl::CongruenceMode::Complete,
                Some(SmtCongruence::Early) => ergodis_ufidl::CongruenceMode::Early,
            };
            let mut session = ergodis_ufidl::SmtSession::new(options);
            let (result, unwritten_answers, output) = if json {
                let result = session.run_script_with(&script, &mut |check| tally.record(check));
                let checks = tally.checks.take().unwrap_or_default();
                let document = SmtResult::new(&result, checks);
                let failed =
                    result.is_err() || tally.dense_error.is_some() || tally.wide_model.is_some();
                let lost = match failed {
                    true => write_json_before_failure(&document),
                    false => write_json(&document),
                }
                .err();
                let output = match &result {
                    Ok(lines) => lines.iter().map(|line| format!("{line}\n")).collect(),
                    Err(error) => error.report.output.clone(),
                };
                let result = result.map(|_| ());
                (
                    result.map_err(|e| stopped(e, script.as_bytes())),
                    lost,
                    output,
                )
            } else {
                let deadline = options.limits.deadline;
                let (result, lost, output) =
                    stream_smt(&mut session, &mut arrival, deadline, &mut tally);
                let lost =
                    lost.map(|e| anyhow::Error::new(e).context("failed to write the answers"));
                (result, lost, output)
            };
            if let Some(mut e) = tally.dense_error.take() {
                // The answers the script gave stand; the command printed them
                // as they were decided.
                e.output = output;
                // An answer that could not be written is reported after it.
                if let Some(lost) = unwritten_answers {
                    e.diagnostics.extend(unwritten(&lost).diagnostics);
                }
                return stop(e, &[], error_format);
            }
            // With a deadline the process ends next without dropping the
            // session piece by piece, which would delay the exit past it;
            // the system frees its memory at once. Without one it is dropped
            // as usual.
            if options.limits.deadline.is_some() {
                std::mem::forget(session);
            } else {
                drop(session);
            }
            tally.report(check_time);
            // Answers that could not be written are reported after the
            // reason the script stopped, if it stopped.
            let unwritten_answers = unwritten_answers.map(|error| unwritten(&error));
            // A model --dense-out could not write comes after the script's
            // own error, and a lost answer after both.
            let wide_model = tally.wide_model.take();
            match (result, wide_model, unwritten_answers) {
                (Ok(()), None, None) => Ok(()),
                (Ok(()), wide_model, unwritten_answers) => {
                    let mut report = Report::default();
                    report.diagnostics.extend(wide_model);
                    report
                        .diagnostics
                        .extend(unwritten_answers.into_iter().flat_map(|r| r.diagnostics));
                    report.output = output;
                    stop(report, script.as_bytes(), error_format)
                }
                (
                    Err(SmtStop {
                        mut report,
                        deadline,
                        text,
                    }),
                    wide_model,
                    unwritten_answers,
                ) => {
                    if deadline {
                        report.value = timeout.map(LimitValue::seconds);
                    }
                    report.diagnostics.extend(wide_model);
                    if let Some(also) = unwritten_answers {
                        report.diagnostics.extend(also.diagnostics);
                    }
                    stop(report, &text, error_format)
                }
            }
        }
    }
}

/// How an `smt` script stopped.
struct SmtStop {
    report: Report,
    /// Whether its time ran out.
    deadline: bool,
    /// Its text up to there, for showing places.
    text: Vec<u8>,
}

/// How `error` stopped the script `text`. The text kept for showing its
/// places ends where the error's excerpt does, so it is the same whether the
/// script came from a file or a pipe.
fn stopped(error: ergodis_ufidl::SmtError, text: &[u8]) -> SmtStop {
    let deadline = error.reason == ergodis_ufidl::Refusal::Deadline;
    let text = error.excerpt(text).to_vec();
    SmtStop {
        report: error.report,
        deadline,
        text,
    }
}

/// Run the script that `arrival` brings, one command at a time as it
/// arrives, printing each response at once. Returns how the script ended,
/// the error of an answer that could not be written, and the responses
/// printed. The run stops at the first error in writing, since no one reads
/// the answers after it, unless it also writes certificates.
fn stream_smt(
    session: &mut ergodis_ufidl::SmtSession,
    arrival: &mut smt_input::Arrival,
    deadline: Option<std::time::Instant>,
    tally: &mut SmtTally,
) -> (Result<(), SmtStop>, Option<io::Error>, String) {
    use ergodis_ufidl::SmtFlow;
    let mut stream = session.stream();
    let dense = tally.dense.is_some();
    let mut out = standard_output::lock();
    // The first failure to write a response; none is written after it.
    let failed_write = std::cell::RefCell::new(None);
    // Each response is flushed as soon as it is made, so a reader of a pipe
    // or a file has it before the next command runs.
    // A failure stops the script after the command that printed.
    let mut print = |line: &str| {
        let mut failed_write = failed_write.borrow_mut();
        if failed_write.is_none() {
            *failed_write = writeln!(out, "{line}").and_then(|()| out.flush()).err();
        }
        // The certificates that --dense-out asks for do not need a reader.
        failed_write.is_none() || dense
    };
    let mut record = |check: &ergodis_ufidl::SmtCheck<'_>| tally.record(check);
    let result = loop {
        let flow = match arrival.next(deadline) {
            Ok(smt_input::Part::Text(part)) => stream.give(&part, &mut print, &mut record),
            Ok(smt_input::Part::Last(last)) => stream.end(last, &mut print, &mut record),
            Ok(smt_input::Part::End) => stream.end(Vec::new(), &mut print, &mut record),
            Ok(smt_input::Part::Late) => Err(stream.time_out()),
            Err(error) => {
                let text = stream.text().to_vec();
                let (report, deadline) = (unreadable(&error), false);
                break Err(SmtStop {
                    report,
                    deadline,
                    text,
                });
            }
        };
        match flow {
            Ok(SmtFlow::More) => {}
            Ok(SmtFlow::Exited | SmtFlow::Stopped) => break Ok(()),
            Err(e) => break Err(stopped(e, stream.text())),
        }
    };
    let output = stream.output().to_owned();
    (result, failed_write.into_inner(), output)
}

/// What the checks of an `smt` run did, for the lines and files that follow
/// the answers.
#[derive(Default)]
struct SmtTally {
    /// The answers as data, gathered only for a JSON document.
    checks: Option<Vec<ergodis_ufidl::SmtOutcome<JsonInteger>>>,
    /// The times of every check.
    total: ergodis_ufidl::SmtTimes,
    /// The race of the latest check, unless its answer was rejected.
    last_race: Option<ergodis_ufidl::RaceReport>,
    /// Whether to keep the latest check's work, and that work.
    work: bool,
    last_work: Option<(ergodis_ufidl::SmtWork, ergodis_ufidl::SmtPlan)>,
    /// Where dense certificates go, and the script they name.
    dense: Option<(PathBuf, ergodis::smt_dense::SmtScriptSource)>,
    buffer: Vec<u8>,
    emit_ns: u64,
    /// The first failure to encode or write a certificate; no more are
    /// written after it.
    dense_error: Option<Report>,
    /// The first model with no dense form; later checks are written.
    wide_model: Option<Diagnostic>,
}

impl SmtTally {
    fn record(&mut self, check: &ergodis_ufidl::SmtCheck<'_>) {
        self.total.solve_ns += check.times.solve_ns;
        self.total.check_ns += check.times.check_ns;
        // The command line prints no race line for a rejected answer, as it
        // always has.
        self.last_race = check.race.filter(|_| check.answer.is_ok());
        if self.work {
            self.last_work = check
                .result
                .map(|res| (ergodis_ufidl::SmtWork::of(res), check.plan));
        }
        if let Some(checks) = &mut self.checks {
            checks.extend(check.outcome(json_integer));
        }
        if let (Some((dir, source)), None) = (&self.dense, &self.dense_error) {
            if let Some(wide) = wide_dense_model(check) {
                self.wide_model.get_or_insert(wide);
                return;
            }
            let emitted = emit_dense(source, check, &mut self.buffer);
            self.dense_error = emitted
                // Encoding touches only memory.
                .map_err(|error| Report::fault(format!("{error:#}")))
                .and_then(|ns| {
                    self.emit_ns += ns;
                    let path = dir.join(format!("check-{}.dense", check.index));
                    std::fs::write(&path, &self.buffer)
                        .with_context(|| format!("Failed to write {}", path.display()))
                        .map_err(|error| unwritten(&error))
                })
                .err();
        }
    }

    /// Print the `--check-time` lines and the latest check's work on
    /// standard error.
    fn report(&self, check_time: bool) {
        if check_time {
            let emit = self
                .dense
                .as_ref()
                .map(|_| format!(" emit_ns={}", self.emit_ns));
            complain(&format!(
                "solve_ns={} check_ns={}{}",
                self.total.solve_ns,
                self.total.check_ns,
                emit.unwrap_or_default()
            ));
            // The latest check's race alone; the line above is the
            // session's total.
            if let Some(r) = self.last_race {
                let [first, second] = r.arms;
                complain(&format!(
                    "race answered={:?} thread_ns={} first_decisions={} first_pivots={} \
                     second_decisions={} second_pivots={}",
                    r.answered,
                    r.thread_ns,
                    first.branches_explored,
                    first.simplex_pivots,
                    second.branches_explored,
                    second.simplex_pivots
                ));
            }
        }
        if let Some((w, plan)) = self.last_work {
            complain(&format!(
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
            ));
        }
    }
}

/// The report of a check whose model has a value beyond 64 bits, which the
/// dense model record cannot hold.
fn wide_dense_model(check: &ergodis_ufidl::SmtCheck<'_>) -> Option<Diagnostic> {
    let Some(ergodis_ufidl::CheckResult::Invalid { model, .. }) = check.result else {
        return None;
    };
    if model.wide.is_empty() || check.answer.is_err() {
        return None;
    }
    // Only the command has the option, so the message names it as written.
    let message = format!(
        "--dense-out cannot write the model of check {}, which has an integer beyond 64 bits",
        check.index
    );
    let diagnostic = Diagnostic::new(Kind::Unsupported, "dense-wide-model", message)
        .help("leave out --dense-out, or keep the integers of a satisfiable check within 64 bits");
    Some(diagnostic)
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

/// An integer of any size, written as a JSON number.
type JsonInteger = Box<serde_json::value::RawValue>;

fn json_integer(integer: &num_bigint::BigInt) -> JsonInteger {
    let digits = integer.to_string();
    serde_json::value::RawValue::from_string(digits).expect("decimal digits are a JSON number")
}

#[cfg(test)]
#[path = "ergodis/tests.rs"]
mod tests;
