use super::*;
use std::collections::HashSet;

#[test]
fn flat_integer_oracle_handles_the_maximum_i32_endpoint() {
    let (_, problem) = integer_moment_spec(
        "integer-moment:flat:1:2147483647:4611686014132420609:2147483647:2147483647",
    )
    .unwrap();
    let result =
        flat_integer_moment_enumeration(problem, &mut [0], &mut [0], &mut [0; 2], &mut [0; 2]);
    assert_eq!(result, (1, hash_integer_moment_solution(&[i32::MAX])));
}

#[test]
fn flat_integer_oracle_matches_envelopes_at_integer_endpoints() {
    for values in [vec![i32::MIN], vec![i32::MAX - 1, i32::MAX], vec![-1, 0, 1]] {
        let degree = values.len();
        let problem = IntegerMomentProblem {
            degree: degree as u32,
            sum: values.iter().map(|&value| i64::from(value)).sum(),
            square_sum: values
                .iter()
                .map(|&value| i64::from(value) * i64::from(value))
                .sum(),
            minimum: values[0],
            maximum: values[degree - 1],
        };
        let mut workspace = IntegerMomentWorkspace::new(problem.degree).unwrap();
        let mut checksum = 0_u64;
        let expected = enumerate_integer_moments(problem, &mut workspace, |solution| {
            checksum = checksum.wrapping_add(hash_integer_moment_solution(solution));
        })
        .unwrap();
        let result = flat_integer_moment_enumeration(
            problem,
            &mut vec![0; degree],
            &mut vec![0; degree],
            &mut vec![0; degree + 1],
            &mut vec![0; degree + 1],
        );
        assert_eq!(result, (expected.solutions, checksum));
    }
}

#[test]
fn gf4_hamming_basis_is_projective_and_simplex_constant_weight() {
    let dimension = 4;
    let basis = gf4_hamming_dual_basis(dimension).unwrap();
    assert_eq!(basis.cols(), 85);
    let columns: HashSet<_> = (0..basis.cols())
        .map(|column| basis.column(column).into_vec())
        .collect();
    assert_eq!(columns.len(), basis.cols());
    assert!(columns.iter().all(|column| {
        column.iter().any(|&entry| entry != 0)
            && column.iter().find(|&&entry| entry != 0) == Some(&1)
    }));

    for packed in 1..4usize.pow(dimension as u32) {
        let mut weight = 0;
        for column in 0..basis.cols() {
            let mut value = FieldElement::<Gf4>::new(0).unwrap();
            for row in 0..dimension {
                let factor = FieldElement::<Gf4>::new((packed >> (2 * row)) as u8 & 3).unwrap();
                let entry = FieldElement::<Gf4>::new(basis.row(row)[column]).unwrap();
                value = value + factor * entry;
            }
            weight += usize::from(value.value() != 0);
        }
        assert_eq!(weight, 64);
    }
}

#[test]
fn lcg_jump_matches_scalar_steps() {
    for steps in [0, 1, 2, 3, 17, 1_000, 1_000_000] {
        let mut scalar = 0xA17E_5EEDu64;
        for _ in 0..steps {
            next_u32(&mut scalar);
        }
        assert_eq!(advance_lcg(0xA17E_5EED, steps), scalar);
    }
}

#[test]
fn streaming_fixture_matches_materialized_problem_and_witness() {
    let materialized = graded_scheduler_problem_with(4, 2, 80, 64, 2719080173, true).unwrap();
    let streaming = graded_scheduler_problem_streaming_4(2, 80, 64, 2719080173).unwrap();
    assert_eq!(
        streaming.solve_adaptive().unwrap(),
        materialized.solve_adaptive().unwrap()
    );
}

fn run_variant(variant: &str, repetitions: u32) -> anyhow::Result<()> {
    run(Args {
        variant: variant.to_owned(),
        repetitions,
    })
}

#[test]
fn every_variant_named_in_full_runs() {
    for variant in named_variants() {
        run_variant(variant, 1).unwrap_or_else(|error| panic!("{variant}: {error}"));
    }
}

/// Small parameters for each backend of each family.
fn small_variant(family: &str, backend: &str) -> String {
    let parameters = match (family, backend) {
        ("application", "ceph" | "ceph-zdd" | "ceph-reliability") => "rust:2:2",
        ("application", "ceph-aggregate") => "rust:2:2:2",
        ("application", "azure") => "rust:2:2",
        ("application", "rdag") => "rust:2:2",
        ("application", "qc") => "rust:5:2",
        ("application", "vector") => "rust:4:2",
        ("application", "gpu" | "gpu-compiled") => "rust:8:2:1",
        ("character-sum", _) => "7:2:1",
        ("defect", _) => "",
        ("hall", _) => "4:6:500:2:1",
        // The multiset {1, 2}: sum 3 and square sum 5.
        ("integer-moment", _) => "2:3:5:1:2",
        ("jin-fu-hamming", _) => "3",
        ("linear-span", _) => "3:6:1",
        ("orbit-grid", _) => "3:2:4:1",
        ("prime-arithmetic", _) => "",
        ("projective-action", _) => "4",
        ("root-execution", _) => "4:2:1",
        ("scheduler-graded-grid", _) => "4:2:3:4:1",
        ("scheduler-grid", _) => "2:2:3:2:1",
        ("scheduler-heterogeneous-grid", _) => "2:2:3",
        ("selector", _) => "5",
        ("semantic-anchor", _) => "3:2",
        ("transfer-tower", _) => "2:2",
        _ => panic!("no small parameters for {family}:{backend}"),
    };
    let backend = backend.replace("<threads>", "2");
    match parameters {
        "" => format!("{family}:{backend}"),
        parameters => format!("{family}:{backend}:{parameters}"),
    }
}

#[test]
fn every_listed_backend_runs_its_workload() {
    for family in &FAMILIES {
        for backend in family.backends {
            let variant = small_variant(family.name, backend);
            let result = run_variant(&variant, 1);
            if cfg!(not(feature = "parallel")) && backend.ends_with("<threads>") {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("parallel feature"), "{variant}: {error}");
            } else {
                result.unwrap_or_else(|error| panic!("{variant}: {error}"));
            }
        }
    }
}

#[test]
fn a_bad_backend_is_refused_with_its_family_backends() {
    for (variant, message) in [
        (
            "prime-arithmetic:bogus",
            "unknown backend `bogus` for `prime-arithmetic`; its backends are gf7, gf7-typed",
        ),
        (
            "selector:bogus:3",
            "unknown backend `bogus` for `selector`; its backends are dense, sparse",
        ),
        (
            "linear-span:bogus:4:8:1",
            "unknown backend `bogus` for `linear-span`; its backends are gray, bz, auto, recompute",
        ),
        (
            "jin-fu-hamming:bogus:2",
            "unknown backend `bogus` for `jin-fu-hamming`; its backends are rust, certificate, \
             cache-cold, cache-warm, auto-one, auto-zero-budget",
        ),
        (
            "scheduler-grid:parallel-workspace-0:2:2:3:2:1",
            "unknown backend `parallel-workspace-0` for `scheduler-grid`; its backends are \
             flat, flat-workspace, dense, adaptive, parallel-workspace-<threads>",
        ),
        (
            "scheduler-heterogeneous-grid:parallel-x:2:2:3",
            "unknown backend `parallel-x` for `scheduler-heterogeneous-grid`; its backends are \
             adaptive, parallel-<threads>",
        ),
    ] {
        for repetitions in [0, 1] {
            let error = run_variant(variant, repetitions).unwrap_err().to_string();
            assert_eq!(error, message);
        }
    }
}

const SCHEDULER_GRID: &str = "scheduler-grid takes 2 to 64 resources, a capacity of at most \
     65535, at most 10000 demands and 1 to 64 options";
const GRADED_GRID: &str = "scheduler-graded-grid takes 4 to 64 resources, a capacity of at most \
     65535, at most 10000 demands and 1 to 64 options";
const ORBIT_GRID: &str = "orbit-grid takes at most 16384 families, 1 to 64 options and a width \
     of 1 to 64";
const TRANSFER_TOWER: &str = "transfer-tower takes a depth of 1 to 16 and a fanout of 1 to 16";

fn out_of_range(variant: &str, takes: &str) -> String {
    format!("benchmark variant `{variant}` is out of range; {takes}")
}

#[test]
fn malformed_parameters_are_errors_not_panics() {
    for (variant, message) in [
        (
            "hall:bitmap:0:0:50:1:1",
            "hall takes 0 < left <= right and a density of at most 1000 per mille",
        ),
        (
            "hall:bitmap:2:1:50:1:1",
            "hall takes 0 < left <= right and a density of at most 1000 per mille",
        ),
        (
            "hall:bitmap:2:2:1001:1:1",
            "hall takes 0 < left <= right and a density of at most 1000 per mille",
        ),
        (
            "linear-span:gray:0:8:1",
            "linear-span takes a rank of 1 to 63 and from rank to 65535 coordinates",
        ),
        (
            "linear-span:gray:4:3:1",
            "linear-span takes a rank of 1 to 63 and from rank to 65535 coordinates",
        ),
        ("selector:dense:0", "selector takes 1 to 3125 terms"),
        ("selector:dense:3126", "selector takes 1 to 3125 terms"),
        (
            "semantic-anchor:all:2:2",
            "semantic-anchor takes blocks of at least 3 points and at least one block, \
             with at most 64 points in all",
        ),
        (
            "semantic-anchor:all:65536:65536",
            "semantic-anchor takes blocks of at least 3 points and at least one block, \
             with at most 64 points in all",
        ),
        (
            "jin-fu-hamming:rust:2",
            "jin-fu-hamming takes a dimension of 3 to 15",
        ),
        (
            "application:rdag:rust:8:8",
            "rdag takes a positive width and layer count with at most 63 tasks in all",
        ),
        (
            "application:ceph:rust:1:1",
            "the ceph applications take a positive level count and at least 2 branches, \
             with fewer than 256 coordinates in all",
        ),
        (
            "application:ceph-zdd:rust:128:2",
            "the ceph applications take a positive level count and at least 2 branches, \
             with fewer than 256 coordinates in all",
        ),
        (
            "scheduler-grid:flat:1:2:3:2:1",
            &out_of_range("scheduler-grid:flat:1:2:3:2:1", SCHEDULER_GRID),
        ),
        (
            "scheduler-grid:dense:65:2:0:64:2",
            &out_of_range("scheduler-grid:dense:65:2:0:64:2", SCHEDULER_GRID),
        ),
        (
            "scheduler-grid:flat:2:2:10001:2:1",
            &out_of_range("scheduler-grid:flat:2:2:10001:2:1", SCHEDULER_GRID),
        ),
        (
            "scheduler-grid:flat:2:65536:3:2:1",
            &out_of_range("scheduler-grid:flat:2:65536:3:2:1", SCHEDULER_GRID),
        ),
        (
            "scheduler-grid:flat:2:2:3:65:1",
            &out_of_range("scheduler-grid:flat:2:2:3:65:1", SCHEDULER_GRID),
        ),
        (
            "scheduler-graded-grid:flat:3:2:3:4:1",
            &out_of_range("scheduler-graded-grid:flat:3:2:3:4:1", GRADED_GRID),
        ),
        (
            "scheduler-graded-grid:graded-dense:65:2:3:4:1",
            &out_of_range("scheduler-graded-grid:graded-dense:65:2:3:4:1", GRADED_GRID),
        ),
        (
            "scheduler-heterogeneous-grid:adaptive:100000:2:3",
            &out_of_range(
                "scheduler-heterogeneous-grid:adaptive:100000:2:3",
                "scheduler-heterogeneous-grid takes 2 to 64 resources, a capacity of at most \
                 65535 and at most 10000 demands",
            ),
        ),
        (
            "orbit-grid:rust:16385:4:6:1",
            &out_of_range("orbit-grid:rust:16385:4:6:1", ORBIT_GRID),
        ),
        (
            "orbit-grid:rust:8:4:65:1",
            &out_of_range("orbit-grid:rust:8:4:65:1", ORBIT_GRID),
        ),
        (
            "transfer-tower:rust:17:2",
            &out_of_range("transfer-tower:rust:17:2", TRANSFER_TOWER),
        ),
        (
            "transfer-tower:rust-stream:2:0",
            &out_of_range("transfer-tower:rust-stream:2:0", TRANSFER_TOWER),
        ),
        (
            "root-execution:direct:67108865:1:1",
            &out_of_range(
                "root-execution:direct:67108865:1:1",
                "root-execution takes at most 67108864 roots",
            ),
        ),
        (
            "character-sum:horner:7:4097:1",
            &out_of_range(
                "character-sum:horner:7:4097:1",
                "character-sum takes a degree of at most 4096",
            ),
        ),
        // Errors of the solvers for parameters within the ranges, which
        // used to panic.
        (
            "integer-moment:envelope:1:1:0:65:7",
            "an integer-moment problem needs positive degree and an ordered value interval",
        ),
        (
            "scheduler-grid:dense:64:64:64:64:64",
            "scheduler input or state exceeds its compact representation",
        ),
        (
            "scheduler-graded-grid:dense:64:2:3:4:1",
            "scheduler input or state exceeds its compact representation",
        ),
        (
            "scheduler-graded-grid:graded-dense:64:2:3:4:1",
            "scheduler input or state exceeds its compact representation",
        ),
        (
            "transfer-tower:rust:16:16",
            "cost or state count exceeds its compact representation",
        ),
        (
            "scheduler-graded-grid:graded-stream:6:2:3:4:1",
            "the streaming backends of scheduler-graded-grid take exactly 4 resources",
        ),
        (
            "defect:flip-scalar:20",
            &out_of_range(
                "defect:flip-scalar:20",
                "defect takes a budget of at most 19",
            ),
        ),
        (
            "orbit-grid:rust:2:0:3:1",
            &out_of_range("orbit-grid:rust:2:0:3:1", ORBIT_GRID),
        ),
        (
            "integer-moment:flat:0:0:0:0:0",
            &out_of_range(
                "integer-moment:flat:0:0:0:0:0",
                "integer-moment takes a degree of 1 to 4096",
            ),
        ),
        // GF(64) has 64^4 + 64^3 + 64^2 + 64 + 1 = 17043521 points in
        // projective 4-space.
        (
            "projective-action:flat:17043522",
            "projective-action takes at most 17043521 points",
        ),
        (
            "hall:bitmap:2:2",
            "malformed benchmark variant `hall:bitmap:2:2`; write \
             hall:<backend>:<left>:<right>:<density-per-mille>:<graphs>:<seed>",
        ),
    ] {
        let error = run_variant(variant, 1).unwrap_err().to_string();
        assert_eq!(error, message, "{variant}");
    }
}
