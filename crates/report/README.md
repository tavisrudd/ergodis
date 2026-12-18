# ergodis-report

Error reports for solver input: each mistake has a stable code, a message, the
place it was found and, where there is one, a way to fix it. A report is data
first. It prints as text with the marked source lines, or serializes to JSON.

This crate is part of [Ergodis](https://github.com/tavisrudd/ergodis), an exact
solver with independently checked certificates. It is released together with
the `ergodis` crate, under the same version number.

Licensed under AGPL-3.0, with commercial licences available from Tavis Rudd at
<tavis@damnsimple.com>.
