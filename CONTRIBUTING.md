# Contributing to Ergodis

Bug reports, ideas, feature requests and hard problem instances are welcome.
Open one in the [issue tracker](https://github.com/tavisrudd/ergodis/issues).

**Pull requests are not accepted.** Ergodis is available under AGPL-3.0 and
under commercial licences, so its code has a single copyright holder. If you
have found a fix, describe the problem and your approach in an issue instead of
attaching a patch.

## Bug reports

The most useful report is one that can be replayed. Please include:

- the version (`ergodis --version`) and your operating system;
- the exact command or code, and the smallest input that shows the problem;
- what you expected and what happened, with the full error text.

A wrong answer matters more than anything else. If another tool disagrees with
Ergodis, include its name, version and answer. If a certificate was accepted
for a wrong answer, say so in the title.

## Feature requests and ideas

Describe the problem you want to solve before the feature you have in mind. A
small example input and the answer you would want back help a great deal. If a
solver such as CP-SAT, Gurobi, Z3 or HiGHS already handles it, say how well.

## Problem instances

Instances that Ergodis refuses, solves slowly or should find easy are useful,
especially from real work. Attach only data you are free to publish, since the
issue tracker is public.

## Security problems

Do not open a public issue. See [SECURITY.md](SECURITY.md).

## Using Ergodis commercially

AGPL-3.0 permits commercial use under its terms. If those terms do not suit
your product, write to Tavis Rudd at <tavis@damnsimple.com> about a commercial
licence.
