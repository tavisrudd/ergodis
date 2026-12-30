# SMT-LIB scripts

`ergodis smt`, `ergodis.smt` in Python and `smt` in JavaScript run the same part
of SMT-LIB 2: statements about integers, Booleans, declared types and
uninterpreted functions, without quantifiers (the logic `QF_UFLIA`). An
[independent checker](verification.md) accepts a certificate of each `sat` and `unsat`
answer before it is given.

```sh
ergodis smt <<'EOF'
(declare-const x Int)
(assert (> x 3))
(check-sat)
(get-model)
EOF
```

```text
sat
(model
  (define-fun x () Int 4)
)
```

The command reads the script from a file named as `ergodis smt problem.smt2` or
`ergodis smt --input problem.smt2`, or from standard input without either; giving
both forms is a usage error.

## What `smt` accepts

| Command | What it does |
| :--- | :--- |
| `declare-const`, `declare-fun` | Declares a constant, or a function with arguments whose values are left open |
| `declare-sort` | Declares a type of its own, with 0 parameters |
| `define-fun` | Names a term, with or without parameters; it cannot call itself |
| `assert` | Adds a statement |
| `push`, `pop` | Opens or closes levels of assertions and declarations, one by default |
| `check-sat` | Answers `sat`, `unsat` or `unknown` |
| `get-model` | After `sat`, prints the value of each constant; functions get no entry |
| `exit` | Ends the script; the rest is not read |
| `set-logic`, `set-info`, `set-option` | Accepted and ignored, except `(set-option :global-declarations true)`, which keeps declarations after `pop` and is refused after the first declaration, definition, assertion or `push` |

`set-logic` takes one logic, any name, and does not change what a script may use.
`set-info` and `set-option` take one keyword and at most one value, any value. Any
other command with a part missing or left over stops the script, also
`(check-sat p)`, which some solvers read as a check under the assumption `p`: assert
`p` between `(push 1)` and `(pop 1)` instead.

A name can be declared when it is not built in: `let`, `!`, `Int`, `Bool`, `true`,
`false` and the operators of the integer and Boolean theories, such as `and` and
`mod`, are refused, also between bars as in `|let|`. SMT-LIB allows `|let|`, `|!|`,
`Int` and `Bool` as names of constants; Ergodis does not. One `let` cannot bind a
name twice, nor can two parameters of one `define-fun` have the same name.

The types are `Int`, `Bool` and types declared with `declare-sort`. The terms are:

- `true`, `false` and integers written with digits, such as `42`. Write a
  negative number as `(- 5)`.
- `not`, `and`, `or`, `=>`, `ite`, `=` and `distinct`.
- `<`, `<=`, `>` and `>=`, also chained, as in `(< 0 x y 10)`.
- `+`, `-` and `*`, where every factor of `*` but one is a fixed number:
  `(* 3 x)` and `(* (+ 1 2) (- x y))` work, `(* x y)` does not.
- Applications of declared functions, `let`, and annotations such as
  `(! (> x 0) :named a)`, whose labels are not supported in other formulas. A
  labelled expression cannot use a name bound by a `let` around it, or a parameter.

These are refused, with a way to write the same thing where there is one:

| Refused | Write instead |
| :--- | :--- |
| `get-value` | `get-model` after `sat`; the packages give each `sat` a `model` |
| `check-sat-assuming` | Assert the assumptions between `(push 1)` and `(pop 1)` and run `check-sat` there |
| `define-const` | `(define-fun NAME () TYPE VALUE)` |
| `reset`, `reset-assertions` | Put the assertions between `push` and `pop`, or start a new script |
| `echo`, `get-info`, `get-option`, `get-assertions`, `get-assignment`, `get-proof`, `get-unsat-core`, `get-unsat-assumptions` | Leave them out |
| `define-sort` | Write the type itself |
| `declare-datatype`, `declare-datatypes` | A type from `declare-sort`, with functions declared on it |
| `define-fun-rec`, `define-funs-rec` | Nothing for recursion; `define-fun` can use the functions declared or defined before it |
| `(xor p q)` | `(not (= p q))`, nested for more than two |
| `(abs x)` | `(ite (< x 0) (- x) x)` |
| `(div x 7)`, `(mod x 7)` | New constants `q` and `r` with `(= x (+ (* 7 q) r))`, `(<= 0 r)` and `(< r 7)`; `q` is the quotient and `r` the remainder |
| `-5`, `#x10`, `1.0` | `(- 5)`, `16`, `1` |
| `forall`, `exists` | To prove that a statement always holds, assert its opposite for new constants: `unsat` means that it follows |
| `Real`, `String`, `Array`, `BitVec`, floating point, `/`, `to_real`, `to_int`, `is_int` | Nothing; scale fractions to integers where the problem allows |

The rewrite of `div` and `mod` needs a fixed positive divisor.

## Integers beyond 64 bits

Integers beyond 64 bits can be written, and arithmetic on them is exact: no sum,
difference, product with a fixed number or model value is ever rounded, and every
`sat` and `unsat` answer is checked as for small numbers. A value whose fraction
has parts beyond 64 bits is split like any other. These limits remain:

- The search computes with integers, and with fractions whose numerator and
  denominator, below 2^1024 in magnitude, which is about 1.8 × 10^308. A check in
  which a value of a constant, a sum or a step between them passes that answers
  `unknown` with the reason `capacity`.
- The search splits a fractional value outside the range from -2^63 to 2^63 - 1
  only a few times, and only up to a size that grows with the longest number in
  the check. Linear equations around the value can give a split of any size. A
  check that needs more answers `unknown` with the reason `integer-range`, and
  the script goes on with its next command.
- A value whose fraction has parts beyond 64 bits and that its row cannot
  split is split at most a fixed number of times; the check then answers
  `unknown` with the reason `capacity`.
- `--race` does not support a check with a number beyond 10^12; it stops the
  script with the error `race-unsupported`. Python's `race=True` is the same
  option; the JavaScript package does not race.
- `--dense-out` writes no file for a model with an integer beyond 64 bits; it
  writes the other checks' files and, after the answers, stops with the error
  `dense-wide-model`.

Many linear equations over integers without bounds, such as
`(= (* 1000000007 x) (+ (* 998244353 y) 1))`, are decided from their integer
solutions. Others are not: some small equations and inequalities still answer
`unknown`, after a long run and with the reason `memory`, mostly ones with large
coefficients. Which do can depend on the order in which the constants are
declared. With `a`, `b` and `c` declared in this order,
`(= (+ (* 275144 c) (* 394680 b) (* (- 643293) a)) 4908794)` is such an equation,
and with `a` and `c` exchanged in it, it is decided in under a second. Bounds on the
constants help, if the problem has them.

The command and Python give every integer exactly. JavaScript throws
`bigint-needed` for a model integer beyond 2^53 - 1 unless the call passes
`{ bigint: true }`.

A constant of a type made with `declare-sort` has no integer value. `get-model`
prints its value as `(as @0 S)`. In the `model` of `--format json` and of the
packages the value is the number alone, such as 0: it is a label and not a quantity,
and two constants are equal exactly when their labels are.

## When a check answers `unknown`

`unknown` means that the solver stopped without deciding; it is not `unsat`. The
`reason` says why. The command gives it only with `--format json`; its text output
says `unknown` alone, as SMT-LIB does. Without a time limit, a hard check can run for
minutes or longer before it stops for another reason.

| Reason | What happened, and what to do |
| :--- | :--- |
| `timeout` | The time given with `--timeout` or `timeout=` ran out. Give more time, or none. JavaScript has no time limit and never gives this reason. |
| `memory` | The simplex tableau, or the clauses and proofs the search learned, would have passed the limit on them, or the system refused the memory for them. The limit is three quarters of [the memory available](#memory-of-a-run) when the run started, or 1 GiB where the system does not report available memory, as on macOS and in JavaScript. With `--race`, each search has half. Free memory, or narrow the problem with bounds or with smaller checks between `push` and `pop`. |
| `integer-range` | The search needed to split an integer beyond the 64-bit range, from -2^63 to 2^63 - 1, more often or further out than it does. Assert bounds within that range on the integer constants, if the problem allows them. Bounds cannot help where the statements themselves force a value out of the range, as 63 doublings from 1 do, which reach 2^63: use a smaller unit or fewer steps. |
| `capacity` | A fixed capacity of the search stopped it: the number of branches or simplex pivots, the room for learned clauses or in the simplex tableau, the size of an exact fraction, or the number of splits of a value whose parts go beyond 64 bits. Please [report the script](https://github.com/tavisrudd/ergodis/issues). |
| `not-recorded` | A check ran two searches and they stopped for different reasons. If one ran out of time, more time can help. Otherwise, please [report the script](https://github.com/tavisrudd/ergodis/issues). |

## Errors, pipes and files

A command or term that `smt` does not accept stops the script with an error that marks
it. The answers before it are kept: the command prints them, and the packages
keep them in the error's `output`.

After the first mistake no check is solved and nothing more is printed, but the
commands left are searched for more mistakes. The error lists up to five and counts
the rest; if the time limit ends the search, a last entry with the code `timeout` says
so in place of the number. It leaves out any that correcting an earlier one could remove, such
as a use of a name whose declaration failed, so the corrected script can show others.
An unknown name that is like one left open this way is listed without advice. A limit
is reported alone, and with a mistake in the text itself, such as a missing bracket,
one mistake is reported. From a pipe only the first is reported, because a program
that waits for the error has not ended its input. Several are listed for a named
file, a file redirected to standard input, `--format json`, `--dense-out` and the
packages.

The command runs each command as soon as its closing bracket arrives, and prints
and flushes each answer at once. A program can drive it over a pipe like
`z3 -in`, sending one command and reading its answer before it sends the next,
and an interrupted run keeps the answers it has printed. A mistake in the text
itself, such as a bracket that is never closed, stops the script there, after the
commands before it have run. An error gives its place as a line and column
counted from the start of the input, where a line feed, a carriage return or both
together end a line, and the excerpt it quotes ends with the last command it reports. Each answer depends only on the commands before
it, so a script gives the same answers and the same first error from a file and
through a pipe, however its text is split, with one exception: the limit on
expanding functions made with `define-fun` grows with the text received, so a script
sent through a pipe may reach it earlier than the same script read from a file (the
error [`expansion`](errors.md#expansion)).

With `--format json`, the command reads the whole script first, as the packages
do: a mistake in the text stops it before any command runs, and the JSON document
is printed once, when the script ends. With `--dense-out`, it also reads the
whole script before it runs the first command, because each dense certificate
names the script by a hash of all its text.

## Time limits

`--timeout SECONDS` on the command, and `timeout=` in Python, count from the start
of the run, and the time is shared by all checks. When the time ends, the check
that is running answers `unknown` with the reason `timeout`, and so does every later
check of the text received by then. Nothing more is solved. The declarations,
assertions, `push` and `pop` between those checks are skipped, so a mistake in one of
them is not reported. The command exits with status 0, unless another command stops
the script with an error, as `get-model` does after `unknown`.

A file is received whole, whether it is named or redirected to standard input, as in
`ergodis smt < problem.smt2`. From a pipe, the command reads ahead while it solves, up
to 16 parts of at most 64 KiB each, and the parts read when the time ends are still
answered. A long script whose rest is still to be read from the pipe then stops with
the error `timeout`, so name its file instead.

In two cases the run stops with the error `timeout` and status 1: when the time ends
before the first command runs, as with `--timeout 0`, and when not all of the text has
been read from a pipe, also when its writer is only waiting for an answer. The answers
already printed stay.

A run usually ends within about a tenth of a second of the time, or a few tenths on
scripts of 17 MB. It can end later by the time that one very large command takes to read,
and by a second or so on a script with hundreds of thousands of checks, whose answers are
still printed.

## Memory of a run

On Linux the memory available to a run is the least of three figures, read when it
starts:

- the free memory of the machine;
- the room left under the memory limit of its container or control group (cgroup v2),
  and of the groups above that one, where file cache counts as room, since the system
  gives it back;
- the room left under a limit on its address space, as `ulimit -v` sets.

A check whose formulas alone need more than the limit stops the script with the error
[`memory`](errors.md#memory). One that reaches the limit later answers `unknown`, and
the script goes on. The limit rests on estimates and does not cover the reading of the
script, so a run can still end without an answer when its memory is small for the
script. With `--race` this happens sooner, since two searches start at once. With
`--format json` the answers of earlier checks are then lost.

### Several runs at once

Each run may use three quarters of the memory that is free when it starts, and does
not know of the others. Several large checks at once, in threads, processes or
containers of one machine, can therefore use more than there is, and the system then
ends one of them; the Python package reports that as `solver-stopped`. Run fewer at
a time, or give each its own memory limit in a container or with
`systemd-run --user --scope -p MemoryMax=4G ergodis smt problem.smt2`; a run counts
only the memory its limit leaves. A `timeout` also bounds what a check can use, since its
memory grows with its work.
