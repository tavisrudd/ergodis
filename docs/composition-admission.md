# Admission before retained composition

A compiled representation is usable only for the shapes, queries and updates its
contract admits. Shape validation is the first boundary, not a proof of the
composition laws or a grant of evidence authority.

`composition_shape::CompositionShape` checks a nonempty leaf count, power-of-two
padding, the flat heap's node count and a caller-supplied node budget without
allocating. The node count includes unused index zero; node one is the root.
A separate checked storage calculation applies a stride and byte budget. It
counts one inline buffer, not allocations owned by its elements or other compiler
workspaces. Callers must account for those separately.

The admitted shape has the same u32 indexing domain on native64 and wasm32.
Storage calculations use u64 and do not force native64 implementations to use
32-bit byte offsets. A host must additionally check its address-space and
allocation limits. Hot storage layouts and dispatch remain implementation choices.

Shape admission does not establish associativity, identity, normalization,
witness lifting or preservation of an observable. Those are independent adapter
and verification obligations. In particular, a valid table shape and a matching
content hash do not prove that its entries implement the source model.

A single model may support multiple query-specific representations. Count,
threshold, witness, probability and policy readouts can require different retained
information and different evidence. Unsupported readouts should fail at admission,
not be interpreted as a false answer. Changing a question or design is a valid
exploration operation only under the campaign's declared evaluation contract.
