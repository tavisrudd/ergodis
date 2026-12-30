# Check an answer of `ergodis sat` without trusting Ergodis

`ergodis sat FILE --proof PROOF` writes a proof of its answer. CakePB, a checker from another project
that is itself formally verified, reads the formula and the proof and decides whether the answer is
right. You then need to trust neither the solver nor Ergodis's own check.

```sh
printf 'p cnf 3 6\n1 2 0\n-1 -2 0\n2 3 0\n-2 -3 0\n1 3 0\n-1 -3 0\n' > odd.cnf
ergodis sat odd.cnf --proof odd.pbp
./cake_pb_cnf odd.cnf odd.pbp
```

The first command says that three variables all differ from each other, which is impossible. The
second prints `s UNSATISFIABLE`, and the third `s VERIFIED UNSAT`. The third needs the checker, which the
next section builds in the current folder.

## Get the checker

[CakePB](https://gitlab.com/MIAOresearch/software/cakepb) is published as an assembly file, which the
verified CakeML compiler made, and a small C file for input and output. On 64-bit x86 Linux, with a C
compiler:

```sh
commit=cdae38e8aebeb158dbb358de5801066645c7cc5e
curl --fail -o cakepb.tar.gz "https://gitlab.com/api/v4/projects/54762423/repository/archive.tar.gz?sha=$commit"
echo "5a30995624da4db1ba63b5bf4ccf2f93010f422b2e1b37098aa0a1812247d852  cakepb.tar.gz" | sha256sum --check
mkdir cakepb && tar -xzf cakepb.tar.gz -C cakepb --strip-components=1
cc -O2 cakepb/basis_ffi.c cakepb/cnf/cake_pb_cnf.S -o cake_pb_cnf
```

The proofs of Ergodis were tested with this version. The archive also holds a build for 64-bit ARM, which
was not tested.

## Read the result

| CakePB prints | Meaning |
| :--- | :--- |
| `s VERIFIED UNSAT` | No values satisfy the formula in the file |
| `s VERIFIED SAT` | Some values satisfy it |
| Anything else, on standard error | The proof was refused, or the formula could not be read. This says nothing about the formula |

**Read the line, not the exit status.** CakePB exits with status 0 also when it refuses a proof.

The proof does not name its formula. It does not have to: what CakePB verifies is a statement about the
formula file that you give it, whoever wrote the proof and for whatever file.

What you still trust:

- the theorem prover HOL4, in which CakePB was proved correct, and that its model of the processor
  matches yours;
- that the assembly file is what the verified compiler made. The README of CakePB links the sources and
  the proofs, for those who want to build it themselves;
- the C file, the C compiler that builds it, and the operating system;
- that the formula in the file states your problem.

`s VERIFIED SAT` confirms that values exist. The values on the `v` lines are printed by Ergodis and are not
part of what CakePB confirms.

## When the formula cannot be read

`ergodis sat` accepts any spacing that DIMACS CNF allows. CakePB needs each clause on a line
of its own, a space after the `c` of a comment, and no form feeds. When the file has another form, `ergodis sat`
prints a warning with the proof. This rewrites the file, without changing or renumbering a clause:

```sh
awk '/^[ \t\r\f]*c/ { next }
     { gsub(/[\r\f]/, " ") }
     /^[ \t]*p/ { print; next }
     { for (i = 1; i <= NF; i++) printf "%s%s", $i, ($i == 0 ? "\n" : " ") }' formula.cnf > lines.cnf
```

The proof that you have is also a proof for the new file.

CakePB reserves 4 GB for its heap and 4 GB for its stack. If a large proof needs more, give it a larger
heap, here 16 GB: `./cake_pb_cnf --CML_HEAP_SIZE=16384 formula.cnf formula.pbp`. If it "cannot allocate
the heap and stack", give both less, such as `--CML_HEAP_SIZE=1024 --CML_STACK_SIZE=1024`.

## What the file holds

The proof is text in the pseudo-Boolean format of
[VeriPB](https://gitlab.com/MIAOresearch/software/VeriPB), version 3.0, limited to the steps that CakePB
reads directly. A proof for a model lists the value of each variable. A refutation turns each parity
constraint that it uses into an equation over the integers, and adds the equations to a contradiction.
For a pigeonhole or clique formula it derives "at most one" for each choice, such as each hole, and adds
these to the clauses that compete.

A refutation can be more than ten times as large as the formula. The file is written piece by piece, and
before the answer is printed. `PROOF` must be a new file: one that exists is an
[error](errors.md#unwritable-output), and no answer is given. If writing fails, the unfinished file is
removed. If you stop the program while it writes, a part of the file stays; CakePB refuses it. `s UNKNOWN` has no proof and writes no file.
