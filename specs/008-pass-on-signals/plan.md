# Implementation Plan: Pass On All Signals

**Branch**: `008-pass-on-signals` | **Date**: 2026-12-31 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/008-pass-on-signals/spec.md`

## Summary

The tool receives all 62 signals that a program can receive, instead of 15, and passes each one on unless
the command has it already. Whether that is so depends only on what the kernel says about the sender.

A prototype confirmed the approach ([research.md](./research.md)): all 62 signals reach the command
exactly once, today 11 do. Five findings shaped it:

1. The seven signals that the system raises for a program's own mistakes stay blocked and are read from a
   descriptor. A real fault then ends the tool at once, without any code of its own (R1).
2. Signals that were ignored when the tool started are lost today, for example INT after `logrun server
   &` in a script. The same descriptor solves this, too (R3). The spec now demands it.
3. CONT and WINCH need rules of their own, or the command would receive them more often than today (R7,
   R8).
4. musl does not let programs use the signals 32 to 34, and unblocks them on its own in two places (R4,
   R5).
5. A run takes 0.015 ms longer (R11).

## Technical Context

**Language/Version**: Rust 1.101 (stable), edition 2024, pinned in `rust-toolchain.toml`

**Primary Dependencies**: `libc` 0.2.192; `libsqlite3-sys` 0.41.0. No new ones

**Storage**: Unchanged

**Testing**: `cargo test` on Ubuntu and Alpine, and the system tests of spec 002 with one more scenario

**Target Platform**: Linux 4.18 or newer on x86_64 and aarch64

**Project Type**: Command-line tool, single package

**Performance Goals**: A short command takes at most 1 ms longer than before (SC-006)

**Constraints**: Handlers only queue; no heap allocation in project code once the command has started; a
fault of the tool itself ends it as before; the existing tests of signals are not changed

**Scale/Scope**: About 230 new and 100 removed lines in `src/`; about 8 new tests; 1 new scenario on 13
test systems

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Three known faults and two that planning found are fixed in this change. The cost was measured, see below. |
| II. Limits | Pass | Pass | At most 64 signals per pass, from both sources together. The time in which WINCH counts as a repetition is a named constant. |
| III. Memory at startup | Pass | Pass | Two integers replace the list of previous actions. Nothing is allocated. |
| IV. Assertions and errors | Pass | Pass | Setting a valid action cannot fail, so that is an assertion. Creating the descriptor can fail, and the command then runs without a record. |
| V. Small functions | Pass | Pass | `take_signal` is split: what an event means for the tool, whether the command has it, what happens after the end. |
| VI. Own pace | Pass | Pass | The handler only queues, as before. The second source is a queue of the kernel. No further thread or process. |
| VII. System edge cases | Pass | Pass | Everything specific to Linux and musl stays in `src/platform/`. Both architectures use the same code. |
| Technical constraints | Pass | Pass | No new dependency. `unsafe` only in `src/platform/`. macOS can offer the same with `kqueue` (R1). |
| Quality gates | Pass | Pass | Each requirement has a test, see below. The new failure is part of the fault injection. |

No exceptions are needed.

### Resource estimates (Principle I)

Measured with the finished program on the developer's computer, release build:

| Resource | Effect |
|----------|--------|
| Time of a short run | 4.41 instead of 4.39 ms (median), while other work kept the computer busy |
| Time from the arrival of a signal to passing it on | As before: one pass of the main loop |
| Memory | Less than 1 KiB, on the stack. The largest use of a short run is the same, 2.8 MiB |
| Files | One more descriptor |
| Disk, network | None |
| Program file | No noticeable change (3.0 MB) |

## Project Structure

### Documentation (this feature)

```text
specs/008-pass-on-signals/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── signals.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
src/
├── platform/
│   ├── signals.rs          # Groups of signals, both sources, sender, suspending without an event for CONT
│   ├── linux.rs            # Action of a signal, also for 32 to 34; the descriptor for blocked signals
│   ├── wait.rs             # One more descriptor
│   ├── terminal.rs         # Restores the mask without losing 32 to 34 (R4)
│   └── mod.rs              # Fault injection: creating the descriptor, invalid memory access
├── run.rs                  # Which events are passed on; both sources; the mask after the start
├── recorder.rs             # The storage thread blocks all signals
├── report.rs               # Raises the injected fault
└── limits.rs               # Time in which WINCH counts as a repetition
tests/
├── signals.rs              # New tests, see below. The existing ones stay as they are
├── terminal.rs             # Counts of keys, CONT and WINCH, also in a run inside a run
├── storage_faults.rs       # Faults of the tool itself; the descriptor cannot be created
├── limits.rs               # The new limit; compares README and contract as before
└── common/mod.rs, common/signals.pl   # Receives and sends signals straight at the kernel
tests/system/
├── runner/scenarios/sessions.py    # New: C33
├── runner/coverage.py              # Requirements of this spec
├── guest/hear_signals.py           # New: the same for the test systems, and the namespace
├── broken/*.patch                  # One fault that C33 must find; the existing one fits the new code
└── COVERAGE.md                     # Generated again
README.md, CHANGELOG.md                                      # Known limits, limit, changes
specs/001-command-capture/{spec,research}.md                 # FR-006, R6
specs/001-command-capture/contracts/cli.md                   # Known limits, limit
specs/002-linux-system-tests/{spec,plan,data-model,contracts/scenarios}.md   # C33, broken versions
specs/005-slow-disks/{plan,research}.md                      # The thread now really blocks all signals
```

**Structure Decision**: The layout of spec 001 stays. The platform layer decides how signals arrive, and
the main loop decides what happens to them. [contracts/signals.md](./contracts/signals.md) is the full
description for users, and `cli.md` of spec 001 keeps the known limits.

## Design

### Receiving

`Signals::install` notes the mask and the ignored signals, installs the handler for 55 signals or fewer,
and sets the mask to what is read from the descriptor. `Signals::next` first empties the pipe and then
the descriptor, and returns the same kind of event for both. While a handler runs, all signals are
blocked.

`Signals::restore` puts everything back for `run_unrecorded`. The list of previous actions is no longer
needed: when a program starts, each signal has either the default action or is ignored.

### Deciding

```text
take_signal(event)
├── fault of the tool ─→ stop with a message
├── CHLD, CONT ─→ follow_command      WINCH ─→ follow_window_size
├── command is running ─→ send, unless the command has it (R6 to R8)
└── command has ended ─→ take_late_signal
```

`SignalEvent::has_reached` keeps the rules that depend only on event and command. Those that depend on
the state of the run, for CONT and WINCH, are in `run.rs`.

### Suspending

`stop_by` gives the stopping signal and CONT their default action and unblocks both for this moment. The
code that sends CONT to a command that is still stopped afterwards does not change.

### Order at the start

```text
read arguments, settings ─ find program ─ look up Git ─ INSTALL (pipe, descriptor, handlers, mask)
    ─ form environment ─ connect output ─ storage thread (BLOCKS ALL) ─ start command ─ SET MASK AGAIN
```

### Tests

| File | Test | Fails today because of |
|------|------|------------------------|
| `signals.rs` | Each of the 62 signals to the tool alone, from a visible sender and from one with the number 0, 10 times: the command receives it once | All three faults |
| | The same once, with all signals ignored at the start | Lost signals (R3) |
| | Each of the 62 to `sleep`: same end as in a direct run, no process left, right record | Fault 2 |
| | Each of the 62 after the end of the command: five end the wait, none kills the tool | Fault 2 |
| | Several at once: all arrive | Fault 2 |
| `terminal.rs` | CONT after Ctrl-Z and `fg`, `bg`, and STOP to the group; WINCH after a change of the window. One run, and one inside another | Must pass before and after |
| | Closed reader: the command receives PIPE only from its own writing | Must pass before and after |
| | Ctrl-C, Ctrl-\ and Ctrl-Z, 20 times each: the command receives each once | Must pass before and after |
| | All signals ignored at the start, and the command changes the settings of the terminal: 32 to 34 still arrive | Lost signals (R4) |
| `storage_faults.rs` | Invalid memory access and failed check in the tool: it ends by SEGV and ABRT, the command receives nothing | Must pass before and after |
| | The descriptor cannot be created: the command runs without a record | There is no descriptor yet |
| `run.rs` | Unit test: WINCH 149, 150 and 151 ms after the news of a window size | There is no such rule yet |

The tests that must pass before and after protect what already works. They are proven by breaking the
program: without the rules of R2, R7 and R8, they have to fail.

All signals are sent at the same time to as many runs as there are processors, so that 10 trials for each
take a few seconds.

### System test

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C33 | Each of the 62 signals is sent to the tool alone. HUP, INT, QUIT, ABRT, TERM, TSTP, WINCH and 33 are sent from outside a PID namespace whose first process is the tool. INT and QUIT are sent to a run that has started with both ignored | In the direct run, the command receives the same signals. Seen from the namespace, the sender has the number 0 | The command receives each signal exactly once |

`check_detection` gets a version that takes a sender outside the container for the terminal, as today.
C33 has to notice it. No exclusion is needed as far as is known: the scenario uses only the kernel and
Python.

### Where each requirement is covered

| Requirements | Designed in | Checked by |
|--------------|-------------|------------|
| FR-001, FR-003, FR-005, SC-001 | R1, R4, R6 | `signals.rs`, C33 |
| FR-002, SC-003 | R2 | `signals.rs` with the sender 0, C33, quickstart check 1 |
| FR-004, SC-004 | R6 | `terminal.rs` counts the keys; existing tests in `signals.rs`, C11 |
| FR-006 | R7, R8 | `terminal.rs`, C11 |
| FR-007 | R1 | `storage_faults.rs` with injected faults |
| FR-008 | R9 | `signals.rs`; the existing tests of signals during the lookup |
| FR-009 | R3, R4 | `signals.rs`: existing tests of ignored and blocked signals, new one with all ignored; C26, C33 |
| FR-010, SC-006 | R11 | `performance.rs`, `limits.rs` (memory) |
| FR-011 to FR-013 | [signals.md](./contracts/signals.md#known-limits) | `limits.rs` compares README and `cli.md`; review |
| FR-014, SC-002, SC-005, SC-007 | R10, R12 | All of the above, one complete run of the system tests |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| A system or sandbox without `signalfd` | The run is not recorded, with a warning | All supported systems have it, and the usual rules for containers allow it. C18 would notice |
| Someone relies on killing the tool with ABRT without the command | The command now ends as well | This is what FR-001 demands. KILL still works. `CHANGELOG.md` names it |
| A future musl uses 32 to 34 for something that the tool needs | Threads could misbehave | The version is fixed with the Rust toolchain. A test sends all three on each change |
| One of the seven fault signals overtakes another signal | Rarely another order | Only if both arrive in the same pass (R1). The spec allows it |
| ARM behaves differently | Signals 32 to 34 would crash the tool | The structure for the kernel is the same there according to its sources. Not yet tried: the ARM job on GitHub runs all tests |
| Spec 005 is built before or after this | Its storage process could receive signals | It has to use the same step as the storage thread (R5). To be checked by whichever is built second |

## Complexity Tracking

No exceptions.
