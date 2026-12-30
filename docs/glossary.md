# Ergodis glossary

Ergodis compiles finite algebraic structure into exact optimization procedures.
These terms name the objects used to describe a problem, discover and check a
reduction, execute a solve, and retain its result. They describe supplied
behavior, not support for other problem families or hosts.

## Words on the package pages

| Term | Meaning |
|---|---|
| **Capacity** | How much of a resource there is, such as 4 processors. |
| **Load** | How much of a resource one option uses. |
| **Budget** | In `select`, the most that the costs of the chosen options may add up to. |
| **Label** | A text or a number that names one thing in the facts of rules, such as `"home"`. |
| **Uninterpreted function** | A function with a name and argument types but no fixed meaning. It can have any values, but gives equal results for equal arguments. |
| **`QF_UFLIA`** | The SMT-LIB name for statements without quantifiers (`QF`) about uninterpreted functions (`UF`) and linear integer arithmetic (`LIA`), in which variables are not multiplied with each other. |

## Problems, plans, and execution

| Term | Meaning |
|---|---|
| **Problem** | The mathematical input, feasible space, and objective being solved. Its identity binds the inputs relevant to the result or claim. |
| **Objective** | The criterion that orders feasible choices, such as total cost to minimize. |
| **Source** | Human-authored or generated plan text or expression data. Its origin does not authorize its use in an exact solve. |
| **Logical plan** | A typed semantic representation, such as `PlanSpec` and `PlanOp`, independent of a physical layout. |
| **Feature DAG** | A directed acyclic graph of feature operations with declared evaluation semantics. It is related to, but distinct from, the logical plan language. |
| **Physical plan** | A compiled implementation, such as `CompiledPlan`, whose fields and operations have been resolved for execution. |
| **Plan role** | The declared use of a scalar plan: `Diagnostic` or `Ordering`. A role is not permission to prune search. |
| **Workspace** | Mutable storage owned and sized for an execution. A workspace is not a durable repository. |
| **Solve** | An execution seeking an answer for a specified problem and objective. |
| **Result** | The answer reported by an operation. Its coverage and evidence obligations are part of its interpretation. |
| **Witness** | A concrete object supporting an existence or result claim. By itself it proves neither optimality nor an exhaustive negative result. |
| **Observable** | The mathematical readout requested from a model or representation. It differs from an objective, which orders admissible choices. |
| **Composition shape** | The checked leaf count, padded capacity, and node count of a retained binary composition tree. `CompositionShape` establishes storage geometry, not algebraic laws. |

## Discovery, checking, and evidence

| Term | Meaning |
|---|---|
| **Evolve** | The product role that searches for useful representations, rules, parameters, or orderings. It may run through library calls or an optional campaign host. Its proposals have no authority until checked. |
| **Candidate** | A proposed rule or parameter combination to evaluate or check. Generation, ranking, or storage does not make it valid. |
| **Parameter** | A value instantiating a problem, rule, or search policy. Parameter provenance is separate from theorem provenance. |
| **Provenance** | Recorded origin and lineage, including relevant parents, generators, and inputs. Recorded provenance does not establish correctness. |
| **Theorem** | A mathematical claim with stated hypotheses and scope. A theorem candidate is only a proposed claim. |
| **Counterexample** | An object that refutes a stated candidate claim within its checked domain. |
| **Restriction** | A retained subset of a search space. The bounded finite reduction checker admits only the necessary-condition restriction it implements. |
| **Admission** | Permission to use one candidate for one problem and scope. The core `Admission` binds candidate provenance to an opaque verified restriction. |
| **Verified restriction** | An opaque value produced by the independent finite verifier for one mathematical restriction and problem. It cannot be reconstructed from a receipt. |
| **Receipt** | A serialized account of an admission check. It identifies material for replay but does not itself grant admission. |
| **Certificate** | Evidence intended for checking a stated claim. Its meaning depends on the claim, checker, and accepted scope. |
| **Verification record** | A scoped checker result paired with checker identity. A historical record is distinct from a check performed by the current host. |
| **Coverage** | The domain to which a result applies. The finite reduction workflow reports complete-finite-problem or restricted-only coverage. |
| **Scope** | The hypotheses and domain within which a plan applies or a claim holds. |
| **Search mode** | The campaign's evidence obligation: `ProofGenerating` or `Heuristic` in the finite admission workflow. It is independent of provenance and plan role. |
| **Heuristic** | A choice lacking the coverage justification required for a stronger claim. A heuristic execution may still use admitted reductions. |
| **Query admission** | A check that a representation supports a requested observable and its assumptions. Rejection is not a negative answer to the query. |
| **Admitted observable** | A readout checked to be constant on every class of a validated finite quotient. It reuses that quotient's declared transitions; it does not establish a different lowering. |

## Campaigns and service control

| Term | Meaning |
|---|---|
| **Campaign** | A bounded investigation that proposes candidates, checks them, and executes solves under fixed goals and budgets. `ergodis_session::campaign::Campaign` implements the binary-composition reduction family. |
| **Campaign state view** | A transient `Snapshot` of campaign state. It is neither a persisted checkpoint nor a constructor for authority. |
| **Run report** | The observed result of a campaign execution. It is distinct from a durable `RunRecord`. |
| **Operation** | One tracked command, such as checking or solving. Its outcome need not equal the campaign's current evidence state. |
| **Outcome** | What a particular command did. Later evidence does not retroactively change an earlier outcome. |
| **Cancel** | A campaign command that gates later propose, check, and execute commands. It cannot interrupt the synchronous command already running. |
| **Resume** | A campaign command that removes the cancellation gate. It does not restore a process, replay work, or continue a saved search stack. |
| **Checkpoint** | A bounded campaign document containing the original specification and command history. Restoring it replays checks and solves. |
| **Replay** | Reexecution of identified inputs and commands followed by comparison with recorded outcomes. It repeats physical work. |
| **Session service** | The in-process owner of several named campaigns, request identities, retry records, and service revisions. It is not durable storage. |
| **Session ID** | A host-issued identifier for one service lifetime or generation. It is not a durable run identity or credential. |
| **Campaign ID** | A bounded host name for an in-memory campaign within a session service. |
| **Request ID** | A position in the service's coordinated request stream, used for bounded retry and conflict detection. |
| **Service revision** | The order of accepted transitions for one campaign in a service. It is distinct from candidate revision and repository revision. |
| **Frontend** | A browser, notebook, CLI, TUI, or other client that presents and steers work. A frontend does not own mathematical authority. |
| **Worker** | A physical execution context with its own mutable workspace, such as a thread, process, or browser Web Worker. |
| **Control plane** | Commands and observations used to steer execution. The `ergodis-plan/native` feature supplies one optional native local host; Evolve is not limited to it. |

## Runs, artifacts, and repositories

| Term | Meaning |
|---|---|
| **Run ID** | A UUIDv7 identity for one durable run. It is independent of content hashes, process IDs, session IDs, and repository revisions. |
| **Content identity** | A hash of immutable bytes under a declared kind and format. Integrity does not establish provenance or mathematical correctness. |
| **Run specification** | An immutable `RunSpec` naming the model, query, representation, semantics, packages, and search mode. Its content hash is not a Run ID. |
| **Run record** | An immutable `RunRecord` boundary with a Run ID, specification reference, sequence, source, artifacts, and typed predecessor or fork linkage. Decoding it starts no process. |
| **Fork** | A new run derived from an exact parent record boundary, with a fresh Run ID and explicit linkage. It does not inherit admission for changed inputs. |
| **Artifact** | A typed immutable object such as a certificate, checkpoint, trace, or compiled cache. Presence and integrity do not imply verification or resumability. |
| **Annotation** | A versioned note attached to a record or artifact. Editing it does not alter immutable evidence. |
| **Run bundle** | A bounded portable container for records, specifications, and selected payloads. Its reader checks included content and lineage and reports missing dependencies; it does not activate or verify a run. |
| **Repository** | A cold record and artifact store implementing immutable publication, heads, writer fencing, attempts, accounting, receipts, and annotations. It does not execute a solver or check mathematics. |
| **Memory repository** | The bounded volatile reference implementation of the repository contract. Dropping it loses its state. |
| **Filesystem repository** | The bounded Unix local-filesystem host in `ergodis-repository-native`, with advisory writer locking and restart-persistent acknowledgements under its documented path and failure assumptions. |
| **Repository revision** | The order of accepted repository commands. It is distinct from a run record's immutable identity and a service revision. |
| **Execution attempt** | One repository-accounted activation of a run. Replacement or compatible restart uses a fresh attempt identity. |
| **Writer fence** | A monotonically increasing ownership token binding a repository, run, and attempt. It is not a credential and does not itself stop an old worker. |
| **Logical work** | Reproducible campaign work reserved and charged by transition semantics. |
| **Physical work** | Actual computation, including replay and recovery. It is accounted separately from logical work. |

## Rules and recursive queries

| Term | Meaning |
|---|---|
| **Weighted rule** | A finite rule whose body matches tuples and whose head derives a tuple with a weight combined under the declared carrier operations. |
| **Closure** | The least fixed point produced by the supplied finite weighted-rule evaluator for an admitted program and bounds. |
| **Support certificate** | A certificate that records a supporting rule application for each derived weighted fact. |
| **Ranked certificate** | A certificate assigning finite derivation ranks to tuples so the checker can establish well-founded support. |
| **Derivation certificate** | A derivation trace checked against the program and closed-world result. |
| **Demand** | The supplied demand-driven semi-naive evaluation strategy, which restricts evaluation to tuples relevant to the query without changing the admitted rule semantics. |

## Contracts and limits

See [language semantics](language-semantics.md),
[campaign semantics](campaign-semantics.md), [run records](run-records.md),
[the repository contract](run-repository.md),
[independent verification](verification.md), and the
[finite weighted-rule contract](rule-contract.md) for executable contracts and
hard limits.
