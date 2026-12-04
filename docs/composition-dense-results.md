# Dense composition results

`composition-result.le.v1` carries the complete `composition_io::ComposeOutput`:
feasibility, optional cost, ordered local matrix labels, compiled-label count
and examined-transition count. It uses the [common dense envelope](dense-certificate-envelope.md),
`write_dense`, `DenseReader` and the explicit `composition_dense::DECODERS`
registration. No JSON is embedded in the payload.

`PreparedComposition::new(document)` reads the existing `ComposeInput` JSON,
applies the browser's geometry limits and prepares its identity without solving.
`solve_dense` consumes that input once, calls the existing serial composition
solver and finishes the common writer's byte output and flush. Invalid algebra
or unsupported fields still return the existing solver error. There is no
partial or refused-result payload. The existing `composeJson` entry point and
its result schema remain available.

## Exact request binding

The source identity is SHA-256 over, in this order:

1. ASCII `composition-result-source-v1`, without a terminator.
2. The original UTF-8 document byte count as u32 little endian.
3. Those exact UTF-8 bytes.

The binding includes the prime or extension-field declaration, inner entries
and costs, optional distinct target table and its selected block, ordered outer
blocks and embedded target. Whitespace, JSON member order and equivalent field
declarations change the identity. There is no implicit reserialization,
sorting, deduplication or source renaming in this binding.

Input limits match the existing browser entry point: at most 1 MiB of JSON,
1 through 256 outer blocks, 1 through 4,096 entries per inner table, and
1 through 4,096 elements per matrix. Geometry admission checks matching block,
inner and target dimensions. Algebraic admission and duplicate-label minimum
cost handling remain the solver's existing behavior. All supported prime
fields and the existing GF(4) presentation use the same format.

## Payload bytes

All integers are fixed-width little endian, with no padding. A matrix's data
is row-major and has one u8 per finite-field element.

| Offset | Width | Field |
|---|---|---|
| 0 | 4 | Payload version u32 = 1 |
| 4 | 4 | Feasible u32, exactly 0 or 1 |
| 8 | 4 | Cost u32, zero placeholder when infeasible |
| 12 | 4 | Local-label count L, u32 |
| 16 | 8 | Compiled-label count, u64 |
| 24 | 8 | Examined-transition count, u64 |
| 32 | variable | L ordered matrix records |

Each matrix is rows u32, columns u32, element count C u32, then C bytes.
Both dimensions are positive; C equals their product and is at most 4,096.
The total body length is 32 + sum(12 + C) bytes. A feasible result has 1..256
matrices and a present cost, including a possible cost of zero. Infeasibility
has L = 0, no matrices and a zero cost placeholder. Both work counts are
positive; the compiled-label count is at most u32::MAX, matching the kernel's
compact record index space. The u64 transition counter is retained exactly.

The common reader checks exact lengths, reserved envelope fields, padding,
format, optional expected identity, complete consumption and EOF. Matrix and
record counts are checked against remaining bytes and caller limits before
allocation. Unknown versions and flags, inconsistent matrix counts/products,
noncanonical negative results, truncation and trailing bytes refuse.
`BROWSER_LIMITS` allows 2 MiB of dense input, two million records, nesting 16
and 16 MiB of inspection JSON; callers can pass tighter `DecodeLimits`.

## Inspection and replay

The registered JSON projection has the same payload field names and matrix
objects as `ComposeOutput`. The common writer projects the two u64 work
counts as decimal strings. `PreparedComposition::result_json` instead returns
the existing result JSON schema, including its numeric counter fields, after
reading the bytes with the retained expected identity through the common
reader. This compatibility view preserves the existing browser result shape;
it grants no checking authority.

`replay_bytes(bytes, original_document, limits)` independently binds the exact
original document and replays a feasible witness. It looks up each local label
in the original applicable inner table, uses the existing minimum-cost rule
for duplicate labels, checks their summed cost, and reconstructs the target
with the existing finite-field matrix multiplication and addition operations.
Before witness replay it rebuilds the reachable-label table with the existing
composition compiler and requires its size to equal `compiled_labels`. This
checks the request-determined table cardinality by re-evaluation, rather than
an independent counting algorithm, and can cost as much as composition.
Compilation and checking occur outside the browser clock. A changed compiled-label count or cost, invalid local label,
wrong dimensions or a different original request is rejected.

This replay proves witness feasibility and its cost, and checks the compiled
label count by re-evaluation. It does not establish minimum cost,
`transitions_examined` accuracy or an infeasibility theorem. Transition work
remains a producer claim: structurally valid changes to that count are accepted
by replay and inspection. A negative answer is retained as a producer claim,
and this positive-witness replay
explicitly refuses it. Independent negative or optimality checking requires
additional evaluation or proof. Inspection and source identity equality do
not turn these claims into verified facts.

## Browser clock boundary

The repair worker constructs `CompositionDenseRequest` before starting its
clock. Its `solveDense()` call includes construction, solving, witness readout
and complete dense byte output into the returned `Uint8Array`. The worker
stops the clock immediately afterward. `resultJson(bytes)`, JSON parsing,
transport and page-side witness replay follow outside the clock. The worker
transfers the owned dense buffer with the unchanged result fields and marks
`clock_scope` as `dense certificate output`.

The live repair and shortcut pages use this boundary. Saved measurements and
historical timing values are not recomputed or relabelled.

## Validation

The shared native/actual WebAssembly corpus checks the byte-level golden
result and source digest, all supported primes, GF(4), rectangular geometry,
a distinct target table, duplicate-label minimum costs, zero-cost witnesses,
negative results, one-shot consumption, source mismatches and every payload
field class. Corruption cases reject changed compiled-label counts and witness
fields, and explicitly accept changed producer-claim transition counts. They
also cover malformed envelope fields, every strict prefix (including truncation
within every scalar and matrix field), trailing bytes and reader limits. The
matrix replay loop is allocation-counted after preparation and table-count
re-evaluation. It contains only local arithmetic and existing in-memory lookup
and matrix helpers; no allocation, clock, I/O or JSON operation occurs there.

```sh
cargo test --all-features --test formats composition_dense::
nix develop path:./nix#wasm -c python3 scripts/check-certificate-codec-wasm.py
nix run path:./nix#wasm-build
nix develop path:./nix#wasm -c node --test wasm/scripts/composition-dense.test.mjs
ERGODIS_BROWSER_SHOWCASE_ONLY=1 ERGODIS_SHOWCASE_PAGES=repair.html,shortcut.html \
  nix develop path:./nix#wasm -c node wasm/scripts/browser-smoke.mjs
```

Binding tests compare the full existing `composeJson` result, including
ordered labels and work counts, on both field presentations and the repair
page's larger inputs. The worker test checks clock ordering and ownership
transfer; the selected-page browser smoke checks the live repair worker and
both pages without changing saved measurements.
