# Implementation Plan: Linux Support Without glibc

**Branch**: `003-drop-glibc` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/003-drop-glibc/spec.md`

## Summary

The tool is built for Rust's musl target and linked statically, by default and with the usual `cargo`
commands. The result is one file per architecture that needs only a Linux kernel. SQLite is built into
it unchanged.

A prototype passed all tests on Ubuntu and on Alpine ([research.md](./research.md)). It showed that a
different build alone is not enough. Three faults in the tool have to be fixed, two of which also
occur with glibc today:

1. If a command is killed by a signal that the C library reserves, the tool crashes (R4).
2. Unknown system errors lose their number (R5, musl only).
3. The diagnostic of a failed assertion can be replaced by a misleading one (R6).

Some existing tests need changes, because they expect particular programs (R7) or a fast disk (R8).

## Technical Context

**Language/Version**: Rust 1.101 (stable), edition 2024, pinned in `rust-toolchain.toml`

**Primary Dependencies**: `libc` 0.2.192; `libsqlite3-sys` 0.41.0 with `bundled` (SQLite 3.55.0). No new
ones. musl 1.2.5 comes with Rust.

**Storage**: Unchanged: one SQLite file per user
([store.sql](../001-command-capture/contracts/store.sql))

**Testing**: `cargo test`, on a glibc system and in an Alpine container

**Target Platform**: Linux on x86_64 (`x86_64-unknown-linux-musl`) and aarch64
(`aarch64-unknown-linux-musl`)

**Project Type**: Command-line tool, single package

**Performance Goals**: Those of spec 001: under 25 ms added to a short command, output visible within
50 ms, at most 25% or 150 ms extra for 1 GB of output, whichever is greater

**Constraints**: No library of the system; program file of at most 4 MB; under 64 MiB of memory; no heap
allocation in project code once the command has started

**Scale/Scope**: About 100 changed lines in `src/platform/` and `src/report.rs`, changes to 8 test
files, 5 new files. The main loop, the storage thread and the store stay as they are.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Estimates are below and measured. Defects that were found on the way are fixed here (R4, R6). |
| II. Limits | Pass | Pass | No new loops, queues or waits in the tool. No limit changes. |
| III. Memory at startup | Pass | Pass | Unchanged. SQLite stays the only exception, with its limit of 8 MiB. The allocator additionally allows a thread that is already panicking to allocate, because the tool is about to stop. |
| IV. Assertions and errors | Pass | Pass | An assertion that treated a valid signal as impossible is removed. Failed assertions show their own reason again. |
| V. Small functions | Pass | Pass | Checked by Clippy and `tests/style.rs`, as before. |
| VI. Own pace | Pass | Pass | Not affected. |
| VII. System edge cases | Pass | Pass | Direct system calls are in `platform/linux.rs` only, and their results are checked. |
| Technical constraints | Pass | Pass | No new dependency. New `unsafe` code only in `src/platform/`. macOS is not ruled out (see Risks). |
| Quality gates | Pass | Pass | Every fix gets a test that fails without it. aarch64 is not released before its tests have passed on a real computer. |

No exceptions are needed.

### Resource estimates (Principle I)

Compared with the variant for glibc. All figures are measured (R9).

| Resource | Short command | 64 MiB or more of output |
|----------|---------------|--------------------------|
| Disk | Unchanged | Unchanged: same number of writes to the store |
| Memory | About 2 MiB less | About 2 MiB less: 14.4 MiB at the peak |
| CPU and latency | Unchanged: 1.4 ms added in total | 25 to 35 ms more for each 64 MiB that is stored, by default at most 65 MiB per stream |
| Program file | 2.9 to 3.1 MB instead of 2.8 MB | |

## Project Structure

### Documentation (this feature)

```text
specs/003-drop-glibc/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── build-and-test.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
.cargo/config.toml          # New: default target
rust-toolchain.toml         # Both musl targets
README.md                   # Systems, building, testing, changed behaviour
THIRD-PARTY-LICENSES.md     # New: licences of what the program file contains
src/platform/
├── linux.rs                # Signal mask and default action by direct system calls; test of names
├── signals.rs              # Masks as u64; original mask read before the first handler
├── mod.rs                  # Text for unknown errors
└── allocator.rs            # A panicking thread may allocate
src/report.rs               # Diagnostics of failed assertions on one line
tests/
├── common/mod.rs           # Names a missing program
├── portability.rs          # New: the program file needs no loader and no library
├── forwarding.rs           # Command that starts with a dash
├── signals.rs              # Copy of the shell; every signal that ends a program
├── terminal.rs             # One test per full-screen program
├── limits.rs               # Missing python3 is a failure
├── storage_faults.rs       # Fixed PATH; waits for the failure, not for a time
├── store_contract.rs       # Order of output independent of the disk
├── performance.rs          # Enough time for cleaning up on a slow disk
└── alpine/
    ├── Containerfile       # New: Alpine with everything the tests need
    └── check_aarch64.sh    # New: builds for aarch64 and starts the result in an emulator
specs/001-command-capture/  # quickstart.md: new folder of the program; cli.md: one more known limit
```

**Structure Decision**: The layout of spec 001 stays. Everything that differs by system remains in
`src/platform/`. The container files are next to the tests that they serve.

## Design

### Build

`.cargo/config.toml` sets the default target, so nobody has to remember an option. The C compiler is
found by the build itself: `musl-gcc` on glibc systems, `gcc` on Alpine. If it is missing or wrong, the
build stops (R2, R3).

### Signals

`platform/linux.rs` gets two functions that call the kernel directly: one changes the mask and returns
the previous one, the other gives a signal its default action. `signals.rs` uses them for:

- the original mask, which it reads before it installs the first handler,
- blocking everything while the storage thread starts,
- ending by the signal that ended the command.

Handlers are still installed through the C library, because none of the handled signals is reserved.

### Tests

- **Same commands everywhere**: The tests do not know which system they run on. What differs is
  described in the container file.
- **Nothing passes unchecked**: A missing program is a failure that names the program (R12).
- **Events instead of times**: A test waits for what it needs, unless spec 001 gives a time (R8).

### New tests

| Test | Fails without |
|------|---------------|
| Every signal that ends a program: outcome and record as in a direct run | R4 |
| A blocked signal 34 arrives blocked at the command | R4 |
| An unknown error shows its number (exists, fails under musl) | R5 |
| A failed assertion with values shows its own reason after startup, on one line | R6 |
| A lookup failure in the only folder of `PATH`: command not found, status 127, recorded | R7 |
| The program file needs no loader and no library | R1 |

### Where each requirement is covered

| Requirements | Designed in | Checked by |
|--------------|-------------|------------|
| FR-001, FR-002, FR-005, SC-001, SC-007 | R1, R13, [build-and-test.md](./contracts/build-and-test.md#program-file) | `portability.rs`, quickstart check 2 |
| FR-003, FR-009, SC-004 | R1, [data-model.md](./data-model.md) | `store_contract.rs`, `storage_faults.rs`, quickstart check 5 |
| FR-004 | R10 | Quickstart check 7 |
| FR-006, SC-003 | R4, R9 | All tests, `performance.rs` |
| FR-007, SC-005 | R4, R5 | `signals.rs`, unit test in `linux.rs` |
| FR-008 | R5 | Unit test in `platform/mod.rs` |
| FR-010 to FR-013, SC-002 | R2, R7, R8, R11, R12 | Quickstart checks 1 and 3 |
| FR-014, SC-006 | R2, R3 | Quickstart setup and check 6 |
| FR-015 | README | Review against [build-and-test.md](./contracts/build-and-test.md) |
| FR-016 | R14 | Review |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| An old program for glibc remains in `target/release/` | Someone uses or tests the wrong file | The README names the new folder and recommends `cargo clean` once |
| The default target is for x86_64 | On an ARM computer, the build stops until the variable is set. The same will apply on macOS. | Documented. Work on macOS has to set its own target and provide the two signal functions with the system's usual calls |
| A test that depends on time has been overlooked | A rare failure under load | Ten complete runs on each system (SC-002). Each failure is examined as in R8 |
| The full test suite has not run on aarch64 | Unknown faults there | No release for aarch64 before that (constitution) |

## Complexity Tracking

No exceptions.
