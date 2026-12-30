# Checked recursive queries

`ergodis_runtime::recursive::RecursiveQuery` owns a finite weighted rule program,
its current least solution, and a bounded update sequence. It uses the admitted
rule contract described in `rule-contract.md`. A replacement names the expected
sequence, source digest and old aggregate fact value. Stale or invalid requests
fail without changing the held program, certificate or sequence. A successful
no-op consumes one revision, just like another accepted request.

Improvements propagate through a sparse frontier. Retractions restart from the
input facts so that a cycle cannot preserve values supported only by a removed
fact. Before committing an update, the runtime checks the proposed values with
the independent graph verifier. Source admission, workspace cloning, checking
and JSON serialization are cold operations; only the producer's propagation
loop has the allocation-free performance guarantee.

## Bound and trust

For N scalar variables over bounded nonnegative min-plus, N synchronous rounds
from infinity suffice. A finite value has a derivation tree whose leaves are
input facts and whose internal nodes are admitted products. If a variable
repeats along a branch, replace the higher subtree by the lower subtree with
the same variable. Nonnegative costs make this replacement no more expensive.
Repeating this pruning leaves a tree with at most N variables on every branch.
Minimizing these bounded-height derivations gives the least solution in the
information order (the greatest numerical fixed point reached from infinity).
A sum of 4294967295 or more stops at infinity during the rounds, where it cannot
improve a finite derivation. If that leaves a derivable fact infinite, the query
or the replacement is refused with `Error::CostLimit`, and a refused replacement
changes nothing ([the largest cost](rule-contract.md#the-largest-cost)).

This is the mathematical argument for the admission bound. The runtime also
enforces the bound and independently checks each concrete certificate; it does
not rely on an unbounded convergence loop. The Lean companion proves the N-round
bound for every program, as `WeightedRules.boundedMinPlus_iterate_fixed`. Its
certificate checker separately checks the iterate and fixedness for the supplied
formal program.

The runtime certificate uses `rounds = scalar_count`, including after an
incremental update. `work.propagation_rounds` instead counts the producer's work
for that operation; incremental sweeps are not a from-infinity proof bound.
Sequence and remaining-update fields describe this runtime instance, not a
mathematical certificate or a persistent journal. Sequence numbers are decimal
strings in JSON. Each instance admits at most 1,000,000 updates.

## Campaign fork depth

`ergodis_runtime::lineage::LineageReadout` accepts existing encoded `RunRecord`s
and an initial origin. It checks record decoding, unique content IDs and
run/sequence pairs, and all predecessor links. Every predecessor must be in the
supplied catalogue. A fork contributes a directed parent-run to child-run edge
of cost one; an update within a run contributes no fork edge. The recursive
query is:

```prolog
depth(y) :- depth(x), fork(x, y).
depth(origin) = 0.
```

Adding origins can improve depths; removing origins safely retracts them. The
readout maps sorted run UUIDs to minimum fork counts, or JSON null when no origin
reaches the run. A catalogue digest binds the mapping to the supplied records.
Input order does not change the digest, rule program, or readout. Admission is
limited to 32 runs, 4,096 records and 4 MiB of JSON.

The claim concerns this finite, parent-complete catalogue. It does not establish
that the catalogue contains every historical run, authenticate its sender, or
execute the domain-specific events recorded in those runs.

## Native and WASM API

The native API provides `from_json`, `snapshot_json`/`readout_json`, and
`replace_json`/`set_origin_json`. The existing WASM package exposes those same
operations as `RecursiveSession` and `LineageSession`; each mutable session
belongs to its caller, normally a dedicated Worker. These bindings do not add
a storage or transport protocol.

Replay native observations through a real WASM module:

```sh
nix develop path:./nix -c cargo run --locked -p ergodis-runtime --example recursive_replay > /tmp/recursive-transcript.json
nix develop path:./nix#wasm -c env RUSTFLAGS="-C linker=wasm-ld" wasm-pack build wasm --target nodejs --release --out-dir /tmp/ergodis-recursive-pkg -- --locked
nix develop path:./nix#wasm -c node wasm/scripts/recursive-replay.mjs /tmp/ergodis-recursive-pkg /tmp/recursive-transcript.json
```

The replay compares complete certificates and observations, including failed
updates. The runtime test corpus independently parses real record headers in
Python and compares an ordinary BFS with the recursive fork-depth readout.

A recorded transcript from that procedure ships as
`evidence/2026-09-12-recursive-runtime-transcript.json`: a native run over the
four-node distance example with a catalogue of fifteen start, update and fork
records. Passing it to the replay script above reproduces the comparison
without generating a transcript first, and the recorded run agreed on all
thirteen observations, including a transactional rejection.
