# Reusing a quotient for another observable

A representation retaining a count can also answer a threshold question. A
representation retaining only that threshold may discard distinctions needed
to recover the count. The `observable_admission` API checks whether an existing
compiled representation retains enough information for a requested readout.
It works on finite, typed deterministic presentations.

`ValidatedQuotient::new` checks a compiled quotient against its supplied
`FinitePresentation` using the existing core compilation verifier. The borrowed
handle can then admit several concrete-state-indexed `u32` observation tables.
Admission succeeds exactly when each table is constant within every quotient
class. The returned `AdmittedObservable` owns the derived class outputs and
borrows the original compiled transitions. A rejection supplies two concrete
states in the same class with different requested outputs.

This permits specialized readouts over the same compilation. A rejection
identifies the information lost and helps a caller decide
whether to refine the representation, compile another plan, or retain the
current question. It does not authorize silently weakening the requested query.

## Scope and cost

The compilation checker verifies that declared generators induce well-defined
class transitions. An admitted readout therefore agrees with the concrete
readout after every well-typed sequence of those generators, starting from the
corresponding concrete state and class. No quotient minimality for the new
observable is claimed: reusing an existing quotient can retain extra classes.

Initial validation follows the artifact's certificate policy and may replay
minimization or recompile. Subsequent admissions scan the supplied concrete
states, then allocate one output symbol per class on success. Rejected tables
allocate no class-output table. This is a cold, in-process API; it introduces no
serialization, transport, callback dispatch, or modifications to solve loops.

The caller supplies the mathematical meaning of the symbols. The API does not
establish that the source presentation faithfully lowers a domain model, that
a symbol is a probability, or that a policy respects partial observations. It
does not check changes to the source model or context vocabulary. Such changes
need a separately validated presentation/compilation pair. These checks use the
core verifier, not the standalone certificate-checking crate.

This finite-carrier admission path is optional. It is not a requirement to
materialize an implicit model's full state space. Representative catalogs,
relaxations, event circuits and decision covers need their own admission laws.
