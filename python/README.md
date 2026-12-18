# Ergodis from Python

The `ergodis` package calls Ergodis's Rust solver from Python 3.10 or newer.
`ergodis.assign`, `select`, `smt`, `reachable` and `least_costs` solve one
problem per call; [PYPI.md](PYPI.md) has a short runnable example of each.
`ergodis.run(arguments, document)` sends a JSON document to any other
subcommand; with `--version` or `--help`, or the subcommand `help`, it needs no
document and returns the command's text. `ergodis.__version__` is the package version. A `Client` keeps
one `ergodis-rpc` worker process alive for exact character sums. This
directory also holds the campaign control client and the exact reference
checks, which need Python 3.14. For the command line and the Rust library,
start with [../README.md](../README.md).

- **First solves:** [PYPI.md](PYPI.md).
- **Worker sessions:** [Start a Python session](#start-a-python-session) and
  [Sum a quadratic character](#sum-a-quadratic-character).
- **Campaign control:** [Control a native campaign](#control-a-native-campaign).
- **Reference oracles & benchmarks:**
  [Reference algorithms and tests](#reference-algorithms-and-tests) and
  [Evidence and controls](#evidence-and-controls).

## Start a Python session

From the repository root, run:

```sh
nix run path:./nix#python
```

This entry point builds the Rust executables, selects Python 3.14 and makes the
Python package available without installation. Pass a script after `--` to run
it with the same setup: `nix run path:./nix#python -- example.py`.

A wheel built by `scripts/build_python_wheels.py` carries both executables and
needs neither Rust nor Nix to install. To use your own build instead, set
`ERGODIS_BIN` to its `ergodis` and `ERGODIS_RPC_BIN` to its `ergodis-rpc`, or
pass the worker's path to `Client(binary=...)`.

## Sum a quadratic character

This example sums a quadratic character over a finite field. It constructs two
polynomial queries over the field with five elements and checks their answers:

```python
from ergodis.character import CharacterSumQuery, Polynomial
from ergodis.client import Client

with Client() as client:
    chi = client.GF(5).quadratic_character
    batch = chi.sum_many([
        CharacterSumQuery("S", Polynomial([36, -108, 213, -246, 213, -108, 36])),
        CharacterSumQuery("S2", Polynomial([36, -108, 105, -36]), twist=(1, -4)),
    ])
    assert (batch["S"].value, batch["S2"].value) == (2, 3)
```

Coefficients are integers of any size; a fraction or a float is refused.
`Polynomial.from_sympy()` accepts a SymPy polynomial without making SymPy a
runtime dependency. `Client.call()` is the generic typed escape hatch for a
newly registered RPC method; framing, process lifetime, large-integer encoding,
errors, and locking stay shared.

## Control a native campaign

`ergodis_client.py` is the dependency-free
binding for the optional, versioned local control protocol.  It sends bounded
framed requests and streams run-relative evidence without buffering complete
files.  See `../CONTROL_PROTOCOL.md`.

Its Python 3.14+ proposer API uses frozen slotted dataclasses, `StrEnum` roles
and failure classes, keyword-only resource envelopes, and native `asyncio` Unix
socket I/O:

```python
from ergodis_client import ProposalRole, ProposalSessionOffer, Session

campaign = Session.from_run_dir("run")
proposer = await campaign.open_proposal_session_async(
    ProposalSessionOffer(roles=frozenset({ProposalRole.HEURISTIC}))
)
ticket = await proposer.submit_async(
    request_id=1,
    payload_blake3=payload_digest,
    payload=payload_stream,
    proposer_id=3,
    role=ProposalRole.HEURISTIC,
    cost_units=20,
    maximum_return_bytes=4096,
)
state = await ticket.status_async()
```

Equivalent synchronous methods omit the `_async` suffix. Ticket objects expose
status, claim, typed failure reporting, streamed completion, cancellation, and
retained result artifacts; exact retries continue to use the original
server-side resource envelope. `ticket.complete(attempt, binary_stream)` writes
fixed-size chunks to the daemon-issued create-only upload path before sending
the compact completion control message. The async form moves only that file I/O
to a helper thread; it never materializes the result in a socket frame or one
in-memory byte string.

`ergodis_provider.ProviderRunner` is the provider-neutral async execution
boundary. A backend implements one `async` attempt returning a binary stream;
the runner claims the ticket, enforces its absolute execution deadline,
reports typed failures and provider `Retry-After`, sleeps exactly until a
daemon-recorded retry time, and streams successful output through the ticket.
It never polls and does not implement a second retry policy. Provider SDK
adapters remain small translations into this callback and are responsible for
reaping any SDK work that ignores cancellation.

`ergodis_command_provider.CommandProvider` is the first concrete translation.
It executes an argv vector without a shell, streams one bounded private request
file to stdin, pumps stdout to a disk-backed anonymous file under a private
run-owned work directory, caps stderr, and maps configured temporary exit codes
to typed transient failures. Timeout cancellation kills and reaps the entire
child process group. This supports local LLMs, hosted-provider CLI wrappers,
SAT/MIP tools, and research scripts without adding any provider dependency to
Ergodis.

`ergodis_sdk_provider.StreamingSdkProvider` is the optional hosted-SDK
translation boundary. A vendor adapter supplies exactly one async call taking
the immutable `ProviderInvocation` plus an already-open bounded request stream,
and returns a closeable async byte stream. The wrapper accepts only configured
schema identities, holds the request descriptor open against path replacement,
rejects chunks above 64 KiB, streams the aggregate response into an anonymous
disk-backed file, enforces the ticket byte cap, and closes network resources
under success, failure, cancellation, or a separately bounded close timeout.
It has no provider dependency and no retry loop.

Vendor code maps authentication/malformed requests to deterministic failures,
temporary transport/5xx failures to `TRANSIENT_TRANSPORT`, and throttles to
`PROVIDER_RATE_LIMIT` with the provider's delay in `retry_after_ms`. It must not
retry, extend deadlines, buffer a complete response, or leave background SDK
work running: `ProviderRunner` and the daemon own those policies. Thus adding a
vendor means translating one typed schema and one attempt, not reimplementing
the campaign protocol.

Submission input uses the same bounded artifact boundary as output. The session
returns a private run-relative request-upload directory and a nonempty tuple of
frozen `ProposalRequestSchema` descriptors. If exactly one schema is offered it
is selected automatically; otherwise `submit(..., request_schema=schema)` is
required. A descriptor's content-derived identity binds its logical name,
version, encoding, byte cap, role mask, and optional sorted provider allowlist.
The Python client rejects an unoffered or incompatible schema before creating a
file. `ProviderInvocation.request_schema` gives adapters the exact descriptor
validated by the daemon; SDK adapters should dispatch on its identity or
encoding rather than guessing from bytes.

The session
`submit(..., payload=binary_stream, payload_blake3=...)` streams there in fixed
chunks and sends only the declared digest and measured byte count. The daemon
re-hashes and publishes a read-only request artifact, binds both fields into the
durable ticket together with the schema identity, and returns its verified path
and descriptor on claim. `ProviderRunner` passes that confined path to the
backend invocation, so `CommandProvider` needs no out-of-band request filename.

## Reference algorithms and tests

The separate `recovery_algorithms` package implements direct finite-field and
combinatorial formulations. Its simple representations make it useful for
independent checking on bounded instances; they are not the high-performance
execution path.

## Run the reference tests

From the ergodis root:

```text
nix develop path:./nix -c python3 python/test_algorithms.py
nix develop path:./nix -c python3 python/generate_fixtures.py --check
```

`generate_fixtures.py` compares the reference algorithms with the canonical
Rust fixture in `tests/fixtures/python_span_cases.json`. The corpus includes
small-field exhaustive checks, labelled composition, exact confinement, GF(4)
transfer witnesses, orbit search, capacitated scheduling, and weighted
selection under one capacity.

```text
nix develop path:./nix -c python3 python/binary_margin_lift_oracle.py --check
```

`binary_margin_lift_oracle.py` is the standalone, dependency-free oracle for
binary-matrix liftability from two transverse margins. It decides liftability
twice — by direct enumeration of every binary matrix on the small dimensions
and by the Gale--Ryser prefix criterion on all of them — and writes
`tests/fixtures/binary_margin_lift_cases.json`, which
`tests/binary_margin_lift_python_parity.rs` replays against the Rust kernel,
including the exact constructed matrix.

```text
nix develop path:./nix -c python3 -I python/phasor_moments_oracle.py --check
```

`phasor_moments_oracle.py` is the standalone, dependency-free oracle for exact
phasor moments. It computes each moment prefix by the one-step recurrence and,
on small cases, by direct expansion over compositions; the loss gradient by
exact dual numbers; and the squared-length polynomial by direct expansion. It
writes `tests/fixtures/phasor_moment_cases.json`, which
`tests/phasor_moments_python_parity.rs` replays against the Rust kernels,
comparing moments, reduced moments, the loss value, both gradients with their
denominators and the polynomial. The fixture also lists the logarithmic
multipliers `C_j`, which a Rust unit test compares with the inverse's own.

## Evidence and controls

- `generate_evidence.py` regenerates or checks the exact mathematical evidence
  bundle and `SHA256SUMS`.
- `run_benchmarks.py` runs the interleaved Rust/control protocols documented in
  `../BENCHMARKS.md`.
- `benchmark_python.py` contains the CP-SAT, HiGHS, CryptoMiniSat,
  Graphillion, max-flow, and direct-reference controls.
- `verify_baseline_encodings.py` checks that the formulation-specific controls
  encode the same bounded application examples.
- `gf27_defect_cpsat.py` is the conditioned GF(27) comparison model.
- `generate_bb_native.py` constructs published bivariate-bicycle codes directly
  from their two torus polynomials, checks commutation and ranks, derives a
  quotient-observation basis, and emits a sparse native input without a matrix
  download. `export_bb_native.py` also exposes the BB360 and BB756 controls to
  the independent `bposd` construction.

For normal use, installation, commands, JSON examples, and output semantics,
start with `../README.md`.
