# Rules over facts

`ergodis reachable` finds every fact that follows from rules, and `ergodis
least-costs` finds the least cost of each. An independent checker accepts a
certificate of the whole answer before it is printed, so a fact that is missing
from the answer does not follow.

## Limits

The solver holds every possible tuple in memory, so it suits small sets of
labels. The limits a program meets first are:

| Limit | Value |
| :--- | :--- |
| Different labels in the facts and rules | 32 |
| Possible tuples of all relations together | 4095 |
| Arguments of a relation | 3 |
| Conditions of a rule | 2 |
| Variables of a rule | 3 |
| Rules | 128 |
| Relations | 32 |
| Numeric document of the program | 1048576 bytes |

Every relation can hold each combination of labels: with L labels, a relation
with n arguments has L^n possible tuples. The sum over all relations, those in
the facts and those the rules derive, must be at most 4095. One relation with 3 arguments therefore
allows at most 15 labels (15^3 = 3375), and so does one with 3 arguments beside
one with 2. Two relations with 3 arguments, as when one is derived from the
other, allow at most 12 (2 × 12^3 = 3456).

The numeric document is the `program` in the answer, described
[below](#check-the-answer-yourself). It holds every fact as often as it was
given, and only repeats can make it too long: a program within the other limits
has at most 4095 different facts, which always fit. A fact takes at least 37
bytes, so at most 28332 facts without arguments fit, and fewer with arguments or longer
relation names. Above 65536 facts, the error gives their number instead of the bytes.
Give each fact once, with its least cost. In Python, pass a `set` of tuples.

The work is limited too. Each rule tries L^v choices of labels, where v is its
number of variables; all rules together may try at most 65536, and these choices
times the possible tuples plus 2 must stay within 16777216. This allows the two
`path` rules below at most 24 labels. The error of a program beyond a limit says
how many labels fit its rules. For larger Boolean programs, use the
[Datalog evaluator](datalog-and-ide-analysis.md).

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
spaces, because that command reads at most 1048576 bytes. Each label number in
them, counted from 0, is a position in `labels`. With `--support`, the
certificate names a rule for each derived fact.
[Finite weighted rule contracts](rule-contract.md) describes both documents.

Mistakes in the input are listed on standard error with a stable
[code](errors.md), as text or with `--error-format json`. The places of mistakes
in a rule count lines and columns in the rule text.

In Rust, `ergodis::rule_io::reachable` and `least_costs` take the bytes of the
document. They need the `rules` feature, which `cli` includes.
