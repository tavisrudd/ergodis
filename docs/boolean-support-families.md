# Complete Boolean support families

`ergodis_rules::family` extracts minimal base-fact supports after evaluation.
It uses every rule match in the checked least model, including alternative
matches for an already present head. A multi-atom rule takes the union of
one support per premise. Subsets absorb supersets; facts repeated in a
product occur once. An empty family denotes an underivable tuple.

`ergodis_verify::family::check` independently admits the original source,
checks its complete model certificate, and rebuilds tuple stores and join
indexes. Earlier-node proof references establish derivability. An antichain
check and closure over all premise-family products establish completeness
and minimality. The producer's join indexes and match order have no authority.

The bounded representation allows 524,288 proof nodes, 2,097,152 fact IDs,
eight facts per support, 1,024 supports per head and 16,777,216 processed
products. Exhaustion refuses the claim. Construction reserves flat pools;
the iterative family and checking loops allocate nothing after setup.

The dense format `boolean-support-families.le.v1` uses the standard certificate
envelope, including the original source identity. Its little-endian payload
starts with two `u32` counts: nodes and pooled fact IDs. Eight `u32` columns
follow, each of node-count length: global head row, rule, four premise
references, support offset and support length. The length word's top bit
marks final family membership; all other bits encode a length from zero to
eight. The last column is followed by the pooled fact IDs. The payload is
limited to 24 MiB, with checked counts, support ranges and exact end of input.
Global tuple rows concatenate the complete model's relation rows. Premises
are one-based earlier proof-node references; unused slots are zero. The
all-ones rule value marks a base node, whose first premise slot instead names
the one-based original fact. Decoding is inspection, not verification.

`ergodis_datalog_module::repair` combines checked families with the existing
bounded hitting kernel. A caller supplies the original prepared source and
immutable forbidden and required heads. Required-family intersections identify
undeletable facts. The reduction is accepted only when every required head
also has a support disjoint from all remaining candidates. A checked repair
and a refutation at every lower cardinality establish unit-cost optimality
over all original base facts. Restoring facts outside violating supports
cannot create a violation and can only help required access.

The current repair entry point admits four reduced candidates, two distinct
clauses and budgets zero through two. It refuses a different reduction rather
than silently claiming an optimum within a smaller candidate subset. The
original and repaired model certificates remain separate evidence components
in their existing formats. Browser display and provider readout integration
are separate from these Rust entry points. Weighted costs and a collateral
objective are not established.
