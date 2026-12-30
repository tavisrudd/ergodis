# Rules over facts

`ergodis reachable` finds every fact that follows from rules, and `ergodis
least-costs` finds the least cost of each. An independent checker accepts a
certificate of the whole answer before it is printed, so a fact that is missing
from the answer does not follow.

A program can have at most 1024 different labels and 262144 facts, and
[often fewer labels](#limits).

## Find what follows

```sh
echo '{"rules": "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z).", "facts": {"edge": [["a", "b"], ["b", "c"]]}}' | ergodis reachable
```

`relations` in the answer holds the facts of each relation, the given ones
included, ordered by label:

```json
{"path": [["a", "b"], ["a", "c"], ["b", "c"]], "edge": [["a", "b"], ["b", "c"]]}
```

## Find least costs

```sh
echo '{"rules": "dist(y) :- dist(x), road(x, y).", "facts": {"dist": [{"tuple": ["home"], "cost": 0}], "road": [{"tuple": ["home", "mall"], "cost": 4}, {"tuple": ["home", "park"], "cost": 1}, {"tuple": ["park", "mall"], "cost": 2}]}}' | ergodis least-costs
```

A rule adds the costs of its conditions, and each fact gets the least cost over
all the ways to derive it. `relations` is then:

```json
{"dist": [{"tuple": ["home"], "cost": 0}, {"tuple": ["mall"], "cost": 3}, {"tuple": ["park"], "cost": 1}], "road": [{"tuple": ["home", "mall"], "cost": 4}, {"tuple": ["home", "park"], "cost": 1}, {"tuple": ["park", "mall"], "cost": 2}]}
```

Costs are integers from 0 to 4294967294. When a fact is given twice, the smaller
cost counts. A least cost above that range is an error, never a missing fact.

## Limits

| Limit | Value |
| :--- | :--- |
| Different labels in the facts and rules | 1024 |
| Facts, counting each repeat | 262144 |
| Variables of a rule | 3 |
| Conditions of a rule | 2 |
| Arguments of a relation | 3 |
| Rules | 128 |
| Relations | 32 |

Rules with more variables, and relations with more arguments, allow fewer labels:

| Program | Most labels |
| :--- | :--- |
| Distances from one place, as in [least costs](#find-least-costs) above | 1023 |
| All paths of a graph, as in the two `path` rules above | 644 |
| One relation with 3 arguments | 101 |
| Two relations with 3 arguments | 80 |

For example, the `path` rules answer for a graph of 600 nodes with up to 262144
edges. The error of a program beyond a limit says how many labels fit its rules.

Two sums decide this. With L labels, a relation with n arguments has L^n possible
tuples. The solver keeps a value for each, at most 1048575 for all relations
together. A rule with v variables is tried for L^v choices of labels, at most
268435456 for all rules together. This also limits the time, whatever the costs are: the largest programs took up to
about 8 seconds on a laptop, and up to 12 in the npm package. `--timeout SECONDS`, or
`timeout=` in Python, stops earlier with an error. In npm, stop a Worker. For larger
Boolean programs, use the [Datalog evaluator](datalog-and-ide-analysis.md).

The facts of an answer can take at most 268435456 bytes, with their labels. Each
fact repeats the text of its labels, so this limits long ones: 644 nodes that all
reach each other can have labels of about 300 characters. With longer texts, use
integers as labels and look up the texts afterwards.

## Write rules

`dist(y) :- dist(x), road(x, y).` says that `dist(y)` holds if `dist(x)` and
`road(x, y)` hold for some `x`. Each rule ends with a period.

- **Every name inside brackets is a variable.** In `road(home, y)`, `home` is a
  variable that matches any label, not the label `"home"`. Text labels cannot be
  written in a rule. To start from one label, give it a relation of its own in
  the facts, as `dist` does above.
- Capital letters have no special meaning. Names start with a letter and hold up
  to 64 letters, digits and `_`.
- Labels are all text or all 64-bit integers. A rule can name an integer label
  from 0 to 4294967295, as in `near(y) :- road(7, y).` The answer prints integer
  labels as plain numbers. A reader that stores numbers as 64-bit floating point,
  as JavaScript does, rounds those beyond 2^53.
- A relation can have no arguments: `found() :- path(x, x).` derives the fact `[]`
  if there is a cycle.
- Each variable on the left must also appear on the right.
- Each relation on the right needs facts, possibly an empty list, or a rule that
  derives it. Each relation in the facts must be used by a rule. A misspelled
  name is therefore an error and not a smaller answer.
- Comments, negation, comparisons and arithmetic are not supported. The error marks
  the part at fault and says what to write instead, where that keeps the meaning.

## Check the answer yourself

`program` is the numeric document that was solved, in the form that
`ergodis rules-cert` reads, and `certificate` is the certificate for it. `program` is printed without
spaces, because that command reads at most 33554432 bytes. Each label number in
them, counted from 0, is a position in `labels`. With `--support`, the
certificate names a rule for each derived fact.
[Finite weighted rule contracts](rule-contract.md) describes both documents.

Mistakes in the input are listed on standard error with a stable
[code](errors.md), as text or with `--error-format json`. The places of mistakes
in a rule count lines and columns in the rule text.

In Rust, `ergodis::rule_io::reachable` and `least_costs` take the bytes of the
document. They need the `rules` feature, which `cli` includes. To check a
certificate without the solver, use `verify` and `verify_support` of
`ergodis_verify::unlisted`.
