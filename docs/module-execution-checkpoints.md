# Compact module execution checkpoints

An execution checkpoint reports how far a module has progressed and whether it
can continue. This guide specifies the browser module interface for bounded
steps; it is separate from the [campaign checkpoint](campaign-semantics.md).

The module Worker can own repeated bounded advances, independently of page
rendering. A provider opts in by declaring an `advance` readout with
`output_format: "execution-checkpoint.le.v1"` and `output_stride: 64` in its
execution contract. Existing explicit calls remain available.

The advancing request contains three little-endian u32 words: readout selector,
run identity and maximum work for this advance. The Worker starts at at most
256 work units, adjusts toward 12ms calls, and never exceeds the caller's declared
maximum (at most 65536). This is a controller policy, not a change in search
semantics. A provider must retain its frontier across advances and reject stale
run identities.

The 64-byte checkpoint starts with u32 version 1, state, run identity and flags.
States are 0 (yielded), 1 (complete), 2 (budget exhausted), and 3 (cancelled).
The remaining fields belong to the provider's documented readout contract;
consumers must not infer an objective or witness from generic counters alone.
Full results remain explicit provider readouts.

An `execute-loop` Worker request supplies the provider/workspace handles, input,
maximum batch and reporting rate. Queued provider operations run between advance
tasks, allowing checked admission without involving presentation. Interim messages
carry `progress: true` and retain the original request ID; only a terminal response
settles that request. The recipient must distinguish an inactivity watchdog from
an intentional total search budget. Worker termination remains the hard abort.

Progress publication is bounded at a caller-selected rate up to 12Hz. Actual
checkpoints from the first 20ms are retained in a preallocated 512-record ring,
then delivered as chronological timestamp/byte arrays with an overwrite count.
A full ring overwrites old progress rather than blocking execution. Terminal
status is separately delivered immediately. The client should batch the historical
points into its trace and paint once, rather than repainting per historical sample.
No samples are interpolated or fabricated. A one-advance search may have no
intermediate checkpoint.

This controller allocates cold buffers and publication payloads outside the native
search loop. The normal provider wrapper still snapshots call output. It does not
claim allocation-free end-to-end JavaScript execution or shared-memory threading.

For parallel CSS-distance advances, the allocation-free search region includes
caller bookkeeping and worker search with prepared scratch. External dispatch
into Rayon's pool is outside that guarantee because its injection queue
periodically allocates a block as external submissions advance the queue tail.
