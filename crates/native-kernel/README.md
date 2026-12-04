# Native kernel

Validated virtual vector programs compiled to guarded x86-64 kernels on Linux.
A `Program` borrows its steps and assertions; `Program::footprint` gives
conservative code, planner and scratch reservations. On other hosts
`Supported::detect` returns `None`.

The x86-64 encoder is internal to this crate. It returns checked instruction
bytes; it neither maps executable memory nor executes instructions.

GNU `as` and `objdump` are mandatory for the non-ignored encoder reference
test. Outside the pinned shell, `ERGODIS_SKIP_NATIVE_ENCODER_REFERENCE=1`
visibly skips only that test. Workspace validation must not set this opt-out.

Code page owners enforce a consuming writable-to-executable transition.
Executable owners expose no mutable byte view. Scratch is a separate owner
with no sealing method; its writable interior lies between inaccessible guard
pages. Mapping constructors require the detected `Supported` capability token.
`compile` debits setup and each definition and assertion, checks the emitted
extent against `Program::footprint`, and returns one owning `Kernel`. `scan`
processes whole cohorts of `Scan::BLOCKS` Gray blocks without allocating; its
masks keep increasing physical block and lane order.

The crate root denies unsafe code. Only the memory module allows it; every
unsafe block, including the isolated test fault probe, is in `src/memory.rs`.
