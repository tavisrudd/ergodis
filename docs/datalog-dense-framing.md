# Dense framing for existing Datalog binary formats

The common envelope can wrap `finite-boolean-prepared-rules.v1` and
`finite-boolean-ranked-round-blocks.v1`. Their existing identifiers, inner
bytes, source identities and owning codec rules remain unchanged. The
`datalog_dense::BinaryPayload` adapter validates through those codecs and
borrows their complete bytes. This is cold transfer and inspection; it does
not define a new producer format or change solver clocks.

Prepared rules are a source, not a solved certificate. Their little-endian
layout and identity are specified in the contract's `datalog` module. The
decoder re-admits the bytes, checks the envelope identity and projects every
relation, resolved rule/slot and fact. Variable and constant slots retain
their distinct tags. The projection is a normalized view of the prepared
source, not an alias for a wire program with a different identity.

Round blocks retain their canonical shortest-LEB128 key gaps/bitmap layout,
rank ordering and source identity, specified in the contract's `ranked`
module. Their registered decoder declares that it requires an original
source. Callers supply `OriginalSource` with exact encoding identifier and
bytes: `finite-boolean-datalog-rules.v1` for JSON wire input or
`finite-boolean-prepared-rules.v1` for prepared binary input. There is no
format guessing or fallback. The source is admitted through that door and
its identity must equal the envelope and inner certificate identities.
Missing sources refuse before JSON output. Source bytes are bounded by the
input limit; decoded relations/rules/facts or tuples consume the record limit.
The existing bounded parser controls counts, varints, padding and key ranges.

The round-block projection contains its existing schema and source_id plus
one relations entry per original relation. Each entry has flattened tuples
and parallel ranks, in the binary format's canonical rank/key order. This
retains the same tuple/rank pairs as the ranked JSON representation without
claiming the JSON schema is identical. Narrow integers remain JSON numbers.
Inspection grants no authority. `replay_round_blocks` additionally checks the
whole emitted certificate against the explicitly encoded original source
through the existing verifier. A well-framed false proof can decode and must
still fail that replay.
