# Rel module provider

This `cdylib`/`rlib` crate exposes one bounded Rel evaluation plan through the
existing `ergodis-modules` ABI v1. It owns the source, the frontend workspace,
and normalized RIR until the host releases the plan.

## Source and capacity policy

`PREPARE` accepts raw source bytes in the `rel-source.utf8.v1` schema. It sends
those bytes directly through the frontend scanner, so invalid UTF-8 is
reported as the frontend's `InvalidUtf8` refusal. V1 limits source to 64 KiB
and uses fixed frontend pools: 65,536 tokens and nodes, depth 128, 2,048
symbols and values, 128 binders, 256 relations, 2,048 rules, 8,192 literals,
16,384 terms, and 16 disjuncts. Caller input cannot enlarge these reservations.

`WORKSPACE` accepts no payload (256 derived rows per relation), one
little-endian `u32` row bound from 1 through 4,096, or a UTF-8 JSON request
(`rel-workspace.json.v1`) with `version: 1`, `max_rows`, and an optional
`externals` array. Each external entry names one admitted input relation and
contains typed dictionary values as `{kind, text}` pairs. Relations must be
unique, rows must match the relation arity, and each typed value must already
exist in the dictionary bound to the prepared source bytes. Flattened relation
names must identify exactly one lowered input relation; ambiguous matches are
refused. The request is capped at 1 MiB, 256
external relations and 4,096 rows total; rows are canonicalized as sets by the
driver. Empty and 4-byte forms select no external seeds.

The cold provider preflight computes the canonical external-seed inventory
separately from the driver's evaluator normalization so it can bind offline
verification before evaluation. A parity test pins duplicate external rows and
rows overlapping source facts. This duplicates a small piece of set
normalization; consider factoring it into one shared cold helper if that can be
done without adding work to the evaluator's derivation path.

Every generated Demand plan is checked using its actual `workspace_bytes()`
immediately before the backing workspace is allocated. At evaluation, the
provider subtracts retained frontend pool bytes and owned source bytes from a
64 MiB reservation budget and applies the remainder to each layer's Demand
reservation. The summary reports frontend pool bytes and the largest Demand
reservation observed. This is not a whole-process RSS guarantee: retained
closure rows, certificate objects, external seed storage, the host's I/O
buffers, WASM code and runtime also add memory. Evidence input and output are
each limited to 16 MiB; offline verification has its own 64 MiB verifier
workspace budget.

The ordinary evaluator does not build or serialize certificate evidence.
Certificate generation is an explicit readout that may re-run the checked
evaluator; if its output buffer is short, the encoded evidence is cached up to
16 MiB and returned byte-for-byte on retry. `evaluate-summary` returns stable
source and result SHA-256 identities, counts, per-relation row counts and the largest observed layer
reservation. `relation-page` and `value-page` reconstruct typed output in
bounded pages of zero to 256 entries, keyed by the result identity. A zero
count returns metadata without entries, including for empty relations or
dictionaries. Re-reading pages uses the stored result and does not evaluate
again.

## ABI calls

The outer operation is one of the shared ABI v1 selectors. Handles are
nonzero `u64` values with the instance nonce in the high 32 bits. One instance
holds at most one plan and one workspace. Release the workspace before its
plan; destroying the instance releases both.

| Operation | Handle | Input | Output |
|---|---|---|---|
| `DESCRIBE` | zero | empty | static JSON descriptor |
| `PREPARE` | zero | raw UTF-8 Rel source, at most 64 KiB | 8-byte little-endian plan handle |
| `WORKSPACE` | plan | empty, 4-byte little-endian row bound, or `rel-workspace.json.v1` | 8-byte little-endian workspace handle |
| `EXECUTE` | workspace | 4-byte little-endian readout selector, then its payload | typed JSON readout |
| `RELEASE` | workspace, then plan | empty | empty |

`EXECUTE` readout selectors are:

| ID | Name | Payload after selector | Result |
|---:|---|---|---|
| 0 | `evaluate-summary` | empty | summary; evaluates once and retains the result |
| 1 | `evaluate-certified` | empty | opt-in source-bound certificate envelope |
| 2 | `verify-evidence` | evidence artifact JSON | offline verification; handle zero is allowed, a workspace handle additionally binds source bytes and the resolved external seed set to its plan; success includes hashes of exact artifact/source bytes and the checked result, public core contract/checker source identities, and the static `ergodis-rel-evidence-verifier/v1` schema/version label |
| 3 | `last-refusal` | empty, handle zero | structured refusal from the latest rejected call; clears only after a successful read |
| 4 | `relation-page` | relation ID, row offset, row count as three little-endian `u32`s | relation metadata and at most 256 tuples of dictionary IDs |
| 5 | `value-page` | value offset and count as two little-endian `u32`s | at most 256 typed dictionary entries |

Successful selector-2 JSON has `artifact_sha256`, `source_sha256`,
`result_sha256`, `core_contract_identity`, `core_checker_identity`, and
`rel_verifier` fields alongside the verification counts. The first three
identify the exact transferred artifact, its source bytes and checked result;
the next two come from the public core contract/checker identity functions.
`rel_verifier` is only a static schema/version label; it is not a hash of the
Rel verifier implementation or a toolchain attestation.

Unknown selectors return shared ABI v1 status `UNSUPPORTED` (4); malformed
known-selector payloads return `INVALID` (1). The descriptor keeps the shared
execution-contract schema exact and documents the numeric status map and the
two selector error cases in its top-level `status_policy` field.
Every rejected call has status-level failure and `written = 0`. A short
`last-refusal` output buffer leaves the refusal available for retry. A page
request checks its row/value range and arity product, encodes within the
descriptor's output cap, and compares the exact encoded size with host output
capacity before writing. Each JSON response has a documented
format in the descriptor; selector 0 is explicitly a summary, while selectors
4 and 5 provide the paged ordinary result.

## Validation

`cargo test -p ergodis-rel-module` exercises the ABI lifecycle directly,
including source UTF-8 refusals, bounded row/page requests, certificate
verification, nonce-bound release and transactional `written` behavior. The
`native_host` integration test additionally loads the built shared library via
`ergodis_modules::native::Provider::load` when
`ERGODIS_REL_MODULE_PATH` names the provider artifact. The crate is also
compiled for the selected WASM target so the same `Instance::call` and exported
ABI are checked without native loader dependencies.
