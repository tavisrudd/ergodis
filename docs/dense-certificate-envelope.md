# Dense certificate envelope, version 1

`ergodis-certificate-codec` provides one writer and one bounded reader for
canonical dense certificate payloads. A dense payload contains the complete
answer and its witness or certificate, with its own byte-level specification.
Wrapping JSON does not make it a dense format. Framing and inspection grant no
mathematical authority: verification still requires an independently supplied
expected source and the family's existing checker.

## Inspection and verification

The [checker coverage matrix](verification.md#checker-coverage) separates each
family's mathematical claim from its expected-input binding and refusal
semantics. This envelope specifies byte encoding and transport, not a common
proof calculus or a theorem about checker soundness.

The [`DenseReader::decode_json` and `decode_payload` entries](../crates/certificate-codec/src/lib.rs)
check framing, limits, an optional expected source identity, exact format
dispatch, complete payload consumption and EOF. Family callbacks implement
the payload's structural checks and record accounting. Those callbacks and
their admission code remain trusted; the common framing cannot establish that
an arbitrary registered decoder enforces its family contract. Even a
source-aware callback that checks source equality grants inspection authority
only.

To verify a mathematical result, retain the original request independently,
derive its expected identity using the family contract, check the payload's
query and source binding, and pass the retained witness to that family's
checker against that original source. The common reader does not perform this
last step. With no expected identity, it reads the producer's identity without
establishing that the artifact answers the consumer's request. Equality with
an independently expected digest binds an identity; it still does not validate
the answer, the domain encoding, or the executable that produced it.

The [`write_dense` receipt](../crates/certificate-codec/src/lib.rs) establishes
successful byte output and flush within the writer's length contract. It
does not establish a mathematical verdict, durable storage or executable
attestation. A decoded refusal, exhausted proof or false but well-framed
claim retains that meaning. Encoding, proof rules, any elaboration into those
rules, checker soundness and the correctness of the domain-to-proof encoding
are separate obligations.

## Byte layout

Every integer is little-endian. One artifact contains one envelope and one
payload. There is no Rust layout, native alignment, terminator or trailing data.
The fixed prefix is exactly 64 bytes:

| Byte offset | Type | Meaning |
| --- | --- | --- |
| 0 | u32 | Envelope version, exactly 1 |
| 4 | eight bytes | `ERGDENS` followed by a zero byte |
| 12 | u32 | Header length: `64 + ((identifier_length + 7) & ~7)` |
| 16 | u32 | Identifier length, 1 through 255 bytes |
| 20 | u32 | Reserved, exactly zero |
| 24 | u64 | Payload length in bytes |
| 32 | 32 bytes | Producer's original source identity |
| 64 | identifier length bytes | Exact printable ASCII payload format identifier |
| after identifier | zero through seven bytes | Zero padding to the next eight-byte boundary |
| header length | payload length bytes | Canonical payload |

Printable ASCII here means byte values 0x21 through 0x7e. Dispatch compares
identifiers exactly, including case; it performs no aliasing or version
negotiation. New fixed-width payload identifiers end in `.le.v1` and get a new
version for a changed layout. The envelope version is independent of that
payload version. Header-length arithmetic and total-length addition must not
overflow. Reserved fields and padding must be zero.

The family specification defines the source identity's canonical input, query
binding and payload constraints. The envelope carries no checker identity,
contract identity, verification verdict or post-output hash. The reader can
compare its source identity with a caller-provided expectation; that comparison
alone still does not verify the answer.

## Writing

Implement `DensePayload` on a borrowing adapter over the prepared source and
complete result. Its metadata supplies the exact format ID, source identity
and a checked `encoded_len`. That length must derive from result counts,
without a second serialization or certificate construction.

Call `write_dense` with an `io::Write` sink. Both it and `PayloadWriter` are
generic over the sink, so scalar writes use static dispatch for concrete sinks.
The common writer emits the header,
then invokes `encode_body` with a bounded `PayloadWriter`. Scalar methods emit
u8, u16, u32, u64 and i64; `bytes` emits already canonical byte slices. The
writer uses `write_all`, checks exact payload length, then flushes. A short
write that progresses is retried; zero writes, I/O errors, length mismatches,
previous failed body writes and flush errors return failures without a receipt.
The successful receipt gives the format and payload/total byte counts. It does
not hash the artifact.

Allocate output/workspace capacity before hot execution. Encoding follows the
solve loop, without changing evaluator records or kernels. A native paid
interval stops only after `write_dense` succeeds, including `Write::flush`;
flush does not mean fsync. For a bounded memory or WebAssembly sink, the caller
must make the successful full result visible to the timed consumer. Runtime
loading, compilation, readiness and input reading precede the interval. Solving,
witness extraction, required source replay/new proof admission, certificate
construction and binary output remain paid. Text conversion, hashing and
independent verification are separate stages.

## Reading and registration

`PayloadReader::bounded` also admits an explicitly sized record stream for
family control bindings. It shares byte and record accounting with framed
decoding; callers require `finish` before publishing a decoded value. Such a
record has no envelope, source identity or proof authority by itself.

Construct an immutable `Registry` from `DecoderRegistration` entries. Invalid
or duplicate identifiers refuse at construction. Core and downstream consumers
compose their registrations explicitly; there is no global mutable registry,
plugin discovery or dependency from the core library to downstream formats.

`DenseReader::decode_json` reads one closed artifact, checks framing and
caller-selected `DecodeLimits`, compares an optional expected source, and
dispatches once to the exact registered callback. Unknown identifiers refuse.
The callback gets an immutable `Header`, the caller's `DecodeLimits`, a
bounded `PayloadReader`, and a structural `JsonWriter`. It must apply the family payload's canonicality checks,
consume every byte, and emit exactly one JSON value. For every array or tree
count it must call `claim_records` with a positive minimum record width before
allocation or iteration. That method checks multiplication, remaining bytes,
total records and native indexing range. Scalars cannot read past the payload.
The common reader checks complete consumption and EOF before reporting success.

For typed replay, `DenseReader::decode_payload` accepts an exact expected
format identifier and a structural family callback returning an owned value.
It uses the same header, source comparison, bounded payload and complete
consumption/EOF checks. Input-byte and record limits apply; JSON nesting and
output limits do not apply because it produces no JSON. A family can share
one parser between its registered JSON callback and this typed entry. Its
family checker replays the retained witness against an externally supplied
original source. Some family adapters run their checker inside the payload
callback, before the reader's final end-of-input check. Acceptance still
requires the reader to return success. Typed decoding itself grants no
verification authority.

The output is an inspection object with `format`, `source_identity` (64
lowercase hexadecimal digits), `authority: "none"`, and the decoded `payload`.
Metadata likewise carries only `Authority::None`. The JSON writer enforces
object/array event order and a nesting limit, escapes strings, emits u32/i32 as
JSON numbers, and emits every u64/i64 as an exact decimal string. Input bytes,
claimed records, nesting (including the common object) and total JSON output
bytes have explicit caller-provided limits. There is no unbounded default.
Rows can stream without building a file-sized JSON tree. Nesting and byte
limits also constrain erroneous registered decoders; record accounting is part
of the decoder contract and must be tested for each new adapter.

Any read, decode, limit, output or flush failure means failure of the entire
conversion. Partial output may already exist and must not be published as a
completed artifact. A file converter should write to its owned temporary file
and publish only after success; a stdout converter must exit unsuccessfully on
failure. Decoding a structurally valid false proof remains inspection, not
verification or reproof.

## Existing payloads and compatibility

The envelope is new framing around an unchanged legacy payload, not a silent
schema rewrite. Legacy payload identifiers and byte sequences retain their
meaning. A registered legacy decoder checks any inner framing and source ID
against the envelope. Existing standalone artifacts and provider readout
contracts remain unchanged; an enveloped provider readout needs an explicit new
selector or contract version. There is no legacy guessing or fallback in the
common reader. Certificate identities over legacy payloads must not be replaced
by hashes of their new envelopes without a separate identity contract.

## Validation

`cargo test -p ergodis-certificate-codec` runs shared golden-byte, malformed
framing, registration/source, resource, short-I/O/flush, producer-length and
decoder-contract cases. The same cases execute in actual WebAssembly with:

```sh
nix develop path:./nix#wasm -c python3 scripts/check-certificate-codec-wasm.py
```

The shell supplies the wasm32 Rust target, Node and `wasm-ld`. Running the
script directly requires that Rust target installed, with Node and `wasm-ld`
on PATH.

The test builds the default-feature library and a test-only WASM library, then
uses Node to run it without imports. It is also registered in `nix#wasm-test`.
The fixture checks exact native-independent bytes and wide-integer JSON; it is
not a solver, benchmark or certificate verifier.

For bounded native or WASM byte output, use `SliceSink::new(&mut buffer)` and
call `finish(&payload)`. This calls the same writer through a concrete slice
cursor, including its flush, and returns the receipt and written slice only
on success. An undersized buffer or encoding failure returns neither. The
buffer is caller-owned and may contain partial bytes on failure; those bytes
must not be published. Worker transfer and receipt by the timed caller remain
part of a browser driver's output completion boundary.

A registration may declare an optional `source_decoder`. Its presence means
that conversion requires an `OriginalSource` containing an exact encoding
identifier and bytes. `decode_json_with_source` checks that requirement and
the source byte limit before starting JSON output; the source-aware callback
uses its owning admission policy and compares identities. `decode_json` remains
available for formats that need no source and refuses source-dependent formats
clearly. Supplying an original source to a format that does not require one
also refuses explicitly, before JSON output, rather than silently ignoring it.
A callback still consumes the complete bounded payload, and decoding
still grants no proof authority. Legacy parsers can account decoded records
with `PayloadReader::account_records` after reading their bounded bytes.

## Native output completion

`completion::OutputWindow` brackets one thread-owned operation. Producers
construct the instance and witness, then call `publish` through the standard
writer. `finish` captures a caller-supplied stop marker only after a successful
write and flush. A failed write or flush produces no completed operation.
Repeated writes can reuse a bounded byte buffer, clearing it before each
publication and retaining the final artifact for presentation.
`completion::publish_into` runs one such operation into a reused `Vec<u8>`;
`artifact_bytes` gives the artifact's length, so the caller can reserve the
buffer before the operation starts. Mutable sink access invalidates the
preceding publication until another successful flush.

The standard reader refuses JSON conversion while the calling thread owns an
open output window. `CompletedOutput::present` uses the same guard for text
construction, hashing and independent checking. Dropping an abandoned window
releases the guard without manufacturing a successful stop marker. The guard
adds no state to a solver loop or hot record. Functional tests use synthetic
markers and short-write/flush failures; the completion API itself reads no
operation clock.

The public [composition result](composition-dense-results.md) retains matrix
witnesses and work counts for the repair pages. Its prepared WASM request
binds the exact input before timing and produces dense output before JSON
conversion. Existing JSON APIs remain available, and saved measurements
retain their original boundaries.
