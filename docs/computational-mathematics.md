# Using Ergodis for Computational Mathematics Research

Computer-assisted proofs in algebraic geometry, arithmetic geometry, and
combinatorics follow a recurring pattern: reduce a conceptual or parameterized
problem to a finite exact calculation (finite-field ranks, integral Smith normal
forms, orbit-quotient searches, lattice coverings, or case splits), search for
witnesses or obstructions, and package a replayable, independently checked
certificate so referees do not have to trust the discovery code.

Ergodis fits into this workflow alongside computer algebra systems (PARI/GP,
SageMath, Magma, Arb, `msolve`) and proof assistants (Lean 4). It does not
replace number-field arithmetic or rigorous ball-arithmetic integration. Its
role is fast exact finite-field, combinatorial, and relational computation,
independent verification (`ergodis-verify`), and direct proof export into
Lean 4.

Ergodis originally came out of computational mathematics research over the
summer of 2026
([math-papers-summary](https://github.com/tavisrudd/math-papers-summary)), and
in particular the work on compositional recovery
([compositional-recovery](https://github.com/tavisrudd/compositional-recovery)).

## The producer / verifier split

A clean computational supplement distinguishes two kinds of program:

- **Producers** compute a result, basis, witness, or exhaustive table. Their
  correctness rests on the program and the libraries it calls; replaying a
  producer establishes reproducibility, not correctness.
- **Verifiers** check a compact witness (explicit matrices, units, points,
  supports, or derivations) by exact arithmetic. Their conclusion does not
  depend on how the witness was found.

Ergodis enforces the same boundary in code. `ergodis-verify` is a small Rust
trusted computing base (TCB) that depends only on `ergodis-contract`, with zero
dependency on any solver, discovery engine, or host runtime. Untrusted
proposers (including Evolve, scripts, or AI agents) can search freely for
symmetries, quotients, or shortcuts; none of those proposals can restrict an
exact search or certify a claim without passing an independent admission or
certificate check.

## Case studies from recent papers

The three papers below (all with archived computational supplements on Zenodo)
illustrate how exact finite-field checks, compact witness certificates, and
second-route verification work together in practice.

### 1. Integral Hodge classes on products of elliptic curves

In *The Integral Hodge Conjecture in Codimension at Most Four for Products of
Elliptic Curves* (supplement DOI
[10.5281/zenodo.24770027](https://doi.org/10.5281/zenodo.24770027)), the main
theorems are proved conceptually in the text, while Appendix A constructs two
families of elliptic eightfolds parameterized by a depth `N ≥ 0` at the prime
`p = 2` on the Bruhat–Tits tree.

The mathematical reduction collapses all `N ≥ 3` to a finite domain for each
family: 127 nonempty even subsets and 379 even partitions of the eight slots,
producing 262 rank instances over `F_2` (alongside 6, 67, and 3 binary rank
cross-checks for free-row generation, clustered sextets, and four-type powers).

- **Discovery and primary generation:** PARI/GP 2.17.3 computes the rational
  invariant forms, 2-adic valuations, basis selection, and rank certificate
  (`octet-depth.json`), verified byte for byte against `SHA256SUMS`.
- **Independent second-route rank verification with Ergodis:** Ergodis served as
  a discovery and validation aid, including an independent binary elimination
  over `F_2` that shares no code with PARI/GP. The PARI/GP script emits the 262
  binary matrices as JSONL on stdout, and each job is piped directly into the
  native Ergodis CLI:

```sh
set -euo pipefail
OCTET_RANKS=1 gp -fq -s 256M octet-depth.gp </dev/null | (
  count=0
  while IFS= read -r job; do
    expected=$(jq -er .expected <<< "$job")
    actual=$(jq -c .input <<< "$job" \
      | ergodis binary-linear-distance --input /dev/stdin \
      | jq -er .rank)
    test "$actual" = "$expected"
    count=$((count + 1))
  done
  test "$count" = 262
)
```

No proof in the paper depends on Ergodis; the CLI acts as an independent
elimination engine checking every finite-field rank emitted by the primary
computer algebra script.

### 2. Ramification and integral divisor products on CM abelian varieties

In *Ramification and Integral Products of Divisors on Abelian Varieties*
(supplement DOI
[10.5281/zenodo.24785809](https://doi.org/10.5281/zenodo.24785809)), finite
computations establish graded integral Smith normal forms, truncated-algebra
block ranks, and odd-prime divisor-product indices — including a size-288
minor with determinant `2 mod 7` on the cube of the Jacobian of
`y² = x⁷ − 1`.

Two habits from this supplement apply directly to Ergodis workflows:

- **Record compact witnesses alongside summaries:** each block record in
  `residue_blocks.jsonl` stores the row and column indices of a maximal minor,
  its exact determinant and factorization, and the ranks at odd divisors of that
  determinant.
- **Separate short witness replay from full regeneration:** a fast replay
  reconstructs matrices from the algebraic definition and checks the recorded
  minors and modular ranks; a separate independent program (a standalone C++
  Pfaffian evaluator for the size-288 minor, or `ergodis` for binary/linear
  codes) cross-checks critical ranks without sharing code with the generator.

### 3. Fano surfaces of cubic threefolds and Bloch–Kato Selmer groups

In *Fano Surfaces of Cubic Threefolds and a Rank-Two Selmer Group for the
Symmetric Fifth Power of an Elliptic Curve* (supplement DOI
[10.5281/zenodo.24802771](https://doi.org/10.5281/zenodo.24802771)), the proof
combines finite-field geometry (intersecting reductions of Fano-surface cycles
with graphs of Frobenius at split primes), a 7-descent in a degree-48 number
field, relative-unit enumeration, and a certified L-function enclosure using
ball arithmetic (SageMath, PARI/GP, Arb, and `msolve`).

The supplement's verification table makes the trust boundary explicit for every
program:

- Exact finite-field and number-field verifiers (checking printed units,
  transport tables, and incidence counts) are separated from producers and from
  rigorous ball-arithmetic enclosures.
- Every critical step names its second route (an independent enumerator, a
  second evaluation path, or a Gröbner-basis control).
- Large intermediates are not archived; they are regenerated during replay and
  bound to the final output through their SHA-256 hashes.

## Where Ergodis fits (and where to use a CAS)

Use each tool where its arithmetic and trust model match the problem:

| Mathematical task | Recommended tool | Why |
| :--- | :--- | :--- |
| Independent `F_2` / `F_q` rank & minimum-weight checks | **Ergodis** (`binary-linear-distance`, `linear-distance`, `css-distance`) | Fast exact Rust kernels with JSON stdin/stdout, zero shared code with PARI/GP or SageMath |
| Exhaustive finite-field, combinatorial, or orbit-quotient searches | **Ergodis** + **Evolve** | Compiles symmetries and quotients up front; Evolve proposes shortcuts and `ergodis-verify` proves or refutes them with concrete counterexamples |
| Recursive case splits, reachability, or weighted-rule closure | **Ergodis** (`ergodis-rules`, `ergodis rules-cert`) | Emits soundness-and-completeness certificates that prove nothing was missed |
| Importing finite relational / weighted-rule proofs into Lean 4 | **Ergodis Lean 4 core** (`lean/core/`, `by ergodis`) | Zero-Mathlib, zero-custom-axiom kernel reflection via `ergodis rules-cert --support` |
| Interactive browser companions for referees | **Ergodis WebAssembly** (`wasm/`) | Runs the exact same Rust solver and verifier inside browser Web Workers with no local install |
| Number fields, `bnfcertify`, curves, Jacobians, integral Smith forms over `Z` | **PARI/GP**, **SageMath**, **Magma** | Mature exact arithmetic over `Z`, `Q`, and number fields |
| Rigorous L-function enclosures, regulators, and complex/real bounds | **Arb** (FLINT / SageMath) | Arbitrary-precision ball arithmetic with explicit error bounds |
| Polynomial ideals and Gröbner bases | **`msolve`**, **Singular**, **Magma** | Dedicated exact polynomial elimination |

## Checklist for a referee-ready supplement

When using Ergodis in a computational mathematics paper:

1. **Classify every computation.** In the paper's computational-checks section,
   label each script as *producer* or *verifier*, state whether it is exact or
   ball-arithmetic, and name the exact lemma or proposition it supports.
2. **Add an independent second route.** Pipe finite-field ranks, incidence
   matrices, or combinatorial witnesses generated by PARI/GP or SageMath into
   the `ergodis` CLI (or `ergodis-verify`) so two independent implementations
   agree on every number.
3. **Keep discovery out of the TCB.** When Evolve or an automated search finds a
   basis, counterexample, or reduction, export the compact witness and verify it
   independently — or replace the search altogether once the witness suggests a
   conceptual proof.
4. **Ship deterministic replay and hashes.** Emit canonical JSON or JSONL
   certificates, record exact tool versions (and a pinned Nix flake when
   practical), verify byte-for-byte replay against `SHA256SUMS`, and archive the
   supplement under a persistent DOI.
5. **Bridge to Lean 4 when finite closure is part of the proof.** For finite
   weighted-rule or Datalog subgoals, `ergodis rules-cert --support` produces a
   witness that Lean 4's kernel checks directly with `by ergodis` (no new
   axioms).

## Further reading

- [Independent verification](verification.md) — checker trust-boundary matrix
  and refusal semantics
- [CSS and binary linear distance](css-distance.md) — exact `F_2` distance,
  rank, and symmetry verification
- [Datalog certificates](datalog-certificates.md) — soundness-and-completeness
  records for recursive rules
- [Lean 4 backend](../lean/README.md) — zero-Mathlib `ergodis_solve` / `by
  ergodis` tactic and Mathlib `WeightedRules` package
- [IDEs and formal methods](datalog-and-ide-analysis.md) — pairing Ergodis with
  Z3 and interactive browser tools
- [AI agent cheatsheet](agent-guide.md) — CLI JSON templates and
  proposer-verifier loops
