# Security policy

Report a vulnerability privately to Tavis Rudd at <tavis@damnsimple.com>, with
`ergodis security` in the subject. Include the version, the input that triggers
the problem and what an attacker could gain. Please do not open a public issue
until a fix is available.

Fixes are made to the latest release only.

## What counts

- The independent checker in `ergodis-verify` accepting a certificate for a
  false answer.
- Memory corruption from any input.
- Files read or written outside the paths a command was given.

A crash, an excessive memory request or a long run on hostile input is a bug.
Report it in the [issue tracker](https://github.com/tavisrudd/ergodis/issues)
unless it exposes a service you know of.

If you run Ergodis on input you do not trust, limit its memory and time from
outside the process. A problem small enough to send in one request can take
exponential time to solve.
