# Implementation Plan: Transparent Command Capture

**Branch**: `001-command-capture` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/001-command-capture/spec.md`

## Summary

A command-line tool that runs a command, forwards its stdout and stderr unchanged, ends the way the
command ended, and records the run in SQLite. One main loop does all forwarding and signal handling.
One storage thread writes to the database through a fixed-size queue, so storage can delay a command
by at most 5 seconds. At a terminal, each stream gets its own pseudo-terminal, which keeps the
streams separate while the command still sees a terminal.

Prototypes confirmed the approach on Linux ([research.md](./research.md)). The first
release supports Linux only. macOS follows later, starting with the checks listed there.

## Technical Context

**Language/Version**: Rust 1.101 (stable), edition 2024, pinned in `rust-toolchain.toml`

**Primary Dependencies**: `libc` 0.2.192; `libsqlite3-sys` 0.41.0 with `bundled` (SQLite 3.55.0)

**Storage**: One SQLite file per user, write-ahead logging ([contracts/store.sql](./contracts/store.sql))

**Testing**: `cargo test`, with a harness that plays the user at a pseudo-terminal; no test libraries

**Target Platform**: Linux (x86_64, aarch64). macOS in a later release; until then a build for any
other system stops with a clear message

**Project Type**: Command-line tool `logrun`, single package

**Performance Goals**: Under 25 ms added to a short command; output visible within 50 ms; at most 25%
or 150 ms extra for 1 GB of output, whichever is greater (SC-003, SC-004)

**Constraints**: Under 64 MiB of memory; at most 5 s of waiting for storage per run; no heap
allocation in project code once the command has started

**Scale/Scope**: At least 100 simultaneous runs; store up to 10 GiB; up to 130 MiB of output per run

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Estimates are below and backed by measurements. |
| II. Limits | Pass | Pass, with recorded exceptions | All limits are listed in [contracts/cli.md](./contracts/cli.md) and defined in `src/limits.rs`. The main loop runs without a bound, and so does the storage thread's loop (see Complexity Tracking). |
| III. Memory at startup | Pass | Pass | The allocator stops the tool if project code allocates after the command has started. SQLite is the named exception, with a hard limit of 8 MiB. |
| IV. Assertions and errors | Pass | Pass | Storage and system failures have defined outcomes (R9). A broken invariant stops the tool. Commits keep the store usable at any point. |
| V. Small functions | Pass | Pass | Checked by Clippy settings and `tests/style.rs`. |
| VI. Own pace | Pass | Pass | One main loop and one storage thread. Handlers only queue. Writes are batched. |
| VII. System edge cases | Pass | Pass | One platform layer. Directory sync on creation, no repeated sync after a failure. |
| Technical constraints | Pass | Pass | Two direct dependencies, both allowed. `unsafe` only in `src/platform/` and the entry point in `src/main.rs`, which counts as part of that layer. |

Two exceptions are needed and recorded under Complexity Tracking. The second one was found during
implementation. Checked against constitution 1.1.0, which requires tests on every platform that a
release supports.

### Resource estimates (Principle I)

| Resource | Short command | 1 GB of output |
|----------|---------------|----------------|
| Disk writes | A few 16 KiB pages in 2 commits | 65 MiB, written twice (log, then file) |
| Disk waiting | No sync per run; two when a log of 4 to 8 MiB is merged | None, except when the log has reached 256 MiB (R7) |
| Memory | About 25 MiB at most: 8 queue, 2 last parts, 8 SQLite, the rest code and stacks (measured: 16 MiB) | The same |
| CPU | 1.4 ms in total (measured) | About the same as `cat` for forwarding, plus about 60 ms for storing |

## Project Structure

### Documentation (this feature)

```text
specs/001-command-capture/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── cli.md
│   └── store.sql
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

```text
Cargo.toml  Cargo.lock  rust-toolchain.toml  rustfmt.toml  clippy.toml
src/
├── main.rs              # Entry symbol only
├── lib.rs               # Module list
├── limits.rs            # Every limit, with compile-time checks between them
├── invocation.rs        # Arguments and usage errors
├── settings.rs          # Environment variables and their allowed ranges
├── run.rs               # Main loop; owns all state of a run
├── stream.rs            # One output stream: forwarding, first part, last part, sizes
├── queue.rs             # Fixed-size queue to the storage thread
├── recorder.rs          # Storage thread: segments, commits, checkpoints, giving up
├── store.rs             # Creating, checking, writing and pruning the store
├── store.sql            # Copy of contracts/store.sql that is built in; a test compares them
├── outcome.rs           # How the command ended, and how the tool ends
├── report.rs            # Messages on stderr
└── platform/            # The only place with unsafe code
    ├── allocator.rs     # Stops the tool on allocation after startup
    ├── command.rs       # Program lookup and posix_spawn
    ├── descriptors.rs   # Pipes, reads and writes that never block
    ├── signals.rs       # Handlers, forwarding, stopping, ending by signal
    ├── terminal.rs      # Pseudo-terminals, window size, modes, keys
    ├── wait.rs          # Waiting for events with poll
    ├── database.rs      # Thin SQLite binding
    ├── files.rs         # Creating, linking and syncing files and directories
    ├── locks.rs         # Run locks
    └── linux.rs         # Everything that differs by system; macos.rs joins it later
tests/
├── common/mod.rs        # Runs commands with and without the tool; plays the terminal user
├── forwarding.rs        # User Story 1
├── terminal.rs          # User Story 1, scenarios 6 and 7; full-screen programs
├── signals.rs           # User Story 2
├── storage_faults.rs    # User Story 3
├── store_contract.rs    # User Story 4 and store.sql
├── limits.rs            # Each limit just below, at and just above its value
├── performance.rs       # SC-002 to SC-005 and SC-009; run on request
└── style.rs             # Function and line length, assertion density, split conditions
```

**Structure Decision**: One package with a library and a small binary, so that tests can use the
database binding without `unsafe` code of their own.

## Design

### One run

1. Check arguments and settings. On a mistake: message, status 125.
2. Note which signals are ignored, install handlers, create pipes or pseudo-terminals.
3. Start the storage thread, which opens or creates the store and commits the `unfinished` record.
4. Start the command, then lock the allocator.
5. Loop until the command has exited and its output is closed. Output is held back until the record
   exists, or until storage has failed or used up its time.
6. Send the outcome to the storage thread and wait for it within the time that is left.
7. Print a warning if there is one, then end the way the command ended.

### Main loop

Each pass handles, in this order: signals, state of the command, one read of at most 64 KiB per
stream, writes to ready sinks, handing data to the queue, terminal modes and keys, timers. A stream
is read again only when its previous chunk has been forwarded and queued. This one rule gives
backpressure without further buffers. While output is flowing, up to 8 passes follow each other
without waiting for events in between, which halves the number of system calls.

### Waiting for storage

A single stopwatch runs whenever only storage holds the run up: before the first output, while the
queue is full, while the tool is about to suspend, and after the output has ended. When it reaches
the limit, recording is given up as described in R9.

### Testing failures

The Cargo feature `fault_injection` makes a chosen system or database call fail with a chosen error.
Tests build with it; release builds do not contain it.

### Where each requirement is covered

| Requirements | Designed in | Tested in |
|--------------|-------------|-----------|
| FR-001 to FR-003, FR-005, FR-010, FR-011, SC-001 | R4, R5, [cli.md](./contracts/cli.md) | `forwarding.rs` |
| FR-004, FR-006 to FR-008 | R5, R6 | `signals.rs` |
| FR-009 | R2 | `terminal.rs` |
| FR-012 to FR-015, FR-017, FR-023, SC-008 | [data-model.md](./data-model.md), [store.sql](./contracts/store.sql) | `store_contract.rs`, quickstart check 6 |
| FR-016, FR-024, FR-026, SC-009 | R11, R12, [cli.md](./contracts/cli.md) | `limits.rs`, `performance.rs` |
| FR-018 to FR-022, FR-025, SC-006, SC-007 | R7 to R10 | `storage_faults.rs` |
| SC-002 to SC-005 | R3, R4, R7 | `performance.rs` |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| Terminal design does not hold on macOS | The later macOS release needs a different `terminal.rs` | Keep system differences in `src/platform/`. Run the five [macOS checks](./research.md#macos-checks) before any macOS work |

## Complexity Tracking

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|--------------------------------------|
| The storage thread's loop has no fixed number of passes, but Principle II allows this only for the main loop | It takes data from the queue for as long as the command runs, and a command has no time limit. Each pass is bounded: at most 1 MiB, one commit and one second of waiting for data | Storage work in the main loop: a stuck disk would stop forwarding. A new thread for each batch: allocates memory after startup, against Principle III |
| Some limits are not tested just below, at and just above their value, as the quality gates ask: 1 MiB of leftover output, the 50 ms terminal check, 8 passes without waiting, 64 signals per pass, pauses of at most 1 s, 1 MiB steps when shrinking, and the space set aside in the store | They depend on when the system delivers events, so a test cannot reach the exact value reliably. Tests check their effect instead: the tool ends although output goes on, changes arrive, and the store stays within its limit | Replacing the system's clock, pipes and scheduler in tests: more test code than tool code, and it would test the replacement |
