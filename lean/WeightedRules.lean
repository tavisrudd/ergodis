import WeightedRules.AxiomAudit
import WeightedRules.ConvergenceAxiomAudit
import WeightedRules.IncrementalAxiomAudit
import WeightedRules.LoweringSquareAxiomAudit
import WeightedRules.OracleAxiomAudit
import WeightedRules.OutputConvergenceAxiomAudit
import WeightedRules.OrderedConvergenceAxiomAudit
import WeightedRules.FiniteLoweringChecks
import WeightedRules.RoundConvention.Retained
import WeightedRules.RoundConvention.DomainThree
import WeightedRules.RoundConvention.DomainFour
import WeightedRules.RoundConvention.DomainFive
import WeightedRules.RoundConvention.DomainSix
import WeightedRules.SupportAxiomAudit
import WeightedRules.LeastCostChecks
import WeightedRules.RelationalSupportAxiomAudit
import WeightedRules.SupportConvention.Raw
import WeightedRules.SupportConvention.DomainThree
import WeightedRules.SupportConvention.DomainFour
import WeightedRules.SupportConvention.DomainFive
import WeightedRules.SupportConvention.DomainSix

/-!
# Finite weighted rules: library root

Importing this module elaborates every terminal of the library: the polynomial
rule contract and its bounded min-plus and Boolean instances, scalar-round and
rule-output convergence over ordered inflationary algebras with their sharpness
witnesses, reflective certificate checking,
incremental replay, source lowering squares, finite event lowering, readout
minimality, finite ground relational support, and the external witness examples.
Each imported audit module
asserts the exact logical axioms of its terminals through `#guard_msgs`, so a
build of this module fails if any terminal acquires `sorryAx`, a native
evaluation axiom, or any other unexpected dependency. The round-convention
modules check, by kernel reduction on producer-emitted tables, that the
external producer's grounding, from-zero round counts and incremental sweep
counts coincide with the synchronous iterate defined here. The support
modules check the producer's support certificates, whose acceptance proves
least fixedness in one pass without replaying the iterate. The least-cost module
proves that values which pass one more scan of the rules are the exact least costs
over the unbounded natural numbers, and that infinite then means underivable.
The relational support module separately proves least fixedness from strict
ranked support and closure over admitted ground instances, and exactness of
column-restricted complement under explicit binding and layer premises.
-/
