# Scalar plan and feature semantics

Scalar plans compute bounded integer expressions used to diagnose or order
search. This guide specifies the plan language (`PlanSpec`) and feature
operation graphs (`FeatureDag`). Neither grants permission to prune exact
search. See [the glossary](glossary.md) for shared terms.

## Plan documents and typing

PlanSpec has schema, name, PlanRole, PlanOutput, optional PlanScope, and a
nonempty post-order PlanOp program. The schema/name/program are bounded at
compile time. Name is ledger/display metadata and is intentionally excluded
from CompiledPlan hash; role, output, scope, and program are included.

The executable compilation domain is exact: `schema` equals
`ergodis-attack-plan-v0`; `name` is nonempty UTF-8 and at most 96 bytes;
`program` contains 1 through 128 operations; the maximum operand-stack depth
is 64; and the supplied field schema contains at most 65,535 entries. An empty
field schema is valid when no operation or scope names a field. The text
front-end has its own source limits, but cannot widen these compiled limits.

PlanRole is Diagnostic or Ordering. PlanOutput is Predicate or Score. These
operational tags are not SearchMode, origin, validation status, coverage, or
authority. Predicate plans must leave Boolean result; score plans must leave
integer result. Internally Booleans evaluate as 0 or 1.

There are two sorts: integer and Boolean. Field and Const produce integer;
Bool produces Boolean. Arithmetic requires integer operands. Equality requires
both operands to have the same sort. Ordered comparisons require integers.
And, Or, and Not require Booleans. Select requires Boolean condition and equal
branch sort. A valid program leaves exactly one result and never needs more
than the fixed stack limit.

For a stack `S` with top at the right, an operation of arity `a` consumes the
rightmost `a` values and pushes its result: its depth transition is
`|S| -> |S| - a + 1`. Compilation rejects underflow, a resulting depth above
64, and a final depth other than one. Let `I` mean an `i64` integer and `B`
mean Boolean encoded as `0` or `1`. The complete operation contract is:

| Operations | Stack step and types | Result |
| --- | --- | --- |
| `Field(name)`, `Const(value)` | `S -> S,I` | named input or literal `i64` |
| `Bool(value)` | `S -> S,B` | `0` or `1` |
| `Add`, `Sub`, `Mul` | `S,I,I -> S,I` | checked signed arithmetic |
| `Mod` | `S,I,I -> S,I` | checked Euclidean remainder |
| `Div` | `S,I,I -> S,I` | checked signed quotient, truncated toward zero |
| `Gcd` | `S,I,I -> S,I` | nonnegative greatest common divisor |
| `GaussianNorm` | `S,I,I -> S,I` | `a*a + b*b` |
| `EisensteinNorm` | `S,I,I -> S,I` | `a*a - a*b + b*b` |
| `Min`, `Max` | `S,I,I -> S,I` | ordinary signed minimum or maximum |
| `Eq`, `Ne` | `S,T,T -> S,B` where `T` is `I` or `B` | equality or inequality |
| `Lt`, `Le`, `Gt`, `Ge` | `S,I,I -> S,B` | signed comparison |
| `And`, `Or` | `S,B,B -> S,B` | strict Boolean conjunction or disjunction |
| `Not` | `S,B -> S,B` | Boolean complement |
| `Abs`, `PopCount`, `Parity`, `Legendre(p)` | `S,I -> S,I` | signed magnitude / bit count / magnitude parity / Legendre symbol; `p` is an odd prime `u16` |
| `Select` | `S,B,T,T -> S,T` where `T` is `I` or `B` | second value when condition is true, third when false |

Compilation accepts an empty field schema for constant-only programs. Otherwise
it bounds schema width to the u16 physical field-index domain and rejects empty
or duplicate field names before resolution. It checks schema, plan name/program,
field references, scope, stack arity/types, and output type. Public row
evaluation requires exact compiled width before scope access.

## Source syntax

Plan text and expression JSON lower to the same PlanSpec. Text has bounded
bytes, tokens, depth, names, and AST work. It accepts quoted field names and
decimal/hexadecimal integers with underscores. Unary minus is literal syntax;
the minimum signed integer is accepted. Text precedence, from loosest to
tightest, is `||`, `&&`, equality, ordered comparison, `+`/`-`, `*`, and unary
`!`; operators at one level associate left. Parentheses override precedence.

Functions are `abs`, `popcount`, `parity`, `min`, `max`, `mod`, `div`, `gcd`,
`gaussian_norm`, `eisenstein_norm`, `legendre`, and `select`. Legendre modulus
is a literal and compile-valid only for odd primes fitting u16. Formatting is
canonical and parse/format/parse preserves the expression meaning. Bytecode
JSON and expression JSON reject unknown fields.

## Evaluation

Public `CompiledPlan::evaluate_row` requires exactly the compiled field count.
An in-scope plan evaluates its post-order operations with checked arithmetic.
Out of scope evaluation is integer zero for both output kinds; scope is a field
and 64-bit mask, and applies only when its field value is in 0 through 63 with
the corresponding mask bit set. This is semantic, not merely an optimization.
The lower-level public `applies` helper has the same exact-width row
precondition; callers that need validation must use `evaluate_row` first.

Arithmetic uses checked signed add, subtract, multiply, absolute value, and
quadratic norms. `div(a,b)` is checked signed integer division. `mod(a,b)` is
the nonnegative Euclidean remainder. Division by zero, remainder by zero, the
signed minimum divided or remaindered by minus one, and every
overflow are errors. `gcd` is nonnegative and errors when its mathematical
result cannot fit signed i64; `gcd(0,0)` is zero. Gaussian norm is `a²+b²`; Eisenstein norm is
`a²-a*b+b²`; both are checked in evaluation order. The norm evaluator first
checks `a*a`, then `b*b`, then (for Eisenstein) `a*b`, then the subtraction,
then the final addition. Thus a mathematically representable final norm can
still fail because a specified intermediate does not fit `i64`. Popcount and
parity use unsigned magnitude, so the signed minimum has magnitude 2^63.
Legendre returns 0 for zero residue, 1 for quadratic residue, and -1
otherwise.

The integer range is `[-2^63, 2^63-1]`. `div` and `mod` intentionally do not
form a quotient/remainder pairing: division truncates toward zero, while
remainder is Euclidean. In particular, `i64::MIN % -1` is rejected because the
underlying checked remainder operation rejects that operand pair, even though
the mathematical remainder would be zero.

Comparisons return Boolean 0/1. And and Or are strict operations over already
evaluated Boolean operands; scalar plan expressions do not short-circuit.
Not maps zero to one and one to zero. Select chooses then when condition is
nonzero, otherwise else; its condition is type-checked Boolean. Predicate batch
observation is nonzero, while score batch observation is its integer value.

The compiler may fuse field/constant comparisons and compile a small predicate
truth table. These physical forms must preserve the logical semantics above.
Tracing uses unfused operations for diagnostics; tracing is not a second
language and cannot affect result, scope, or authority.

## FeatureDag

FeatureDag nodes are canonical hash-consed operations in topological order.
FeatureId denotes this canonical node order. A DAG has positive bounded input
count, degree bound, and node bound. Nodes are Input, Constant, Add, Sub, Mul,
Mod, Abs, GaussianNorm, or EisensteinNorm. Inputs index the supplied row; all
other inputs must be earlier nodes. Evaluation requires exact input width and a
workspace whose length equals DAG length.

Feature arithmetic uses the same checked signed add/sub/mul/abs/norm semantics
as plans. Feature modulus is Euclidean remainder by a positive u16 modulus.
Overflow is an evaluation error. Feature DAG output is the topologically ordered vector of
all node values, not only a selected root. Snapshot restoration verifies
canonical topological construction; simplification uses only universal algebraic
identities, never observed corpus data.

`feature_term_program` lowers a selected supported FeatureDag root into PlanOp
without recursion. Where every operation needed by that root succeeds, the
lowered plan returns that root's value for the shared operations. This is not
unconditional error equivalence: `FeatureDag::evaluate` evaluates every DAG
node, while lowering follows selected-root dependencies; a simplification can
also discard an expression which would have failed. Lowering does not transfer
DAG identity, sharing, degree, feature provenance, or proof authority into
PlanSpec. Feature presentation transitions/bundles prove only deterministic
feature replay and explicitly carry no proof authority.

## Errors and boundaries

Unknown fields, invalid scope, invalid source syntax, wrong stack/result sort,
resource limits, bad Legendre modulus, and arithmetic faults fail closed. A
compiled plan hash, feature snapshot, deterministic feature transition, batch
score, or successful lowering is not a theorem/parameter validation artifact.
Search mode, theorem origin, parameter origin, validation scope, and solver
admission remain separate metadata contracts.

The reference conformance suites may exercise these semantics, but they are not
machine-checked proofs and do not change this authority boundary.

## Executable reference and conformance

`python/plan_semantics.py` defines a simple checked-integer postfix evaluator and
emits `tests/fixtures/plan_semantics.json`. It uses Python integers with explicit
`i64` checks, rather than the compiled/fused Rust representation. It models the
chosen well-typed corpus and is not a complete JSON/parser/compiler-error oracle.
`crates/plan/tests/plan_semantics.rs` compares Rust values and evaluation errors, tests cold
compilation rejection separately, and covers source formatting/JSON lowering.
An exhaustive Rust `PlanOp` match forces review when the language grows.

`crates/plan/tests/feature_lowering_semantics.rs` checks selected roots across all FeatureOp
forms on 1,984 deterministic rows, reachable/unrelated overflow, and expanded
bytecode limits. Successful native tests are finite conformance evidence, not
machine-checked compiler proofs. Scalar/text APIs belong to the default-feature
`ergodis_plan::scalar` module; `ergodis_plan::control` retains compatibility reexports
when `ergodis-plan/native` is enabled. Native control APIs remain host-specific.
Compiling the portable library for WASM does not itself establish browser
execution parity or expose a JavaScript scalar evaluation API.

The compiled plan hash identifies logical syntax under the current implementation.
It does not include field-schema order, compiler version, feature-extractor
semantics or target; callers must bind those contexts separately before treating
an artifact as reusable. Renaming the display name leaves the hash unchanged.

## Portable ownership and feature-batch input

Use `ergodis_plan::scalar` for plan types, text parsing/lowering, compilation and
feature-batch evaluation. `ScalarError` describes language/codec errors;
`control::ControlError` is a compatibility alias with the same variants.
The compiled predicate retains exact size/alignment assertions: 24/8 bytes on
64-bit targets and 16/8 on the supported wasm32 target. Record fields and native
layout are physical guards, not serialized ABI promises.
The native control module also reexports these types.

`FeatureBatch::read_jsonl_from` accepts a host-supplied buffered reader and
explicit `FeatureBatchReadLimits`: rows, cells, total bytes and per-line bytes.
Byte limits count raw UTF-8 bytes including LF or CRLF delimiters, not characters.
The codec validates resource bounds before materializing the batch; callers
choose limits appropriate to their host. It does not open paths or fetch data.
Native filesystem wrappers and browser asynchronous byte acquisition belong
outside this language module. JSONL output uses the existing writer API.

The legacy `FeatureBatch::read_jsonl(path, max_rows, max_cells)` remains available
with `ergodis-plan/native`. Its compatibility behavior bounds rows/cells but does not
add new byte limits. New untrusted-input integrations should use the explicit
bounded stream API. Limits are resource policy, not evidence authority.

## Preservation obligations for later optimizations

A rewrite of a strict PlanSpec program must preserve both its result and its
error domain on in-scope rows, not merely equality of the corresponding
unbounded integer polynomial. An identity that removes overflowing work or
introduces lazy branches can change observable behavior. A deliberately weaker
preservation contract must declare its input-domain precondition rather than
silently change this language. Whole-DAG versus selected-root evaluation is
already a different observation boundary and is tested as such.
