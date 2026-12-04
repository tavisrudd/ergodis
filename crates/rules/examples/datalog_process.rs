//! Whole-process driver for comparing the demand-driven Datalog evaluator with
//! an external Datalog engine on the same generated facts.
//!
//! ```text
//! datalog_process emit  SCENARIO DOMAIN FACT_DIR
//! datalog_process run   [--threads N] [--write-interval-ms MS] [--write-buffer-mib MIB]
//!                       SCENARIO DOMAIN FACT_DIR OUT_DIR
//! datalog_process check [--threads N] SCENARIO DOMAIN FACT_DIR OUT_DIR
//! datalog_process route NODES FACT_DIR OUT_DIR
//! ```
//!
//! `emit` writes the scenario's input relations as tab-separated fact files,
//! one `<relation>.facts` per input, in the layout an engine reading
//! `-F FACT_DIR` expects. Every generator is deterministic: a xorshift64
//! stream seeded from the domain size, and nothing else. The `blast`,
//! `blast-closure` and `access` scenarios have no `emit`: their facts are
//! written by the browser examples' own generators
//! (`scripts/datalog_scaling_facts.mjs`), and `DOMAIN` is the domain that
//! generator reports. An optional `MAX_ROWS` after `OUT_DIR` bounds each
//! derived relation's rows, as the browser examples do; without it the plan
//! reserves the evaluator's default, `demand::MAX_ROWS`.
//!
//! `run` is the measured boundary: read the fact files into one flat array per
//! relation with `ergodis_rules::fact_text`, resolve the scenario's rules,
//! admit the result as a `PreparedSource`, reserve the workspace, evaluate
//! once, and write the scenario's output relation to `OUT_DIR/<relation>.csv`
//! as tab-separated decimal tuples with `ergodis_rules::fact_text::write`. It
//! prints one JSON line with the time of each stage and the peak resident set
//! size this process saw.
//!
//! `--threads N` reads the fact files, prepares the plan, evaluates it and
//! writes the output relation on `N` threads. A count above one needs the
//! crate's `parallel` feature (`--features parallel`); the default is one
//! thread, and the result is the same for every count.
//!
//! `--write-interval-ms` and `--write-buffer-mib` set how the output's writes
//! are grouped (`fact_text::WriteBatching`): at most one write per interval
//! while formatting on one thread, and at most that many mebibytes of
//! formatted text held at once. The defaults are 500 ms and 8 MiB.
//!
//! The prepared form is the one a caller holding facts as integer columns
//! hands over: no owned `Fact` per tuple and no JSON serialization. Its source
//! identity is the prepared identity, `SHA-256` over the canonical binary
//! encoding, rather than the wire identity over the canonical JSON of a
//! `Program`; admission, evaluation and the least model are the same.
//!
//! With the `instrument` feature, `--count` selects the serial diagnostic
//! entry point and reports delta probes, index lookups and candidates. It
//! requires one thread and leaves the ordinary production loop unchanged.
//!
//! `check` does everything `run` does and then, untimed by `run`, encodes the
//! prepared source, builds the derivation certificate and hands both to the
//! independent checker in `ergodis_verify::derivation`, which decodes and
//! re-admits the encoding itself and returns the relations the certificate
//! establishes. The driver requires those relations to equal the evaluator's
//! and reports the encoding, certificate and checking times separately, and a
//! SHA-256 digest of the certificate, so that runs can be compared derivation
//! for derivation.
//!
//! `route` evaluates the `route` scenario, a directly recursive minimum:
//! `cost(y) = min over x of cost(x) + w` for every `link(x, y, w)`, from
//! `cost(s) = 0` for every `source(s)`. It runs on the relational min-plus
//! evaluator (`WeightedPlan`), checks the detached result with
//! `ergodis_verify::weighted::verify`, compares every cost with a separate
//! Dijkstra computation in this driver, and writes `OUT_DIR/cost.csv`.

use ergodis_contract::datalog::{
    PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
};
use ergodis_contract::rule_contract::{self as contract, Term};
use ergodis_contract::weighted::{self, WeightedEnvelope};
use ergodis_rules::demand::Policy;
use ergodis_rules::{fact_text, Demand, WeightedPlan};
use ergodis_verify::datalog_record::Source;
use ergodis_verify::derivation;
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A relation name with its tuples.
type NamedTuples = (&'static str, Vec<Vec<u32>>);

struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u32) -> u32 {
        (self.next() % u64::from(bound)) as u32
    }
}

/// One generated benchmark: its relations, rules, input generator and the
/// relation whose tuples are compared.
struct Scenario {
    relations: &'static [(&'static str, u8, bool)],
    rules: &'static str,
    output: &'static str,
}

const CLOSURE: Scenario = Scenario {
    relations: &[("edge", 2, true), ("path", 2, false)],
    rules: "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).",
    output: "path",
};

const SAME_GENERATION: Scenario = Scenario {
    relations: &[("par", 2, true), ("sg", 2, false)],
    rules: "sg(x,y) :- par(x,p), par(y,p). sg(x,y) :- par(x,p), sg(p,q), par(y,q).",
    output: "sg",
};

const TRIANGLE: Scenario = Scenario {
    relations: &[("edge", 2, true), ("tri", 2, false)],
    rules: "tri(x,y) :- edge(x,y), edge(y,z), edge(z,x).",
    output: "tri",
};

/// Every directed triangle as a triple: no body variable is dropped from the
/// head, so this is the listing query rather than the existence one.
const TRIANGLE3: Scenario = Scenario {
    relations: &[("edge", 2, true), ("tri3", 3, false)],
    rules: "tri3(x,y,z) :- edge(x,y), edge(y,z), edge(z,x).",
    output: "tri3",
};

const AFFECTED: Scenario = Scenario {
    relations: &[
        ("dep", 2, true),
        ("changed", 1, true),
        ("affected", 1, false),
    ],
    rules: "affected(x) :- changed(x). affected(x) :- dep(x,y), affected(y).",
    output: "affected",
};

/// The blast-radius query of the dependency example: every package that
/// transitively depends on a vulnerable one. `depends(p, q)` means `p`
/// depends on `q`. Its facts come from the example's own generator, not from
/// `emit`.
const BLAST: Scenario = Scenario {
    relations: &[
        ("depends", 2, true),
        ("vulnerable", 1, true),
        ("affected", 1, false),
    ],
    rules: "affected(p) :- vulnerable(p). affected(p) :- depends(p,q), affected(q).",
    output: "affected",
};

/// Every package's transitive dependencies over the same dependency facts:
/// the all-pairs form of the blast-radius query.
const BLAST_CLOSURE: Scenario = Scenario {
    relations: &[("depends", 2, true), ("reaches", 2, false)],
    rules: "reaches(p,q) :- depends(p,q). reaches(p,r) :- depends(p,q), reaches(q,r).",
    output: "reaches",
};

/// The access audit of the nested-groups example: group membership closed
/// under nesting, then every resource a user reaches through a role held by
/// one of its groups or assigned to it directly. Its facts come from the
/// example's own generator.
const ACCESS: Scenario = Scenario {
    relations: &[
        ("in_group", 2, true),
        ("subgroup", 2, true),
        ("role_of", 2, true),
        ("user_role", 2, true),
        ("grants", 2, true),
        ("member", 2, false),
        ("can_access", 2, false),
    ],
    rules: "member(u,g) :- in_group(u,g). \
            member(u,g) :- member(u,h), subgroup(h,g). \
            can_access(u,x) :- member(u,g), role_of(g,r), grants(r,x). \
            can_access(u,x) :- user_role(u,r), grants(r,x).",
    output: "can_access",
};

/// Declared for fact emission only; `route` builds a weighted source, not a
/// Boolean program.
const ROUTE: Scenario = Scenario {
    relations: &[("link", 3, true), ("source", 1, true), ("cost", 1, false)],
    rules: "",
    output: "cost",
};

/// Link weights of the `route` scenario lie in `1..=MAX_LINK_WEIGHT`.
const MAX_LINK_WEIGHT: u32 = 9;

fn scenario(name: &str) -> Result<&'static Scenario> {
    Ok(match name {
        "closure-sparse" | "closure-dense" => &CLOSURE,
        "samegen-sparse" | "samegen-dense" => &SAME_GENERATION,
        "triangle-dense" | "triangle-sparse" | "triangle-deg32" | "triangle-powerlaw" => &TRIANGLE,
        "tri3-deg32" => &TRIANGLE3,
        "affected-dag" => &AFFECTED,
        "blast" => &BLAST,
        "blast-closure" => &BLAST_CLOSURE,
        "access" => &ACCESS,
        "route" => &ROUTE,
        _ => return Err(format!("unknown scenario {name}").into()),
    })
}

/// `degree` distinct out-edges per node drawn uniformly from the domain,
/// self-loops rejected, each node's targets sorted.
fn random_edges(domain: u32, degree: u32) -> Vec<Vec<u32>> {
    let degree = degree.min(domain.saturating_sub(1)).max(1);
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15 ^ u64::from(domain));
    let mut out = Vec::new();
    for x in 0..domain {
        let mut targets: Vec<u32> = Vec::new();
        let mut attempts = 0;
        while (targets.len() as u32) < degree && attempts < degree * 64 {
            attempts += 1;
            let y = rng.below(domain);
            if y != x && !targets.contains(&y) {
                targets.push(y);
            }
        }
        targets.sort_unstable();
        out.extend(targets.into_iter().map(|y| vec![x, y]));
    }
    out
}

/// A directed Chung–Lu graph with a power-law degree sequence: node `i` has
/// weight `(i + 1)^(-2/3)`, which is a degree exponent of 2.5, its out-degree
/// is `mean` scaled by its share of the mean weight, and each target is drawn
/// with probability proportional to its weight, so low-numbered nodes are hubs
/// in both directions. Targets are distinct, self-loops are rejected, and each
/// node's targets are sorted.
fn power_law_edges(domain: u32, mean: u32) -> Vec<Vec<u32>> {
    let mut rng = Xorshift(0xA076_1D64_78BD_642F ^ u64::from(domain));
    let weights: Vec<f64> = (0..domain)
        .map(|i| f64::from(i + 1).powf(-2.0 / 3.0))
        .collect();
    let total: f64 = weights.iter().sum();
    let mut cumulative = Vec::with_capacity(weights.len());
    let mut running = 0.0;
    for &weight in &weights {
        running += weight;
        cumulative.push(running);
    }
    let mut out = Vec::new();
    for x in 0..domain {
        let share = weights[x as usize] * f64::from(domain) / total;
        let degree = ((f64::from(mean) * share).round() as u32).clamp(1, domain - 1);
        let mut targets: Vec<u32> = Vec::new();
        let mut attempts = 0;
        while (targets.len() as u32) < degree && attempts < degree * 64 {
            attempts += 1;
            let point = (rng.next() >> 11) as f64 / (1u64 << 53) as f64 * total;
            let y = (cumulative.partition_point(|&c| c <= point) as u32).min(domain - 1);
            if y != x && !targets.contains(&y) {
                targets.push(y);
            }
        }
        targets.sort_unstable();
        out.extend(targets.into_iter().map(|y| vec![x, y]));
    }
    out
}

/// Node `x >= 1` gets `count` distinct parents below it: a random recursive
/// tree for one parent, a two-parent DAG for two.
fn random_parents(domain: u32, count: u32) -> Vec<Vec<u32>> {
    let mut rng = Xorshift(0x2545_F491_4F6C_DD1D ^ u64::from(domain));
    let mut out = Vec::new();
    for x in 1..domain {
        let mut chosen: Vec<u32> = Vec::new();
        while (chosen.len() as u32) < count.min(x) {
            let p = rng.below(x);
            if !chosen.contains(&p) {
                chosen.push(p);
            }
        }
        chosen.sort_unstable();
        out.extend(chosen.into_iter().map(|p| vec![x, p]));
    }
    out
}

/// The changed node of the `affected-dag` scenario. Dependencies are drawn
/// uniformly from lower-numbered packages, so a low number is depended on by
/// most of the graph and a high one by almost nothing; a tenth of the way in
/// gives a blast radius of about a quarter of the packages at 4,000.
fn changed_node(domain: u32) -> u32 {
    domain / 10
}

/// The input relations of a scenario, by relation name.
fn generate(name: &str, domain: u32) -> Result<Vec<NamedTuples>> {
    Ok(match name {
        "closure-sparse" => vec![("edge", random_edges(domain, 3))],
        "closure-dense" | "triangle-dense" => vec![("edge", random_edges(domain, domain / 4))],
        "triangle-sparse" => vec![("edge", random_edges(domain, 16))],
        "triangle-deg32" | "tri3-deg32" => vec![("edge", random_edges(domain, 32))],
        "triangle-powerlaw" => vec![("edge", power_law_edges(domain, 16))],
        "samegen-sparse" => vec![("par", random_parents(domain, 1))],
        "samegen-dense" => vec![("par", random_parents(domain, 2))],
        // A dependency DAG: package `x` depends on three distinct packages
        // below it, and the query is everything that transitively depends on
        // one changed package.
        "affected-dag" => vec![
            ("dep", random_parents(domain, 3)),
            ("changed", vec![vec![changed_node(domain)]]),
        ],
        // Three weighted out-links per node, cycles included, from node 0.
        "route" => {
            let mut rng = Xorshift(0xD1B5_4A32_D192_ED03 ^ u64::from(domain));
            let links = random_edges(domain, 3)
                .into_iter()
                .map(|edge| vec![edge[0], edge[1], 1 + rng.below(MAX_LINK_WEIGHT)])
                .collect();
            vec![("link", links), ("source", vec![vec![0]])]
        }
        "blast" | "blast-closure" | "access" => {
            return Err(format!("{name} reads facts from its example's generator").into())
        }
        _ => return Err(format!("unknown scenario {name}").into()),
    })
}

/// Append the decimal digits of `value` to `buffer`.
fn push_decimal(buffer: &mut Vec<u8>, mut value: u32) {
    let mut digits = [0u8; 10];
    let mut n = 0;
    loop {
        digits[n] = b'0' + (value % 10) as u8;
        value /= 10;
        n += 1;
        if value == 0 {
            break;
        }
    }
    buffer.extend(digits[..n].iter().rev());
}

fn write_tuples(path: &Path, rows: &[u32], arity: usize) -> Result<()> {
    let mut file = std::fs::File::create(path)?;
    let mut buffer = Vec::with_capacity(1 << 20);
    for tuple in rows.chunks_exact(arity) {
        for (column, &value) in tuple.iter().enumerate() {
            if column > 0 {
                buffer.push(b'\t');
            }
            push_decimal(&mut buffer, value);
        }
        buffer.push(b'\n');
        if buffer.len() > (1 << 20) - 64 {
            file.write_all(&buffer)?;
            buffer.clear();
        }
    }
    file.write_all(&buffer)?;
    file.flush()?;
    Ok(())
}

fn read_tuples(path: &Path, arity: usize) -> Result<Vec<Vec<u32>>> {
    let text = std::fs::read_to_string(path)?;
    let mut out = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let tuple = line
            .split('\t')
            .map(|field| field.trim().parse::<u32>())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if tuple.len() != arity {
            return Err(format!("{}: expected {arity} columns", path.display()).into());
        }
        out.push(tuple);
    }
    Ok(out)
}

/// A scenario's rules in prepared form: relations resolved to their
/// declaration index and variables numbered by first occurrence in body order,
/// then head order, which is the canonical numbering prepared admission
/// requires. Each rule's atoms are stored body first, then head, so a rule
/// borrows its body as one contiguous slice.
struct PreparedRules {
    slots: Vec<Vec<Slot>>,
    /// Per atom: its relation.
    relations: Vec<u32>,
    /// Per rule: its first atom, its body length and its variable count.
    rules: Vec<(usize, usize, u8)>,
}

impl PreparedRules {
    fn new(scenario: &Scenario) -> Result<Self> {
        let index_of = |name: &str| -> Result<u32> {
            scenario
                .relations
                .iter()
                .position(|r| r.0 == name)
                .map(|at| at as u32)
                .ok_or_else(|| format!("rule names undeclared relation {name}").into())
        };
        let mut prepared = PreparedRules {
            slots: Vec::new(),
            relations: Vec::new(),
            rules: Vec::new(),
        };
        for rule in contract::parse_rules(scenario.rules)? {
            let first = prepared.slots.len();
            let mut variables: Vec<String> = Vec::new();
            for (atom, bind) in rule
                .body
                .iter()
                .map(|a| (a, true))
                .chain([(&rule.head, false)])
            {
                let mut slots = Vec::with_capacity(atom.terms.len());
                for term in &atom.terms {
                    slots.push(match term {
                        Term::Constant(value) => Slot::Constant(*value),
                        Term::Variable(name) => {
                            let at = match variables.iter().position(|v| v == name) {
                                Some(at) => at,
                                None if bind => {
                                    variables.push(name.clone());
                                    variables.len() - 1
                                }
                                None => {
                                    return Err(format!("head variable {name} is unbound").into())
                                }
                            };
                            Slot::Variable(u8::try_from(at)?)
                        }
                    });
                }
                prepared.slots.push(slots);
                prepared.relations.push(index_of(&atom.relation)?);
            }
            prepared
                .rules
                .push((first, rule.body.len(), u8::try_from(variables.len())?));
        }
        Ok(prepared)
    }

    fn atoms(&self) -> Vec<PreparedAtom<'_>> {
        self.slots
            .iter()
            .zip(&self.relations)
            .map(|(slots, &relation)| PreparedAtom { relation, slots })
            .collect()
    }

    fn rules<'a>(&self, atoms: &'a [PreparedAtom<'a>]) -> Vec<PreparedRule<'a>> {
        self.rules
            .iter()
            .map(|&(first, body, variables)| PreparedRule {
                head: atoms[first + body],
                body: &atoms[first..first + body],
                variables,
            })
            .collect()
    }
}

/// A kilobyte field of `/proc/self/status`, or zero where it is unavailable.
fn status_kb(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with(field))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse().ok())
        })
        .unwrap_or(0)
}

/// A relation's tuples as sorted packed keys, so two row orders compare as
/// sets. Four `u32` columns fit a `u128` exactly.
fn sorted_keys(rows: &[u32], arity: usize) -> Vec<u128> {
    let mut keys: Vec<u128> = rows
        .chunks_exact(arity)
        .map(|tuple| {
            tuple
                .iter()
                .fold(0u128, |key, &value| (key << 32) | u128::from(value))
        })
        .collect();
    keys.sort_unstable();
    keys
}

fn emit(name: &str, domain: u32, fact_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(fact_dir)?;
    let scenario = scenario(name)?;
    let mut counts = serde_json::Map::new();
    for (relation, tuples) in generate(name, domain)? {
        let arity = scenario
            .relations
            .iter()
            .find(|r| r.0 == relation)
            .map(|r| usize::from(r.1))
            .ok_or("generator relation is not declared")?;
        let flat: Vec<u32> = tuples.iter().flatten().copied().collect();
        write_tuples(&fact_dir.join(format!("{relation}.facts")), &flat, arity)?;
        counts.insert(relation.into(), tuples.len().into());
    }
    println!(
        "{}",
        serde_json::json!({ "scenario": name, "domain": domain, "facts": counts })
    );
    Ok(())
}

/// The knobs of one `run` or `check`.
struct Settings {
    max_rows: u32,
    threads: usize,
    batching: fact_text::WriteBatching,
    check: bool,
    verify_first: bool,
    policy: Policy,
    count: bool,
}

fn run(name: &str, domain: u32, fact_dir: &Path, out_dir: &Path, settings: Settings) -> Result<()> {
    let Settings {
        max_rows,
        threads,
        batching,
        check,
        verify_first,
        policy,
        count,
    } = settings;
    let started = Instant::now();
    let scenario = scenario(name)?;
    let mut facts = Vec::with_capacity(scenario.relations.len());
    let mut fact_count = 0;
    for &(relation, arity, input) in scenario.relations {
        let rows = if input {
            let path = fact_dir.join(format!("{relation}.facts"));
            fact_text::read(&path, usize::from(arity), threads)
                .map_err(|error| format!("{}: {error}", path.display()))?
        } else {
            Vec::new()
        };
        fact_count += rows.len() / usize::from(arity);
        facts.push(rows);
    }
    let read_ns = started.elapsed().as_nanos();

    let prepared_rules = PreparedRules::new(scenario)?;
    let atoms = prepared_rules.atoms();
    let rules = prepared_rules.rules(&atoms);
    let relations: Vec<PreparedRelation<'_>> = scenario
        .relations
        .iter()
        .map(|&(name, arity, input)| PreparedRelation { name, arity, input })
        .collect();
    let fact_slices: Vec<&[u32]> = facts.iter().map(Vec::as_slice).collect();
    let plan = Demand::prepared_builder(&PreparedSource {
        domain,
        relations: &relations,
        rules: &rules,
        facts: &fact_slices,
    })
    .max_rows(max_rows)
    .policy(policy)
    .threads(threads)
    .build()?;
    drop(fact_slices);
    drop(facts);
    let mut workspace = plan.workspace()?;
    let prepare_ns = started.elapsed().as_nanos() - read_ns;

    #[cfg(feature = "instrument")]
    let evaluation = if count {
        plan.evaluate_counted_into(&mut workspace)?
    } else {
        plan.evaluate_into(&mut workspace)?
    };
    #[cfg(not(feature = "instrument"))]
    let evaluation = {
        let _ = count;
        plan.evaluate_into(&mut workspace)?
    };
    let eval_ns = started.elapsed().as_nanos() - read_ns - prepare_ns;

    let output = plan
        .relation(scenario.output)
        .ok_or("output relation is not declared")?;
    let arity = scenario
        .relations
        .iter()
        .find(|r| r.0 == scenario.output)
        .map(|r| usize::from(r.1))
        .ok_or("output relation is not declared")?;
    let rows = plan.rows(&workspace, output)?;
    std::fs::create_dir_all(out_dir)?;
    fact_text::write_batched(
        &out_dir.join(format!("{}.csv", scenario.output)),
        rows,
        arity,
        threads,
        batching,
    )?;
    let write_ns = started.elapsed().as_nanos() - read_ns - prepare_ns - eval_ns;
    let total_ns = started.elapsed().as_nanos();
    let run_peak_rss_kib = status_kb("VmHWM:");

    let mut report = serde_json::json!({
        "scenario": name,
        "domain": domain,
        "facts": fact_count,
        "output_tuples": rows.len() / arity,
        "derived": evaluation.derived,
        "delta_probes": evaluation.probes,
        "candidates": evaluation.candidates,
        "index_lookups": evaluation.lookups,
        "rounds": evaluation.rounds,
        "read_ns": read_ns as u64,
        "prepare_ns": prepare_ns as u64,
        "eval_ns": eval_ns as u64,
        "write_ns": write_ns as u64,
        "total_ns": total_ns as u64,
        "peak_rss_kib": run_peak_rss_kib,
    });

    #[cfg(feature = "instrument")]
    {
        report["workspace_bytes"] = plan.workspace_bytes().into();
        report["indexes"] = serde_json::Value::Array(plan.index_plans().into_iter().map(|index| serde_json::json!({
            "relation": index.relation, "mask": index.mask, "key_space": index.key_space,
            "direct": index.direct, "grows": index.grows, "slots": index.slots,
        })).collect());
        report["membership"] = serde_json::Value::Array(plan.membership_plans().into_iter().map(|member| serde_json::json!({
            "relation": member.relation, "universe": member.universe, "capacity": member.capacity,
            "bitmap": member.bitmap, "slots": member.slots,
        })).collect());
    }
    if check {
        let encode_started = Instant::now();
        let encoding = plan.prepared_encoding()?;
        let encode_ns = encode_started.elapsed().as_nanos();
        let certificate_started = Instant::now();
        let certificate = plan.certificate(&workspace)?;
        let certificate_ns = certificate_started.elapsed().as_nanos();
        if verify_first {
            // This is the first in-process admission on this freshly built plan.
            // Paired runs without the flag subtract the shared setup and check.
            let checked = plan.verify(&certificate)?;
            if checked.get(output as usize).map(Vec::len) != Some(rows.len()) {
                return Err("in-process checker output length differs".into());
            }
            std::hint::black_box(checked);
        }
        let check_started = Instant::now();
        let relations = derivation::check(Source::Prepared(&encoding), &certificate)
            .map_err(|rejection| format!("certificate rejected: {rejection:?}"))?;
        let check_ns = check_started.elapsed().as_nanos();
        let checked_peak_rss_kib = status_kb("VmHWM:");
        let established = relations
            .get(output as usize)
            .ok_or("checker returned no output relation")?;
        if sorted_keys(established, arity) != sorted_keys(rows, arity) {
            return Err("checker relation differs from the evaluator's".into());
        }
        report["derivations"] = certificate.rules.len().into();
        report["certificate_sha256"] = certificate_digest(&certificate).into();
        report["source_bytes"] = encoding.len().into();
        report["encode_ns"] = (encode_ns as u64).into();
        report["certificate_ns"] = (certificate_ns as u64).into();
        report["check_ns"] = (check_ns as u64).into();
        report["checked_peak_rss_kib"] = checked_peak_rss_kib.into();
        report["checker_agrees"] = true.into();
    }
    println!("{report}");
    Ok(())
}

/// SHA-256 over a derivation certificate's identity and columns, each column
/// as its length and then its little-endian words, as lowercase hex: equal
/// digests mean the same derivations in the same order.
fn certificate_digest(certificate: &ergodis_contract::derivation::DerivationCertificate) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(certificate.schema.as_bytes());
    hash.update(certificate.source_id);
    hash.update(certificate.fact_count.to_le_bytes());
    for column in [
        &certificate.rules,
        &certificate.premises,
        &certificate.tuples,
    ] {
        hash.update((column.len() as u64).to_le_bytes());
        for &word in column.iter() {
            hash.update(word.to_le_bytes());
        }
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Shortest costs from the sources by Dijkstra's algorithm over a dense
/// distance array; `u32::MAX` marks an unreachable node.
fn dijkstra(nodes: u32, links: &[Vec<u32>], sources: &[Vec<u32>]) -> Vec<u32> {
    let mut cost = vec![u32::MAX; nodes as usize];
    let mut done = vec![false; nodes as usize];
    for source in sources {
        cost[source[0] as usize] = 0;
    }
    loop {
        let next = (0..nodes as usize)
            .filter(|&n| !done[n] && cost[n] != u32::MAX)
            .min_by_key(|&n| cost[n]);
        let Some(node) = next else { break };
        done[node] = true;
        for link in links.iter().filter(|link| link[0] as usize == node) {
            let candidate = cost[node] + link[2];
            if candidate < cost[link[1] as usize] {
                cost[link[1] as usize] = candidate;
            }
        }
    }
    cost
}

fn route(nodes: u32, fact_dir: &Path, out_dir: &Path) -> Result<()> {
    let links = read_tuples(&fact_dir.join("link.facts"), 3)?;
    let sources = read_tuples(&fact_dir.join("source.facts"), 1)?;
    // Node identifiers and weights share one value table of integers.
    let domain = nodes.max(MAX_LINK_WEIGHT + 1);
    let source_tuples: Vec<u32> = sources.iter().map(|s| s[0]).collect();
    let link_tuples: Vec<u32> = links.iter().flatten().copied().collect();
    ergodis_rules::weighted_route::with_source(domain, &link_tuples, &source_tuples, |prepared| {
        let started = Instant::now();
        let source_bytes = weighted::encode_weighted_prepared(prepared)?;
        let admitted = weighted::admit_weighted_prepared(prepared)?;
        // Each relation, the frozen links included, holds at most this many rows.
        let row_capacity = domain.max(links.len() as u32);
        let plan = WeightedPlan::new(admitted.clone(), row_capacity, 1 << 24)?;
        let mut workspace = plan.workspace()?;
        let result = plan.evaluate(&mut workspace)?;
        let evaluate_ns = started.elapsed().as_nanos();

        let check_started = Instant::now();
        let result_bytes = weighted::encode_weighted_result_for_source(&result, &admitted)?;
        let envelope = weighted::encode_weighted_envelope(WeightedEnvelope {
            source_id: weighted::weighted_identity(&source_bytes),
            result_id: weighted::weighted_result_identity(&result_bytes),
        });
        ergodis_verify::weighted::verify(&source_bytes, &result_bytes, &envelope)?;
        let check_ns = check_started.elapsed().as_nanos();

        let rows = result.relation_counts[0] as usize;
        let expected = dijkstra(nodes, &links, &sources);
        let mut claimed = vec![u32::MAX; nodes as usize];
        for (&node, &cost) in result.tuples[..rows].iter().zip(&result.costs[..rows]) {
            claimed[node as usize] = cost;
        }
        if claimed != expected {
            return Err("evaluator costs differ from Dijkstra".into());
        }
        std::fs::create_dir_all(out_dir)?;
        let mut pairs: Vec<u32> = Vec::with_capacity(2 * rows);
        for (node, &cost) in claimed.iter().enumerate() {
            if cost != u32::MAX {
                pairs.extend_from_slice(&[node as u32, cost]);
            }
        }
        write_tuples(&out_dir.join("cost.csv"), &pairs, 2)?;
        println!(
            "{}",
            serde_json::json!({
                "scenario": "route",
                "nodes": nodes,
                "links": links.len(),
                "cost_rows": rows,
                "max_cost": claimed.iter().filter(|&&c| c != u32::MAX).max(),
                "evaluate_ns": evaluate_ns as u64,
                "check_ns": check_ns as u64,
                "source_bytes": source_bytes.len(),
                "result_bytes": result_bytes.len(),
                "checker_accepts": true,
                "dijkstra_agrees": true,
            })
        );
        Ok(())
    })
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: datalog_process emit SCENARIO DOMAIN FACT_DIR \
                 | run|check [--verify-first] [--threads N] [--write-interval-ms MS] [--write-buffer-mib MIB] \
                   SCENARIO DOMAIN FACT_DIR OUT_DIR [MAX_ROWS] \
                 | route NODES FACT_DIR OUT_DIR";
    let verify_first = if let Some(at) = args.iter().position(|arg| arg == "--verify-first") {
        args.remove(at);
        true
    } else {
        false
    };
    let mut threads = 1usize;
    if let Some(at) = args.iter().position(|arg| arg == "--threads") {
        threads = args.get(at + 1).ok_or(usage)?.parse()?;
        args.drain(at..at + 2);
    }
    #[allow(unused_mut)]
    let mut policy = Policy::Auto;
    #[cfg(feature = "instrument")]
    if let Some(at) = args.iter().position(|arg| arg == "--policy") {
        policy = match args.get(at + 1).ok_or(usage)?.as_str() {
            "auto" => Policy::Auto,
            "sparse-indexes" => Policy::SparseIndexes,
            "sparse-membership" => Policy::SparseMembership,
            "sparse" => Policy::Sparse,
            "direct" => Policy::Direct,
            "auto-undemoted" => Policy::AutoUndemoted,
            _ => return Err("unknown addressing policy".into()),
        };
        args.drain(at..at + 2);
    }
    let count = if let Some(at) = args.iter().position(|arg| arg == "--count") {
        args.remove(at);
        if !cfg!(feature = "instrument") {
            return Err("--count needs the `instrument` feature".into());
        }
        if threads != 1 {
            return Err("--count needs one thread".into());
        }
        true
    } else {
        false
    };
    let mut batching = fact_text::WriteBatching::default();
    if let Some(at) = args.iter().position(|arg| arg == "--write-interval-ms") {
        let ms: u64 = args.get(at + 1).ok_or(usage)?.parse()?;
        batching.min_interval = std::time::Duration::from_millis(ms);
        args.drain(at..at + 2);
    }
    if let Some(at) = args.iter().position(|arg| arg == "--write-buffer-mib") {
        let mib: usize = args.get(at + 1).ok_or(usage)?.parse()?;
        batching.max_bytes = mib << 20;
        args.drain(at..at + 2);
    }
    if threads == 0 {
        return Err("--threads must be at least one".into());
    }
    if threads > 1 && !ergodis_rules::PARALLEL {
        return Err("--threads above one needs the `parallel` feature".into());
    }
    let (mode, rest) = args.split_first().ok_or(usage)?;
    if verify_first && mode != "check" {
        return Err("--verify-first requires check mode".into());
    }
    if mode == "route" {
        let nodes: u32 = rest.first().ok_or(usage)?.parse()?;
        let fact_dir = PathBuf::from(rest.get(1).ok_or(usage)?);
        let out_dir = PathBuf::from(rest.get(2).ok_or(usage)?);
        return route(nodes, &fact_dir, &out_dir);
    }
    let domain: u32 = rest.get(1).ok_or(usage)?.parse()?;
    let name = rest[0].as_str();
    let fact_dir = PathBuf::from(rest.get(2).ok_or(usage)?);
    match mode.as_str() {
        "emit" => emit(name, domain, &fact_dir),
        "run" | "check" => {
            let out_dir = PathBuf::from(rest.get(3).ok_or(usage)?);
            let max_rows = match rest.get(4) {
                Some(bound) => bound.parse()?,
                None => ergodis_rules::demand::MAX_ROWS,
            };
            let settings = Settings {
                max_rows,
                threads,
                batching,
                check: mode == "check",
                verify_first,
                policy,
                count,
            };
            run(name, domain, &fact_dir, &out_dir, settings)
        }
        _ => Err(usage.into()),
    }
}
