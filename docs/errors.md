# Error codes

`ergodis assign`, `select`, `sat`, `smt`, `reachable` and `least-costs` give each error
in a document, a script or the solver a code, the word in brackets after `error`.
Mistakes in the command line itself, such as an option that does not exist or
`--timeout abc`, have no code: they are refused before the command runs, in plain
text whatever `--error-format` says, with exit status 2. The errors with a code exit
with status 1. A code keeps its meaning between releases, so programs
can depend on it; the wording of a message may change. New releases may add
codes. [Errors](allocation-specializations.md#errors) describes the text and
JSON forms of a report. In the JSON form, `text` is the text form of an error
that is not at a path in a document. An error in a script also gives the place
by line and column, counted from 1, and the text form marks it. A mistake in the
body of a function made with `define-fun` can show only where the function is
used, because it can depend on the arguments. The use is then the place, and the
part of the body is marked beside it when the same script defines the function.

Most sections below show a command that fails with the code, followed by a
corrected command where there is one. Paste them into a shell.

## Malformed input

These errors have the kind `input`.

### `not-json`

The input is not a JSON document in UTF-8. The message marks the character where
reading stopped, or the bracket that was never closed.

```sh
echo '{"capacities": [1], "jobs": [[[1]],]}' | ergodis assign
echo '{"capacities": [1], "jobs": [[[1]]]}' | ergodis assign
```

### `not-text`

A field name, a label or the rule text contains half of a surrogate pair, such as
`\ud83d` without the `\ude00` that completes it, or an SMT-LIB script is not UTF-8 text. Write the
whole character, or save the script as UTF-8.

### `not-dimacs`

The input of `ergodis sat` is not a formula in DIMACS CNF, or its clauses do not match its
header. The header `p cnf 2 2` promises 2 clauses over the variables 1 and 2. Each clause is
a list of variables, with a minus sign for a negated one, and ends in 0. Lines that start
with `c` are comments, also between clauses, but not after a clause on the same line.
Neither number of the header may pass 4294967295. The message can say on which line the
mistake is only for the line `%`.

Many files of the old SATLIB collection end in a line `%` and a line `0`, which are not
part of DIMACS CNF. Such a file can be used without them. Decompress a compressed file
first, as in `gzip -dc FILE | ergodis sat`.

```sh
printf 'p cnf 2 2\n1 2 0\n-1 -2\n' | ergodis sat
printf 'p cnf 2 2\n1 2 0\n-1 -2 0\n' | ergodis sat
```

### `missing-field`

A required field is absent. `assign` needs `capacities` and `jobs`, `select`
needs `budget` and `groups`, and each option of a group needs `cost` and
`value`. `reachable` and `least-costs` need `rules` and `facts`, and each fact of
`least-costs` needs `tuple` and `cost`.

```sh
echo '{"budget": 5, "groups": [[{"cost": 3}]]}' | ergodis select
echo '{"budget": 5, "groups": [[{"cost": 3, "value": 4}]]}' | ergodis select
```

### `unknown-field`

A field has a name that the document does not use. Unknown fields are refused
because a misspelled optional field would otherwise be ignored silently.

```sh
echo '{"budget": 5, "gruops": []}' | ergodis select
echo '{"budget": 5, "groups": []}' | ergodis select
```

### `duplicate-field`

A field is given twice, or under both its current and its older name. The older
names are `families` for `jobs` and `groups`, `load` for `cost`, and `score` for
`value`.

```sh
echo '{"budget": 5, "groups": [], "families": []}' | ergodis select
echo '{"budget": 5, "groups": []}' | ergodis select
```

### `number-range`

An integer is outside its range. Capacities, loads, budgets and costs go from 0
to 4294967295, weights from 1 to 4294967295, and values from
-9223372036854775808 to 9223372036854775807, as do integer labels
in facts. An integer in a rule goes from 0 to 4294967295. In `least-costs`, a cost
goes up to 4294967294.

```sh
echo '{"capacities": [5], "jobs": [[[-1]]]}' | ergodis assign
echo '{"capacities": [5], "jobs": [[[1]]]}' | ergodis assign
```

### `load-count`

An option of a job does not have one load for each capacity. Write 0 for a
capacity that the option does not use.

```sh
echo '{"capacities": [5, 4], "jobs": [[[3, 0]], [[2]]]}' | ergodis assign
echo '{"capacities": [5, 4], "jobs": [[[3, 0]], [[2, 0]]]}' | ergodis assign
```

### `weight-count`

`positive_grading` does not have one weight for each capacity. The packages take
it as an option of `assign`, `positive_grading` in Python and `positiveGrading` in
JavaScript, and with named capacities they need a weight for each name.

```sh
echo '{"capacities": [5, 5], "jobs": [[[2, 0], [0, 1]]], "positive_grading": [1]}' | ergodis assign
echo '{"capacities": [5, 5], "jobs": [[[2, 0], [0, 1]]], "positive_grading": [1, 2]}' | ergodis assign
```

### `grading`

`positive_grading` is an optional list of weights that can make the search
faster. Multiplying each load by its capacity's weight and adding the products
must give the same positive total, within 64 bits, for every option, and at least
one option must fit. Options that cannot fit, or that another option of the job
makes unnecessary, do not count. Weights that pass leave the number of jobs
assigned unchanged.

```sh
echo '{"capacities": [5, 5], "jobs": [[[2, 0], [0, 1]]], "positive_grading": [1, 1]}' | ergodis assign
echo '{"capacities": [5, 5], "jobs": [[[2, 0], [0, 1]]], "positive_grading": [1, 2]}' | ergodis assign
```

### `no-budget`

`budget` is an empty list.

```sh
echo '{"budget": [], "groups": [[{"cost": 1, "value": 1}]]}' | ergodis select
echo '{"budget": [5], "groups": [[{"cost": 1, "value": 1}]]}' | ergodis select
```

### `no-values`

The `value` of an option is an empty list.

```sh
echo '{"budget": 5, "groups": [[{"cost": 1, "value": []}]]}' | ergodis select
echo '{"budget": 5, "groups": [[{"cost": 1, "value": [1]}]]}' | ergodis select
```

### `value-count`

Two options have different numbers of values. Values are compared position by
position, the most important first, so every option needs the same number.

```sh
echo '{"budget": 5, "groups": [[{"cost": 1, "value": 1}], [{"cost": 1, "value": [2, 3]}]]}' | ergodis select
echo '{"budget": 5, "groups": [[{"cost": 1, "value": [1, 0]}], [{"cost": 1, "value": [2, 3]}]]}' | ergodis select
```

### `option-range`

The value of a command option is outside its range. `--threads` must be 1 or
more. With `--race` it must be 2 or more. `--max-work` must be 0 or more,
and `--timeout` a finite number of seconds that is 0 or more. The same ranges hold
for the options of the packages, such as `maxWork`. `schedule` gives this error for
`--timeout` too.

```sh
echo '{"capacities": [1], "jobs": [[[1]]]}' | ergodis assign --threads 0
echo '{"capacities": [1], "jobs": [[[1]]]}' | ergodis assign --threads 1
```

### `unreadable-input`

The input file cannot be opened or read. The message gives the system's reason.
Check the path and its permissions, or leave out `--input` to read standard
input.

### `unwritable-output`

The directory given to `--dense-out` does not exist, or a file in it could not be
written. Or the file given to `sat --proof` exists already, which `sat` never
overwrites, or could not be written; `sat` then gives no answer. Or the answer could not
be written to standard output, as when the disk is full or the program reading it has
ended. An `smt` script then stops after the command whose answer was lost, unless
`--dense-out` asks for the other certificates. Without standard error as well, only the
exit status 1 tells. A standard output that the caller has closed, as `>&-` does in a
shell, gives the same error. To discard an answer, send it to `/dev/null`.

## Malformed rules

These errors have the kind `input`. They concern the rule text of `ergodis
reachable` and `least-costs`, and the facts that go with it. [Rules over
facts](rules.md) describes both.

### `rule-shape`

A part of a rule does not have the form of a rule, such as a condition without
brackets, two arguments without a comma between them, or a missing `:-`. A rule
looks like `path(x, y) :- edge(x, y).`

```sh
echo '{"rules": "p(x) :- e.", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": []}}' | ergodis reachable
```

### `missing-period`

A rule ends without a period.

```sh
echo '{"rules": "p(x) :- e(x)", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": []}}' | ergodis reachable
```

### `fact-in-rules`

The rule text holds a fact. Facts are given in `facts`, under the name of their
relation.

```sh
echo '{"rules": "e(a). p(x) :- e(x).", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": []}}' | ergodis reachable
```

### `unbound-variable`

A variable on the left of a rule is in none of its conditions, so it could stand
for any label.

```sh
echo '{"rules": "p(x, z) :- e(x, y).", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x, y) :- e(x, y).", "facts": {"e": []}}' | ergodis reachable
```

### `no-rules`

The rule text is empty or has only white space.

```sh
echo '{"rules": "", "facts": {}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": []}}' | ergodis reachable
```

### `unknown-relation`

A rule uses a relation that has no facts and that no rule derives, or no rule
uses a relation of the facts. Either can be a misspelled name. Pass an empty list
for a relation that is meant to have no facts.

```sh
echo '{"rules": "p(x) :- raod(x).", "facts": {"road": [["a"]]}}' | ergodis reachable
echo '{"rules": "p(x) :- road(x).", "facts": {"road": [["a"]]}}' | ergodis reachable
```

### `tuple-length`

A tuple has another number of labels than the rules give the relation.

```sh
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [["a", "b"]]}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [["a"], ["b"]]}}' | ergodis reachable
```

## Malformed SMT-LIB scripts

These errors have the kind `input`. `ergodis smt` runs each command as soon as
its closing bracket is read, and it runs none after the first mistake, so the answers
of the checks before that mistake are printed. It then
[looks for more mistakes](smt.md#errors-pipes-and-files), except in a script from a pipe. With
`--format json`, and in the packages, the brackets of the whole script are read
first: a mistake in them stops the script before any command runs.

### `unclosed-bracket`

A `(` in a script or a rule has no matching `)`.

```sh
echo '(assert (> 2 1)' | ergodis smt
echo '(assert (> 2 1))' | ergodis smt
```

### `extra-bracket`

A `)` in a script or a rule has no matching `(`.

```sh
echo '(assert (> 2 1)))' | ergodis smt
echo '(assert (> 2 1))' | ergodis smt
```

### `unclosed-name`

A name that starts with `|` has no closing `|`.

```sh
echo '(declare-const |my count Int)' | ergodis smt
echo '(declare-const |my count| Int)' | ergodis smt
```

### `unclosed-string`

A string that starts with `"` has no closing `"`. In a rule the same holds for `'`,
and the closing one must be on the same line.

```sh
echo '(set-info :source "notes)' | ergodis smt
echo '(set-info :source "notes")' | ergodis smt
```

### `unexpected-character`

A character has no meaning in SMT-LIB where it stands. Such a character can
appear only in a comment, a string, or a name between bars. In rules the code also
covers comments, which are not supported, and a period inside brackets. A file saved
with a byte order mark starts with such a character: save it without the mark.

```sh
echo '(assert [> 2 1])' | ergodis smt
echo '(assert (> 2 1))' | ergodis smt
```

### `malformed-number`

A word that starts with a digit or `#` is not a number.

```sh
echo '(declare-const x Int) (assert (= x 12abc))' | ergodis smt
echo '(declare-const x Int) (assert (= x 12))' | ergodis smt
```

### `command-shape`

A command has too few or too many parts, or a part of the wrong form, such as a
number where a name belongs, or its brackets are empty. The error names the missing
part when the others are in their places, and shows the form to write. `check-sat`
takes no assumption: assert it between `(push 1)` and `(pop 1)`. The code also
covers the name of a file where the script's text belongs.

```sh
echo '(declare-const x)' | ergodis smt
echo '(declare-const x Int)' | ergodis smt
```

### `late-option`

`:global-declarations` is set after a declaration, a definition, an assertion or a
`push`. As SMT-LIB requires, it holds for a whole script. `set-logic`, `set-info` and
other options can come before it.

```sh
echo '(push 1) (set-option :global-declarations true)' | ergodis smt
echo '(set-option :global-declarations true) (push 1)' | ergodis smt
```

### `unknown-command`

A command has a name that SMT-LIB 2.7 does not have. Commands of only one
solver, such as `minimize`, have this code too. The error offers the one command
whose name is clearly nearest.

```sh
echo '(chekc-sat)' | ergodis smt
echo '(check-sat)' | ergodis smt
```

### `unknown-type`

No type has this name at the marked place: it is not Int or Bool, and no
`(declare-sort NAME 0)` before it is still in effect. A type declared after
`push` ends with the matching `pop`, unless `:global-declarations` is on. Types
of only one solver, such as `Seq`, have this code too.

```sh
echo '(declare-const c Color)' | ergodis smt
echo '(declare-sort Color 0) (declare-const c Color)' | ergodis smt
```

### `term-shape`

A part of a formula is not an expression. Examples are an empty `()`, a `let`
without a body, and brackets that start with a number.

```sh
echo '(assert (let ((z 1))))' | ergodis smt
echo '(assert (let ((z 1)) (> z 0)))' | ergodis smt
```

### `unknown-symbol`

A name in a formula is not declared, or `pop` removed its declaration, or it is
the name of a type. A `let` gives its names a value only in its body. An
operator of another language that comes first in its brackets, such as `==`, gets
the SMT-LIB operator as help. When one declared name is clearly the nearest, the
error asks whether it was meant.

```sh
echo '(declare-const count Int) (assert (> cuont 3))' | ergodis smt
echo '(declare-const count Int) (assert (> count 3))' | ergodis smt
```

### `negative-number`

SMT-LIB reads `-5` as a name. A negative number is written with the operator `-`
in brackets.

```sh
echo '(declare-const x Int) (assert (> x -5))' | ergodis smt
echo '(declare-const x Int) (assert (> x (- 5)))' | ergodis smt
```

### `operator-order`

An operator stands second in its brackets. SMT-LIB puts it first, before its
arguments. The error can show the corrected expression when there are two
arguments and their types fit the operator.

```sh
echo '(declare-const x Int) (assert (x > 3))' | ergodis smt
echo '(declare-const x Int) (assert (> x 3))' | ergodis smt
```

### `not-a-function`

A constant, a parameter, a name bound by `let`, `true` or `false` comes first in
brackets, where an operator or a function must. A constant takes no arguments and
is written without brackets.

```sh
echo '(declare-const x Int) (assert (= (x 1) 3))' | ergodis smt
echo '(declare-fun x (Int) Int) (assert (= (x 1) 3))' | ergodis smt
```

### `missing-arguments`

A function or an operator is used as if it were a value. Write it in brackets
with its arguments.

```sh
echo '(declare-fun f (Int) Int) (assert (= f 3))' | ergodis smt
echo '(declare-fun f (Int) Int) (assert (= (f 1) 3))' | ergodis smt
```

### `name-taken`

A name is declared twice. The error also marks the earlier declaration, unless
it is in an earlier script of the same session. A name declared after `push` can
be declared again after the matching `pop`, unless `:global-declarations` is on.
A `:named` label counts as a declaration of its name. The code also covers a `let`
that gives one name two values, and a `define-fun` with two parameters of one name.

```sh
echo '(declare-const x Int) (declare-const x Bool)' | ergodis smt
echo '(declare-const x Int) (declare-const y Bool)' | ergodis smt
```

### `reserved-name`

A declaration uses a name that is built in, also when it stands between bars.

```sh
echo '(declare-const and Int)' | ergodis smt
echo '(declare-const both Int)' | ergodis smt
```

### `label-scope`

An expression with a `:named` label uses a name that a `let` around it binds, or a
parameter of the `define-fun` that holds it. SMT-LIB allows a label only on an
expression whose names have the same meaning everywhere. Leave the label out, or in an
`assert` put it on the outermost `let`.

```sh
echo '(assert (let ((x 1)) (! (= x 1) :named one)))' | ergodis smt
echo '(assert (! (let ((x 1)) (= x 1)) :named one))' | ergodis smt
```

### `type-mismatch`

An expression has another type than its place needs. SMT-LIB calls a type a
sort. The error names both types. Where there is one, it also marks the part of
the script that fixed the other type, such as the first argument of `=` or the
result type of a `define-fun`. For a constant given to an operator such as
`and` or `+`, it marks the constant's declaration.

```sh
echo '(declare-const x Int) (assert (and x true))' | ergodis smt
echo '(declare-const x Int) (assert (and (> x 0) true))' | ergodis smt
```

### `argument-type`

An argument of a declared or defined function has another type than the function
takes there. The error can mark that type in the declaration, when the same
script holds it.

```sh
echo '(declare-fun f (Int) Int) (assert (= (f true) 3))' | ergodis smt
echo '(declare-fun f (Int) Int) (assert (= (f 1) 3))' | ergodis smt
```

### `argument-count`

A function or an operator has too few or too many arguments. The error gives both
numbers and can mark the function's declaration, when the same script holds it. In
rules, a relation has different numbers of arguments in two places.

```sh
echo '(declare-fun f (Int) Int) (assert (= (f 1 2) 3))' | ergodis smt
echo '(declare-fun f (Int) Int) (assert (= (f 1) 3))' | ergodis smt
```

### `recursive-definition`

A function made with `define-fun` is used in its own definition.

```sh
echo '(define-fun g ((z Int)) Int (g z))' | ergodis smt
echo '(declare-fun f (Int) Int) (define-fun g ((z Int)) Int (f z))' | ergodis smt
```

### `nothing-to-pop`

`pop` closes more levels than are open. The error says how many are.

```sh
echo '(push 1) (pop 2)' | ergodis smt
echo '(push 2) (pop 2)' | ergodis smt
```

### `no-model`

`get-model` needs a check that answered `sat`. Either no check came before it, or
the last one gave another answer, which the error names.

```sh
echo '(get-model)' | ergodis smt
echo '(check-sat) (get-model)' | ergodis smt
```

### `stale-model`

A declaration, an assertion, `push` or `pop` came between the last check and
`get-model`, so the answer of that check does not describe the script any more.

```sh
echo '(declare-const x Int) (check-sat) (assert (> x 3)) (get-model)' | ergodis smt
echo '(declare-const x Int) (assert (> x 3)) (check-sat) (get-model)' | ergodis smt
```

## Wrong types

These errors have the kind `type`. They are reported before any other mistake in
the document, because lengths and ranges mean nothing until the types are right.

### `not-an-object`

The document is JSON, but not an object. The packages also use this code for a part
of a call that must give names, such as the options of a named job.

```sh
echo '[1]' | ergodis assign
echo '{"capacities": [1], "jobs": []}' | ergodis assign
```

### `not-a-list`

A list is needed here. A job is a list of options even when it has only one, and
an option of a job is a list of loads even when there is only one capacity.

```sh
echo '{"capacities": [5], "jobs": [[4]]}' | ergodis assign
echo '{"capacities": [5], "jobs": [[[4]]]}' | ergodis assign
```

### `not-an-integer`

An integer is needed here, written with digits only. Fractions, exponents,
Booleans and quoted numbers are refused even when they stand for a whole number,
such as `3.0`. Scale fractional data to integers before you write the document.

```sh
echo '{"capacities": [5], "jobs": [[[3.0]]]}' | ergodis assign
echo '{"capacities": [5], "jobs": [[[3]]]}' | ergodis assign
```

### `pair-shape`

An option of a group is not an object with `cost` and `value`, or a fact of
`least-costs` is not an object with `tuple` and `cost`.

```sh
echo '{"budget": 5, "groups": [[[3, 5]]]}' | ergodis select
echo '{"budget": 5, "groups": [[{"cost": 3, "value": 5}]]}' | ergodis select
```

### `not-a-string`

The rules must be one text. Write all rules in it, each with its period. In
Python, the script of `smt` must be text too: for a `pathlib.Path`, the help says
to call `.read_text()` first, and for bytes, `.decode()`.

```sh
echo '{"rules": ["p(x) :- e(x)."], "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": []}}' | ergodis reachable
```

### `not-a-tuple`

A fact is a list of labels, also when it has only one.

```sh
echo '{"rules": "p(x) :- e(x).", "facts": {"e": ["home"]}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [["home"]]}}' | ergodis reachable
```

### `not-a-label`

A label is text or an integer written with digits only.

```sh
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [[3.0]]}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [[3]]}}' | ergodis reachable
```

### `mixed-labels`

The labels of one document are all text or all integers. An integer in a rule is a
label too.

```sh
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [["home"], [1]]}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [["home"], ["1"]]}}' | ergodis reachable
```

### `costs-form`

`least-costs` needs a cost for each tuple, and `reachable` takes tuples without
costs.

```sh
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [["home"]]}}' | ergodis least-costs
echo '{"rules": "p(x) :- e(x).", "facts": {"e": [{"tuple": ["home"], "cost": 0}]}}' | ergodis least-costs
```

## Unsupported requests

These errors have the kind `unsupported`. The request is valid, but this build
cannot carry it out.

### `one-thread`

`--threads` asks for more than one thread, and the command was built without
threads. Build it with the Cargo feature `parallel`, or leave the option out.

### `timeout-unsupported`

A timeout was set in a browser's WebAssembly build, which has no clock. Limit
the search with `max_work` instead.

### `no-worker`

JavaScript only. `ErgodisWorker` could not start a Worker: the environment has
neither Web Workers nor Node's worker threads, Node is older than 20.16 or 22.3, or
the start failed, as when Node runs with `--permission` but without
`--allow-worker`. In the last case `found` holds the reason. Import the functions
from `ergodis` instead.

### `unsupported-command`

The script uses a command of SMT-LIB 2.7 that `ergodis smt` does not run. The
help says what to do instead where there is a way:

- `echo`, `get-info` and `get-option`: remove them, because the solver prints only
  the answers of `check-sat` and `get-model`.
- `reset`: start a new script, or put the commands to undo between `(push 1)` and
  `(pop 1)`. `reset-assertions`: put the assertions to undo there.
- `get-value`: after a `sat` answer, `get-model` gives every constant's value.
- `check-sat-assuming`: assert the assumptions and run `check-sat` between
  `(push 1)` and `(pop 1)`.
- `define-const`: write `(define-fun NAME () TYPE VALUE)`.

[SMT-LIB scripts](smt.md) lists every command that `smt` accepts.

```sh
echo '(check-sat-assuming (true))' | ergodis smt
echo '(check-sat)' | ergodis smt
```

### `unsupported-type`

A type belongs to a part of SMT-LIB that `ergodis smt` does not handle, such as
`Real`, `(Array Int Int)` or `(_ BitVec 8)`, or `declare-sort` gives a type
parameters. The types are Int, Bool and those declared with
`(declare-sort NAME 0)`.

```sh
echo '(declare-const y Real)' | ergodis smt
echo '(declare-const y Int)' | ergodis smt
```

### `unsupported-literal`

A value is not written as an integer. Decimals, strings, hexadecimal and binary
numbers are not supported. A fraction in a comparison goes away when both sides
are multiplied by the same positive number. In rules, the code covers fractions. A
fraction cannot be a label, so write it as text in the facts.

```sh
echo '(declare-const x Int) (assert (> x 1.5))' | ergodis smt
echo '(declare-const x Int) (assert (> (* 2 x) 3))' | ergodis smt
```

### `unsupported-quantifier`

`forall` and `exists` are not supported. The solver cannot assume that a formula
holds for every `z`. To prove that it does, declare a new constant and assert the
opposite of the formula for it. The answer `unsat` then means that the formula
follows from the other assertions. For `(assert (exists ((z Int)) ...))`, declare
a new constant and assert the formula for it.

```sh
echo '(assert (forall ((z Int)) (> (+ z 1) z)))' | ergodis smt
echo '(declare-const z Int) (assert (not (> (+ z 1) z))) (check-sat)' | ergodis smt
```

### `unsupported-expression`

An expression starts with `as`, `_`, `match` or `lambda`, which are not
supported. A formula uses a label that `:named` gave an expression, which SMT-LIB
allows: repeat the expression, or name it with `define-fun`. A rule contains
arithmetic, such as `y + 1`.

```sh
echo '(declare-const x Int) (assert (= (as x Int) 1))' | ergodis smt
echo '(declare-const x Int) (assert (= x 1))' | ergodis smt
```

### `unsupported-operator`

An operator such as `mod`, `div`, `abs` or `xor` is not supported. To use
`(mod x 2)`, declare new integers `q` and `r`, assert `(= x (+ (* 2 q) r))`,
`(<= 0 r)` and `(< r 2)`, and write `r` instead. `q` is `(div x 2)`. This works
for every positive number in place of 2.

For `xor` and `abs`, the help rewrites the expression itself: `(xor p q)` becomes
`(not (= p q))`, nested for more arguments, and `(abs x)` becomes
`(ite (< x 0) (- x) x)`, with the script's own parts in place of `p`, `q` and `x`.
Where a part is long, spans lines, or holds `xor`, `abs` or a `:named` term, the
help gives this general form instead.

```sh
echo '(declare-const x Int) (assert (= (mod x 2) 1))' | ergodis smt
echo '(declare-const q Int) (declare-const x Int) (assert (= x (+ (* 2 q) 1)))' | ergodis smt
```

### `unsupported-negation`

A rule contains `not`, `!` or another sign for negation. Rules can only add facts.
Work out the tuples for which the condition is false, and give them as facts of
their own relation.

### `unsupported-comparison`

A rule contains a comparison, such as `n > 3`. Give the tuples that satisfy it as
facts of their own relation.

```sh
echo '{"rules": "p(x) :- e(x, n), n > 3.", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x) :- e(x, n), over3(n).", "facts": {"e": [], "over3": []}}' | ergodis reachable
```

### `unsupported-constant`

A rule contains quoted text. Give the label a new relation of its own in the facts.
In `least-costs`, give that fact the cost 0.

```sh
echo '{"rules": "p(y) :- e(\"a\", y).", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(y) :- start(x), e(x, y).", "facts": {"start": [["a"]], "e": []}}' | ergodis reachable
```

### `rule-length`

A rule has more than two conditions. Derive a new relation from the first two, and
use it in their place.

```sh
echo '{"rules": "p(x, w) :- e(x, y), e(y, z), e(z, w).", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "q(x, z) :- e(x, y), e(y, z). p(x, w) :- q(x, z), e(z, w).", "facts": {"e": []}}' | ergodis reachable
```

### `nonlinear`

A product multiplies two values that are not fixed numbers.

```sh
echo '(declare-const x Int) (assert (= (* x x) 4))' | ergodis smt
echo '(declare-const x Int) (assert (= (* 2 x) 4))' | ergodis smt
```

### `race-unsupported`

`--race` does not support a script with very large integers. Leave it out.
The Python package writes it `race=True`. The JavaScript package has no race,
because its WebAssembly build runs on one thread.

### `dense-wide-model`

A check answered `sat` with a model that has an integer beyond 64 bits, and the
dense model record holds 64-bit values only. That check has no file; the other
checks still have theirs, and the error comes after the answers and after any
error of the script itself. Leave out `--dense-out`, or keep the integers of a
satisfiable check within 64 bits.

## Limits

These errors have the kind `limit`. The input is valid, but a limit stopped the
run before it had an answer. A limit is reported alone, and `value` in the JSON
form gives the limit when one number states it.

### `timeout`

The search reached `--timeout`. Raise it, or leave it out to run until the
answer is found. An SMT-LIB check that runs out of time answers `unknown`, and so
does every later one. A script gets this error when the time ends before its first
command runs, or before all of the script has been read from a pipe. After the
mistakes of a script, it says that the time ended before the rest of the script was
searched for more. `reachable` and `least-costs` stopped by it give no part of the answer. An
`assign` stopped by it gives its best plan, as described under `max-work`. A `select`
stopped before it has the answers gives none. When it is stopped during the check, all
answers are printed on standard output with `"certificate_checked": false`, still with
exit status 1, and Python gives them as the error's `best`. They are the solver's
answers without a proof, as with `--no-check`. How far a search gets in the time
depends on the machine and its load, so the same call can give another plan at another
time. The same holds for a stop at [`memory`](#memory).

### `max-work`

The search reached `--max-work`, which counts its work: the search steps it
takes and the comparisons it makes to drop plans that another plan beats. The
count repeats exactly for the same input and options, and it is the same with any
`--threads`, so a search stops at the same place. The count grows with time, but the
time for one unit differs between problems, so use `--timeout` to limit the time. A
stop at `--timeout` can come at another place, with another plan, in each run.
A stop can pass the limit by one block of work. A finished assignment prints the
number it needed as `work`, which is a guide for similar problems. A run with
`--max-work` repeats exactly on every machine, unless it stops at `--timeout` or at
[`memory`](#memory), which the error then says.

When `assign` stops at this limit, at `--timeout` or at `memory`, the message ends "the best
plan found assigns N of M jobs", and the best plan found so far is printed on
standard output, in the form of an answer, still with exit status 1. Another
plan may assign more jobs. A larger `--max-work` never gives a smaller plan.

The printed plan has one more number, `at_most`: it is proved that no plan
assigns more jobs than that. The message adds ", and no plan assigns more than
K" when K is less than the number of jobs. Perhaps no plan reaches it, so a plan
one job short of `at_most` may already be the best. A stopped search whose plan
assigns `at_most` jobs has the answer, which it prints with exit status 0. The
Python and npm packages give the plan as the error's `best`, and the number as
`at_most` or `atMost`.

The proof is a price for each capacity. Add the prices of all the capacity, and
for each job the amount by which its cheapest option that fits the capacities
costs less than 1, if any: a plan with more jobs than this sum would cost more
than all the capacity. The solver searches for prices that make the sum small, and
then computes the sum from the prices in whole numbers, without rounding.

The command and the Python and npm packages do not give the prices, so there
`at_most` rests on the solver. A Rust program can check it: `StoppedPlan`, from
`WeightedRepairWorkspace::plan_before_stop`, has the prices as `multipliers` over
one `denominator`.

```sh
echo '{"capacities": [3, 3], "jobs": [[[2, 0], [0, 2]], [[2, 0], [0, 2]], [[2, 0], [0, 2]]]}' | ergodis assign --max-work 0
echo '{"capacities": [3, 3], "jobs": [[[2, 0], [0, 2]], [[2, 0], [0, 2]], [[2, 0], [0, 2]]]}' | ergodis assign --max-work 1000
```

### `threads`

`assign` was given `--threads` above 1024. A command built without threads reports
[`one-thread`](#one-thread) instead.

```sh
echo '{"capacities": [1], "jobs": [[[1]]]}' | ergodis assign --threads 5000
echo '{"capacities": [1], "jobs": [[[1]]]}' | ergodis assign --threads 1
```

### `problem-size`

The assignment problem, or the search it needs, is too large for the solver.

### `groups`

A selection has more than 65,535 groups.

### `options-per-group`

A group has more than 255 options. An option can be left out when another option
of its group costs no more and is worth at least as much.

### `values-per-option`

An option has more than four values.

```sh
echo '{"budget": 5, "groups": [[{"cost": 1, "value": [1, 2, 3, 4, 5]}]]}' | ergodis select
echo '{"budget": 5, "groups": [[{"cost": 1, "value": [1, 2, 3, 4]}]]}' | ergodis select
```

### `output-size`

The number of budgets times the number of groups is above 1,048,576. Ask for
fewer budgets in each call.

### `value-total`

The values of the groups can add up to more than a 64-bit integer holds. Use a
larger unit for the values.

```sh
echo '{"budget": 2, "groups": [[{"cost": 1, "value": 9000000000000000000}], [{"cost": 1, "value": 8000000000000000000}]]}' | ergodis select
echo '{"budget": 2, "groups": [[{"cost": 1, "value": 9}], [{"cost": 1, "value": 8}]]}' | ergodis select
```

### `work`

The selection needs more table updates than `select` does in one call: 2^34
divided by the number of values plus 1, so 8589934592 for options with one value.
The updates are at most the budget plus 1, times the number of options, so a
larger unit for the costs and the budget reduces them. Rounding costs up and the budget
down keeps every answer within the real budget, but the best choice for the
rounded costs may not be the best for the exact ones.

### `memory`

For `select`, the selection needs a table of more than 256 MiB. The table grows with
the budget and, more slowly, with the number of groups. The advice under
[`work`](#work) applies.

When the message says that the system refused the memory, the table is within this
limit, but the process may not use as much as it needs, for example under `ulimit -v`
or in a page of a browser. The message gives the bytes. Give the process more memory,
or make the table smaller, as under [`work`](#work). When it names the answers, ask for
fewer budgets at once. In a container the system does not refuse memory but ends the
process: the command prints no answer, and the packages give
[`solver-stopped`](#solver-stopped).

For `assign`, the search needs more memory than the system gives, or than three quarters
of the memory that was available when it started, within the limits of its container.
It gives its best plan, as described under [`max-work`](#max-work). The limit is
`value` in the JSON form, which is null when the system refused the memory. How much
there is depends on the machine and the moment, so the same call can stop with another
plan at another time, or not stop. Use `--max-work` to stop at the same point
everywhere.

For `smt`, the formulas of a check need more memory than the solver allows itself.
The error gives an estimate of the need, and the limit.

```sh
echo '{"budget": 8000000, "groups": [[{"cost": 1, "value": 1}], [{"cost": 8000000, "value": 1}]]}' | ergodis select --no-check
echo '{"budget": 8000, "groups": [[{"cost": 1, "value": 1}], [{"cost": 8000, "value": 1}]]}' | ergodis select --no-check
```

### `certificate-work`

The proof of the answer needs more comparisons than `select` makes in one call, 2^33.
The comparisons are at most the budget plus 1 plus the number of budgets, times the
number of options and groups together. Pass `--no-check` for the same answer without a checked proof, or use a larger
unit as described under [`work`](#work). A selection that is refused as `memory` or
`work` never gets this code. There is no example here, because even the smallest input
with this error has hundreds of options.

### `certificate-memory`

The answer fits in memory, but the system refused the memory that the check of its proof
needs beside it. Pass `--no-check` for the same answer without a checked proof, or give
the process more memory.

### `nesting`

Brackets in a script are nested more than 1,048,576 deep.

### `script-size`

A script has 2 GiB or more.

### `push-levels`

A script would have more than 1,048,576 levels of `push` open. The error says how
many are open already.

```sh
echo '(push 99999999)' | ergodis smt
echo '(push 1)' | ergodis smt
```

### `formula-size`

A check, or the marked expression, is too large for the solver. The formulas of a
check have at most 16,777,216 parts. `distinct` compares each pair of its
arguments, and may compare at most as many pairs. The search has less room than this:
a much smaller `distinct` can already answer
[`unknown`](smt.md#when-a-check-answers-unknown). A script may also have at most
16,777,216 terms: each constant and each different use of a function is one, also
after `pop`.

### `arguments`

A formula uses a function with more than 16 arguments. Such a function may be
declared, but not used. In rules, a relation has more than 3 arguments.

```sh
echo '(declare-fun f (Int Int Int Int Int Int Int Int Int Int Int Int Int Int Int Int Int) Int) (assert (= 0 (f 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1)))' | ergodis smt
echo '(declare-fun f (Int Int Int Int Int Int Int Int Int Int Int Int Int Int Int Int) Int) (assert (= 0 (f 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1)))' | ergodis smt
```

### `expansion`

The functions made with `define-fun` use each other so often that replacing each
use by its definition takes too many steps. The steps allowed grow with the length
of the script. A script read from a file, or with `--format json` or
`--dense-out`, has the allowance of all its text from the start; a script sent
through a pipe has only that of the text received up to each command, so it may
be refused earlier than the same script read from a file.

### `labels`

The facts and rules of one program can use at most 1024 different labels. When the
rules allow fewer, the help says how many fit.

### `relations`

A program can have at most 32 relations.

### `rules`

A program can have at most 128 rules.

### `facts`

A program can have at most 262144 facts, and each repeat of a fact counts. Give
each fact once.

### `rule-variables`

A rule has more than 3 different variables.

```sh
echo '{"rules": "p(x, w) :- e(x, y), e(z, w).", "facts": {"e": []}}' | ergodis reachable
echo '{"rules": "p(x, z) :- e(x, y), e(y, z).", "facts": {"e": []}}' | ergodis reachable
```

### `name-length`

The name of a relation or a variable has more than 64 characters.

### `fact-space`

The solver holds every possible tuple of each relation, at most 1048575 in all. A
relation with 2 arguments and 300 labels counts 90000 tuples, whatever its facts
are. Use fewer labels, fewer relations, or fewer arguments.

### `answer-size`

The facts of the answer take more than 268435456 bytes with their labels, which is
more than the packages can return. Each fact repeats the text of its labels. Use short
labels, such as integers, and look up the long texts afterwards.

### `rule-work`

The rules need more work than the solver allows. A rule is tried for every choice
of labels for its variables, at most 268435456 choices for all rules together. A
rule with 3 variables and 300 labels has 27000000. Use fewer labels, or fewer
variables in each rule.

### `program-size`

The text of the rules takes more than 1048576 bytes.

### `cost-total`

The least cost of a fact is more than 4294967294, the most the solver can
represent. The message names the fact, for example `the least cost of p("a") is
more than 4294967294`. It is refused because the fact would otherwise look as if it did not follow.
Scale the costs down.

```sh
echo '{"rules": "p(x) :- e(x), f(x).", "facts": {"e": [{"tuple": ["a"], "cost": 4294967294}], "f": [{"tuple": ["a"], "cost": 1}]}}' | ergodis least-costs
echo '{"rules": "p(x) :- e(x), f(x).", "facts": {"e": [{"tuple": ["a"], "cost": 4294967293}], "f": [{"tuple": ["a"], "cost": 1}]}}' | ergodis least-costs
```

## Failures of the solver

These errors have the kind `fault`. The input is not at fault, and no answer is
given.

### `answer-rejected`

The solver found an answer, but the independent checker refused its certificate.
This is a defect in Ergodis. Please
[report it](https://github.com/tavisrudd/ergodis/issues) with the input.

### `internal`

The solver failed in a way that no input should cause. This is a defect in
Ergodis. Please [report it](https://github.com/tavisrudd/ergodis/issues) with
the input.

### `threads-unavailable`

The operating system did not start the threads that `--threads` or `--race` asks
for, or the one that `--timeout` of the rule commands needs. Ask for fewer, or leave
the option out.

## Errors of the packages

The Python and JavaScript packages raise an error as an exception with the same
codes and words, and name the place as their language writes it, such as
`jobs["build"]["fast"]`. They check in steps: first types, then names, such as a
resource that is not in the capacities, and then the solver checks the rest, such
as ranges. An error lists only mistakes of the first step that finds any, so
correcting them can bring up others. An exception lists at most five different
mistakes. Its `omitted` counts the further places with a mistake that the same step
found: those that repeat a listed mistake, and the mistakes after the first five.

The codes below come from a package and never from the command.

### `mixed-forms`

One part of a call uses names and another uses lists. Name the capacities, the jobs
and the options, or use lists for all of them. The same holds for the weights of
`positive_grading`, and for the groups of a selection and their options.

### `unknown-resource`

An option of a named job puts a load on a resource that is not in the capacities,
or `positive_grading` gives such a resource a weight. The error lists
the capacities, and asks whether the nearest name was meant.

### `option-name`

Python only. An option of a named job or group has the name `None`. In an answer
`None` means that the job or group gets no option, so the two could not be told
apart. Give the option another name, such as `"none"`.

### `option-type`

An option of a call has the wrong type, such as text for `check`, or text or a
fraction for an option that is an integer.

### `solver-stopped`

The solver stopped before it answered. The usual cause is an input whose search
needs more memory than there is: the system ends the process, or WebAssembly,
which has at most 4 GiB, stops. The searches of `assign` stop with [`memory`](#memory)
and their best plan instead, but reading a long list of jobs can still end so. Make the
input smaller, or run the `ergodis` command or the Python package on a machine with more
memory.

In JavaScript this is also the error when the browser cannot start the Web Worker,
or when a Node worker thread fails to start, throws or exits. If a small input
gives this error each time, it is a defect; please report it.

### `unexpected-reply`

A package cannot read the solver's reply. In Python the likely cause is that
`ERGODIS_BIN` names another version of `ergodis`. In JavaScript it is a defect in
the package; please report it.

### `command-failed`

Python only. The command failed and gave no error with a code. The message holds its
words. With `ergodis.run` this is how every error of a subcommand such as `schedule`
or `compose` arrives, and how `run` says that its arguments name no subcommand, or an
input file beside the document. Any other function raises it when the command itself breaks, or
when `ERGODIS_BIN` names a version that does not know the request.

### `no-document`

Python only. `ergodis.run` was called without a document, and its arguments neither
name the `help` subcommand nor ask for `--version` or `--help`. Pass the document that
the subcommand reads.

### `unknown-option`

JavaScript only. The options object has a name that the function does not use, such
as `maxWrok` for `maxWork`. In Python this is the interpreter's own
`TypeError`.

### `inexact-number`

JavaScript only. A number is above 9007199254740991 or below -9007199254740991, so
JavaScript may already have rounded it. Pass a bigint, such as `9007199254740993n`.
A capacity, load, weight, budget or cost cannot be that large, and gives
`number-range`.
Write a label of that size as text, together with all other labels of the call.

### `missing-item`

JavaScript only. An array has a gap, as in `[5, , 4]`.

### `bigint-needed`

JavaScript only. A total value of `select` or an integer in a model of `smt` is too
large for a JavaScript number to hold exactly. Pass `{ bigint: true }`.

### `terminated`

JavaScript only. `terminate()` stopped the Worker before it answered this call, or
the call came after it.
