# logrun Constitution

This project follows TigerStyle, TigerBeetle's coding guide, adapted to a Rust command-line tool for
Linux, with macOS to follow. The background is in `research/tiger-style.md`.

## Core Principles

### I. Safety, Then Performance, Then Developer Experience

- When these goals conflict, the earlier one MUST win.
- Each plan MUST estimate disk, memory and CPU use, in both bandwidth and latency, before code is
  written.
- Known defects and shortcuts MUST be fixed in the change that introduces or finds them, or be
  recorded as an exception under Governance.

**Rationale**: A fixed order settles design arguments in advance. Problems cost least to fix during
design, which is also when nothing can be measured yet, so estimates have to do the work.

### II. Put a Limit on Everything

- Every loop, queue, buffer, retry and wait MUST have a fixed upper bound. Only the main event loop
  may run without one, and the work done in each of its passes MUST be bounded.
- Recursion MUST NOT be used.
- Every limit MUST be a named constant or a validated setting, with its unit in the name. The
  documentation MUST give its value and what happens when it is reached.
- Counts and sizes MUST use explicitly sized integers such as `u32` or `u64`. Conversion to `usize`
  is allowed only for indexing, library calls and system calls, and MUST be range-checked.

**Rationale**: Everything has a limit in practice. Choosing it on purpose turns a hang or a full
disk into a known, tested outcome.

### III. Allocate Memory Only at Startup

- Project code MUST NOT allocate heap memory after startup. Startup ends when the wrapped command
  has been started.
- Buffers MUST be sized from the limits in Principle II.
- A dependency that has to allocate later MUST run under a hard memory cap set at startup, and the
  plan MUST name it.
- An automated test MUST fail if project code allocates after startup.

**Rationale**: Memory use is then known before the command runs and cannot grow with its output.

### IV. Assert Invariants, Handle Errors

- Programmer errors and operating errors MUST be kept apart. A broken invariant MUST stop the tool
  at once with a diagnostic. An expected failure, such as a full disk, a locked database, an
  interrupted call or a closed stream, MUST be handled and MUST NOT trigger an assertion.
- Project code MUST average at least two assertions per function, not counting tests. Assertions
  MUST cover arguments, return values and invariants, including states that must never occur.
- Assertions and integer overflow checks MUST stay on in release builds. `debug_assert!` MUST NOT be
  the only check of an invariant.
- Important properties MUST be asserted in at least two places, for example before data is stored
  and after it is read back. Relationships between constants MUST be asserted at compile time.
- Every error MUST be handled or passed on. Project code MUST NOT ignore a returned error silently
  or call `unwrap` on the result of an operation that can fail while running.
- The store MUST stay usable if the tool stops at any point.

**Rationale**: Continuing with corrupt state produces records nobody can trust. Stopping is only
safe because the store survives it, so the two rules belong together.

### V. Small Functions, Simple Control Flow

- A function MUST NOT exceed 70 lines, and a line MUST NOT exceed 100 columns.
- Branching MUST stay in the parent function. Helpers do the loops and calculations, and leaf
  functions MUST be free of side effects unless performing one is their purpose.
- Compound conditions and compound assertions MUST be split. Invariants MUST be stated positively.
- Names MUST NOT be abbreviated. Units and qualifiers go last, as in `latency_ms_max`.
- Comments MUST explain why. Each test MUST begin with a description of its goal and method.
- Options that affect safety, durability or limits MUST be passed to libraries explicitly, not left
  to defaults.

**Rationale**: Code that fits on one screen, with its decisions in one place, can be checked by
reading it.

### VI. Run at the Program's Own Pace

- One main loop MUST own all state of a run. Signals, output and timers MUST reach it as queued
  events, and signal handlers MUST do nothing beyond queueing.
- One helper thread MAY perform storage work, because disk and database calls can block. It MUST
  communicate with the main loop only through fixed-size queues. Any further thread requires an
  exception under Governance.
- Reads, writes and database transactions MUST be batched within the limits of Principle II.

**Rationale**: A single owner of state removes most races, and batching keeps the work per pass
bounded. The storage thread is allowed so that a stuck disk cannot stop output from being forwarded.

### VII. Handle Every Operating System Edge Case

- Interrupted calls and short reads or writes MUST be handled as normal events in bounded loops.
- The result of every system call MUST be checked. A failed `close` MUST NOT be retried.
- A failed sync to disk MUST be treated as a storage failure. It MUST NOT be retried and then
  reported as a success.
- When the tool creates a file that must survive a power failure, the parent directory MUST be
  synced as well.
- Differences between operating systems MUST be kept in one platform layer and tested on every
  supported platform.

**Rationale**: These cases are rare in development and routine in use. Some, such as a second sync
that falsely succeeds, lose data without any sign of trouble.

## Technical Constraints

- The tool MUST be written in stable Rust. The first release supports Linux, and macOS follows in a
  later one. Until then, no design decision may rule out macOS.
- Records MUST be stored in the embedded database named in the feature specification, currently
  SQLite.
- `unsafe` code MUST be confined to the platform layer. Each block MUST have a comment explaining
  why it is sound.
- The project deviates from TigerStyle in two ways:
  - **Dependencies**: TigerStyle allows none. This project accepts a database library and bindings
    to operating system calls, including the capped allocation that Principle III permits. Every
    other dependency MUST be justified in the plan, and all versions MUST be locked.
  - **Conventions**: Rust's naming and formatting conventions replace Zig's where the two differ.

## Development Workflow and Quality Gates

A change MUST NOT be merged until all of these hold:

1. The code is formatted with `rustfmt` and builds without compiler or Clippy warnings.
2. Automated checks confirm the function and line length limits.
3. All tests pass. A change to platform-specific code has been tested on the platform it affects.
4. Tests cover valid input, invalid input and the point where one becomes the other. Every limit is
   tested just below, at and just above its value.
5. Every storage and system call failure that the change handles has a test that triggers it.
6. The commit message explains why the change was made.

A release MUST NOT be made until the full test suite passes on every platform that the release
supports, and the performance and memory targets in the specification have been measured on each of
them.

## Governance

- This constitution takes precedence over other project documents, including the research notes. If
  a specification or plan conflicts with it, one of them MUST be changed before work continues.
- **Exceptions**: a deviation is allowed only if the plan's Complexity Tracking table records what
  it is, why it is needed and which simpler alternative was rejected.
- **Amendments**: an amendment MUST be approved by the project owner and made in its own commit,
  which explains the reason and lists any plans or code that have to change.
- **Versioning**: MAJOR for removing or redefining a principle in an incompatible way, MINOR for a
  new principle or section or materially expanded guidance, PATCH for clarifications.
- **Compliance**: every plan MUST check each principle by number before research starts and again
  after design. Every review of a change MUST check it against the principles it touches.

**Version**: 1.1.0 | **Ratified**: 2026-12-27 | **Last Amended**: 2026-12-27
