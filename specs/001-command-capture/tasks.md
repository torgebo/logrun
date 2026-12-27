---

description: "Task list for Transparent Command Capture (logrun)"
---

# Tasks: Transparent Command Capture

**Input**: Design documents from `/specs/001-command-capture/`

**Prerequisites**: plan.md, spec.md, research.md (decisions R1 to R12), data-model.md, contracts/, quickstart.md

**Tests**: Included, because the constitution requires a test for every limit and every handled
failure. Story tests are written first and must fail before the code exists.

**Organization**: Tasks are grouped by user story. Stories 2, 3 and 4 extend the main loop and
storage thread from Story 1, so Story 1 comes first.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: The user story the task belongs to
- Paths are relative to the repository root

## Rules for every task

- Follow `.specify/memory/constitution.md`: functions of at most 70 lines, at least two assertions
  per function on average, no heap allocation after startup, `unsafe` only in `src/platform/` and
  `src/main.rs`.
- Take every limit from `src/limits.rs` and test it just below, at and just above its value.
- Give every system or database call that can fail a test that makes it fail, using the
  `fault_injection` feature.
- Unit tests go in the same file as the code. A task is done when `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test --features fault_injection` pass,
  except for story tests whose code is still to come.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: A package that builds, with the project rules checked automatically

- [ ] T001 Create the package: `Cargo.toml` (name `logrun`, edition 2024, `libc` =0.2.192, `libsqlite3-sys` =0.41.0 with `bundled`, feature `fault_injection`, release profile with `panic = "abort"` and `overflow-checks = true`), `Cargo.lock`, `rust-toolchain.toml` (1.101.0), `.gitignore` for `target/`, a minimal `src/main.rs`, and `src/lib.rs` plus `src/platform/mod.rs` declaring every module from plan.md, each with an empty file, so that later tasks do not have to edit the module lists
- [ ] T002 [P] Configure formatting and lints: `rustfmt.toml` (`max_width = 100`), `clippy.toml` (`too-many-lines-threshold = 70`, `debug_assert` macros disallowed), and lint levels in `Cargo.toml` that deny warnings, `unsafe_code` outside `src/platform/` and `src/main.rs`, and `unwrap` outside tests
- [ ] T003 [P] Write `tests/style.rs`, which reads `src/` and fails if a function exceeds 70 lines, a line exceeds 100 columns, `unsafe` appears outside `src/platform/` and `src/main.rs`, or non-test code averages fewer than two assertions per function

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: The building blocks that every story uses

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [ ] T004 Define every limit from `contracts/cli.md` ("Settings" and "Fixed limits") in `src/limits.rs` as named constants with units, with compile-time assertions between them: segment at most 64 KiB, queue at least two commits, largest last part of two streams plus queue plus database memory below 64 MiB
- [ ] T005 Implement `src/platform/mod.rs` and `src/platform/linux.rs`: a clear build error on systems other than Linux, one place for everything that differs by system, conversion of system errors to a small error type, and the `fault_injection` hook that makes the nth call of a chosen kind fail with a chosen error, absent from builds without the feature
- [ ] T006 [P] Implement `src/platform/allocator.rs`: a global allocator that forwards to the system allocator until it is locked and afterwards stops the tool with a diagnostic, except while the tool is already stopping because of a failed assertion; test both states
- [ ] T007 [P] Implement `src/platform/descriptors.rs` (R4, R5): pipes that close on exec, reads and writes that handle interruption and partial transfers in bounded loops, the write rule (full pipe capacity if the pipe is empty, otherwise `PIPE_BUF`), and reserving descriptors 0 to 2 if they were closed on entry
- [ ] T008 [P] Implement `src/platform/wait.rs`: wait with `poll` on a fixed-size set of descriptors with a timeout, reporting readable, writable and closed-by-reader
- [ ] T009 [P] Implement the base of `src/platform/signals.rs` (R6): remember which signals were ignored on entry and leave them ignored, install handlers for CHLD, WINCH and PIPE that only write signal number and sender to a pipe, and block signals in the storage thread
- [ ] T010 [P] Implement `src/platform/database.rs` (R1, R7): a thin SQLite binding with open, prepare, bind, step, busy and progress callbacks, checkpoint and close, the 8 MiB hard memory limit, and result codes grouped into busy, full, damaged, unreadable and other
- [ ] T011 [P] Implement `src/invocation.rs`: parse the usage from `contracts/cli.md`, where only the first argument can be `--help`, `--version` or `--`, any other first argument starting with `-` is an error, and everything from the command name onward stays untouched
- [ ] T012 [P] Implement `src/settings.rs`: read the six `LOGRUN_` variables with the ranges given in `contracts/cli.md`, including "0, or at least 2 × (first + last part) + 64" for the store size, and find the default store path; reject values that are not whole decimal numbers, out of range, or relative paths
- [ ] T013 [P] Implement `src/report.rs`: one-line messages on stderr starting with `logrun: `, without heap allocation, plus the diagnostic for failed assertions
- [ ] T014 [P] Implement the basics of `src/platform/terminal.rs`: create a pseudo-terminal, get and set its window size, and read and set terminal modes, so that both the tool and the test harness can use them
- [ ] T015 Implement `src/queue.rs`: a fixed 8 MiB queue between the main loop and the storage thread, with at most 4,096 entries, and a second queue with a single entry for the stop request; the main loop never blocks on it and is told about free space through a pipe (depends on T004, T007)
- [ ] T016 Implement creating and opening in `src/store.rs` (R7, R8): hold the layout from `contracts/store.sql` as a constant, build it under a temporary name with mode 0600 in a directory with mode 0700, sync, `link` to the final name, sync the directory, use the existing store if another run was first, and refuse a store whose `application_id` or `user_version` is unknown without writing to it (depends on T004, T010)
- [ ] T017 Build the test harness in `tests/common/mod.rs`: run a command directly and through `logrun` and compare bytes per stream and outcome, use a temporary store per test, read records through `logrun::platform::database`, and play a user at a pseudo-terminal who can press keys, resize the window and check terminal modes, without `unsafe` code of its own (depends on T010, T014)

**Checkpoint**: All building blocks have passing unit tests

---

## Phase 3: User Story 1 - Record a command without changing it (Priority: P1) 🎯 MVP

**Goal**: `logrun <command>` forwards output unchanged, returns the same exit code, looks the same at
a terminal, and stores one record per run

**Independent Test**: `cargo test --features fault_injection --test forwarding --test terminal`, and
quickstart checks 1 and 2

### Tests for User Story 1 ⚠️

> **Write these first and make sure they fail**

- [ ] T018 [P] [US1] Write `tests/forwarding.rs`: a table of scenarios run with and without the tool, covering acceptance scenarios 1 to 5, exit codes 0, 1, 3, 125 to 127 and 255, empty output, output without a final newline, streams closed on entry, inherited descriptors, a nested `logrun`, a script without `#!`, statuses 125, 126 and 127 from the tool itself, and nothing of the tool's own on stdout
- [ ] T019 [P] [US1] Write `tests/terminal.rs`: acceptance scenarios 6 and 7, window size and a size change during the run, unaltered bytes in the record, and full-screen programs that must quit on one key press (`less`, `less` reading a pipe, `more`, `man`, `vi`, `nano`, `htop`, `top`, `git log`), reporting clearly any program that is not installed
- [ ] T020 [P] [US1] Write the record tests in `tests/store_contract.rs`: the layout in `src/store.rs` equals `contracts/store.sql`, all fields of `runs`, `run_arguments` and `run_output` are correct after exited and not-started runs, unusual bytes in arguments are stored exactly, and the record exists before the first output is forwarded
- [ ] T021 [P] [US1] Write `tests/limits.rs` for the settings ranges, the first part of a stream (one byte below, at and above it, with `LOGRUN_TAIL_SIZE_MIB_MAX=0` so that the test stays valid after Story 4), the 64 KiB segment, and the 8,192 segments with exact timing, after which a slow trickle must still be saved within one second

### Implementation for User Story 1

- [ ] T022 [P] [US1] Implement `src/platform/command.rs` (R5): look up the program through `PATH` as a shell does, start it with `posix_spawn` with the original signal mask and ignored signals, fall back to `/bin/sh` for files of unknown format, tell "not found" (127) from "cannot be executed" (126), and collect how it ended with `waitpid`
- [ ] T023 [P] [US1] Implement `src/outcome.rs`: turn a wait status or start error into `exited` with "`exit_code` 0 to 255", `killed` with "`signal_number`, `signal_name`" or `not_started` with "`exit_code` 126 or 127, `start_error`", and into the exit status of the tool
- [ ] T024 [P] [US1] Implement `src/stream.rs`: one output stream that holds a single chunk of at most 64 KiB, is read again only when that chunk is both forwarded and queued, counts everything it sees, passes on only the first part for storing, and calculates the gap (until T050, everything after the first part)
- [ ] T025 [US1] Add writing records to `src/store.rs`: insert a run with its arguments, insert segments, and finish a run, following `CHECK (recording IN ('unfinished', 'complete', 'cut', 'incomplete'))`, `CHECK (outcome IN ('exited', 'killed', 'not_started'))`, `CHECK (length(bytes) BETWEEN 1 AND 65536)` and "stored as text if they are valid UTF-8 without zero bytes, and as a BLOB otherwise"; set `cut` if a stream has a gap, and assert "size = stored bytes + gap" before finishing (depends on T023, T024)
- [ ] T026 [US1] Implement `src/recorder.rs`: the storage thread that opens the store, commits the `unfinished` record, groups output arriving within 10 ms into segments, collects output into 64 KiB segments after 8,192 of them while still saving the unfinished one at every commit, commits "after 1 MiB or 250 ms, whichever comes first", runs checkpoints when idle above 4 MiB or at once above 256 MiB, and finishes the record; a locked store is retried for at most `LOGRUN_STORAGE_WAIT_MS_MAX` (depends on T015, T016, T025)
- [ ] T027 [US1] Implement the main loop in `src/run.rs` for pipes, in the order given in plan.md ("Main loop"): hold output back until the record exists, forward both streams, send data to the queue, notice the end of the command, and wait for the record to be finished; if storage reports a failure, keep forwarding and warn at the end (depends on T022, T024, T026)
- [ ] T028 [US1] Write the entry point in `src/main.rs` with `#![no_main]`, following the seven steps of "One run" in plan.md, including locking the allocator once the command has started (depends on T006, T011, T012, T027)
- [ ] T029 [US1] Give the command its terminals in `src/platform/terminal.rs` (R2, step 1), building on T014: one per stream that is a terminal, output processing off, user's modes and window size copied, size changes followed and the command told about them, and end of output recognised (depends on T007, T009)
- [ ] T030 [US1] Add copying of terminal modes to `src/platform/terminal.rs` (R2, step 2): when the command changes the modes of its terminal, apply them to the real one, check once more after the command exits, and never do this from the background
- [ ] T031 [US1] Add key passing to `src/platform/terminal.rs` (R2, step 3): while the stderr terminal is in raw mode and the tool is in the foreground, pass keystrokes from the real terminal to it
- [ ] T032 [US1] Use terminals in `src/run.rs`: choose terminal or pipe separately for each stream, and handle modes, keys and size changes in each pass, with a 50 ms timer only while a stream is a terminal (depends on T027, T029, T030, T031)

**Checkpoint**: Quickstart checks 1 and 2 pass. The tool is usable for everyday commands (MVP).

---

## Phase 4: User Story 2 - Interrupted and killed commands behave as usual (Priority: P2)

**Goal**: Interrupting, stopping, killing and closing pipelines work as without the tool, and the
record names the signal

**Independent Test**: `cargo test --features fault_injection --test signals`, and quickstart check 3

### Tests for User Story 2 ⚠️

- [ ] T033 [P] [US2] Write `tests/signals.rs` with acceptance scenarios 1 to 5, plus: each of HUP, INT, QUIT, TERM, USR1, USR2 and ALRM sent by another process, signals ignored on entry (as with `nohup`), a command that handles a signal and exits normally, no crash dump from the tool, a signal that arrives before the command starts, and a background process that keeps the output open with and without `LOGRUN_OUTPUT_WAIT_MS_MAX`

### Implementation for User Story 2

- [ ] T034 [US2] Extend `src/platform/signals.rs` with handlers for HUP, INT, QUIT, TERM, USR1, USR2, ALRM, TSTP and CONT, and with the rule from R6 that decides whether the command already received a signal from the terminal
- [ ] T035 [US2] Pass signals on in `src/run.rs`: queue those that arrive before the command starts, send them only while the command has not been collected, and after it has ended let a termination signal end the wait for remaining output (depends on T034)
- [ ] T036 [US2] Add ending by signal to `src/platform/signals.rs` and use it in `src/main.rs`: turn off core dumps for the tool, restore the default action, unblock and raise the signal (depends on T034)
- [ ] T037 [US2] Handle a closed reader in `src/stream.rs` and `src/run.rs`: when a sink reports that its reader is gone, close the command's side at once, so that its next write fails as in a direct run, and keep the other stream going
- [ ] T038 [US2] Handle stopping and resuming in `src/run.rs` and `src/recorder.rs`: when the command stops, finish the open transaction within `LOGRUN_STORAGE_WAIT_MS_MAX`, forward what is left, stop the tool with the same signal, and on resume continue the command and apply terminal modes again (depends on T035)
- [ ] T039 [US2] Apply `LOGRUN_OUTPUT_WAIT_MS_MAX` in `src/run.rs`: once the command has exited, stop forwarding when that time is up

**Checkpoint**: Quickstart check 3 passes, and Story 1 tests still pass

---

## Phase 5: User Story 3 - Storage trouble never breaks the command (Priority: P2)

**Goal**: Whatever happens to the store, the command keeps its output, timing and result, and many
runs can record at once

**Independent Test**: `cargo test --features fault_injection --test storage_faults`, and quickstart
checks 4 and 5

### Tests for User Story 3 ⚠️

- [ ] T040 [P] [US3] Write `tests/storage_faults.rs` with acceptance scenarios 1 to 5, plus: a damaged store, a store from a newer version or another program left byte-for-byte unchanged, a failed sync, a store that becomes unavailable halfway, file and directory modes, exactly one warning per run in the wording of `contracts/cli.md`, at most 5 seconds of extra time in every case, suspending while the store is locked, a run whose output cannot be captured, and a failed assertion that stops the tool with a diagnostic while the store stays usable
- [ ] T041 [P] [US3] Add tests to `tests/limits.rs` for the queue (8 MiB and 4,096 entries), the storage wait setting, the 10 attempts to mark a run incomplete, and the store size limit including the write-ahead log, with runs in progress that must survive and unfinished runs of dead tools that must not

### Implementation for User Story 3

- [ ] T042 [US3] Add the storage stopwatch to `src/run.rs` as described in plan.md ("Waiting for storage"): it runs before the first output, while the queue is full, while the tool is about to suspend and after the output has ended, and replaces the simple limit from T026
- [ ] T043 [US3] Implement giving up in `src/recorder.rs` and `src/run.rs` (R9): when the stopwatch runs out, the main loop sends the stop request through its queue; the storage thread notices it in the busy and progress callbacks, drops queued data, and makes at most 10 attempts, with pauses doubling from 1 second, to mark the run `incomplete`; it does the same if storage fails, and the main loop never waits for it again (depends on T042)
- [ ] T044 [US3] Complete failure handling in `src/store.rs` and `src/report.rs`: map every result group from T010 to a reason in plain words, treat a failed sync as final, and print the warning after the command's last output (depends on T043)
- [ ] T045 [US3] Run the command without a record when its output cannot be captured, in `src/main.rs` and `src/platform/command.rs` (R9): warn, restore signals and descriptors, and replace the tool with the command
- [ ] T046 [P] [US3] Implement `src/platform/locks.rs` (R10): lock one byte of a separate lock file at the position of the run ID, and test whether the byte of another run is locked
- [ ] T047 [US3] Implement the store limit in `src/store.rs` and `src/recorder.rs` (R11, data-model.md "Deleting"): take the run lock inside the transaction that creates the record, before it is committed; after finishing a run, merge the log and cut it back to 4 MiB, compare database file plus log with the limit, and delete the oldest finished runs "output, then arguments, then the run", one per transaction, then shrink the file in 1 MiB steps, all within the time left on the stopwatch (depends on T042, T046)

**Checkpoint**: Quickstart checks 4 and 5 pass, and earlier tests still pass

---

## Phase 6: User Story 4 - Look up what happened (Priority: P3)

**Goal**: A failed run and its output can be found with a standard client and the documentation,
including the end of very long output

**Independent Test**: `cargo test --features fault_injection --test store_contract`, and quickstart
check 6

### Tests for User Story 4 ⚠️

- [ ] T048 [P] [US4] Add acceptance scenarios 1 to 3 to `tests/store_contract.rs`, running both queries as printed in `quickstart.md` and changing only the command name and run number: failed runs of one command in the last day, byte-exact extraction of one stream, and a cut run with its beginning, end, gap and full size
- [ ] T049 [P] [US4] Add tests to `tests/limits.rs` for the last part of a stream: a length of first plus last part (no gap, `complete`), one byte more (a gap of one byte, `cut`), both parts set to 0, and output that arrives in single bytes

### Implementation for User Story 4

- [ ] T050 [US4] Keep the last part in `src/stream.rs`: use the ring that serves as read buffer, so that no extra copying is needed, and reduce the gap calculated in T024 by what it covers
- [ ] T051 [US4] Save the last part in `src/recorder.rs` and `src/store.rs`: replace changed 64 KiB blocks once per second, trim to the exact last part at the end, and make sure that "a gap is always one range: after the first part (64 MiB) and before the last part (1 MiB)" (depends on T050)
- [ ] T052 [P] [US4] Write `README.md`: installing, usage, settings, exit statuses, looking up runs with the two queries from quickstart.md, deleting runs by hand, all limits and what happens when they are reached, known limits, and a note that arguments and output may contain secrets

**Checkpoint**: Quickstart check 6 passes, and all stories work together

---

## Phase 7: Polish & Cross-Cutting Concerns

**Purpose**: Confirm the success criteria and prepare the first release for Linux

- [ ] T053 [P] Write `tests/performance.rs`, ignored by default, which measures SC-002 (100 runs at once, 20 rounds), SC-003 (50 ms), SC-004 (25 ms for a short command; 25% or 150 ms for 1 GB), SC-005 (64 MiB of memory for 10 GB) and SC-009 (1 GiB limit, 5 GiB recorded)
- [ ] T054 Extend the comparison table in `tests/forwarding.rs` to at least 30 scenarios that together cover exit codes, signals, pipelines, terminal output, binary output and stdin (SC-001)
- [ ] T055 [P] Add the 50 kill trials of SC-007 to `tests/storage_faults.rs`, with the kill at a different moment each time
- [ ] T056 Run `tests/performance.rs` in a release build and record the results next to the prototype figures in `specs/001-command-capture/research.md`; fix any target that is missed (depends on T053)
- [ ] T057 [P] Check that a release build of `Cargo.toml` contains no fault injection, and that the package builds for `aarch64-unknown-linux-gnu`
- [ ] T058 Compare `contracts/cli.md`, `README.md` and `src/limits.rs`: every limit must have the same value and the same described effect in all three
- [ ] T059 Work through all six checks in `specs/001-command-capture/quickstart.md` by hand, and have someone who has not used the tool try check 6 with only `README.md`, in under 2 minutes (SC-008)
- [ ] T060 Review `src/` against every principle in `.specify/memory/constitution.md` and fix what does not comply

---

## Dependencies & Execution Order

### Phase Dependencies

```text
Setup ─► Foundational ─► US1 ─┬─► US2 ─┐
                              ├─► US3 ─┼─► Polish
                              └─► US4 ─┘
```

- **Setup**: T001 first, then T002 and T003.
- **Foundational**: T004 and T005 first. T015 to T017 need the tasks named in them. Blocks all stories.
- **User Story 1**: Needs Foundational only.
- **User Stories 2, 3 and 4**: Need Story 1, not each other. Each has its own tests.
- **Polish**: Needs all stories.

### Files shared between stories

Stories 2, 3 and 4 can be worked on at the same time, but these files are changed by more than one:

| File | Stories |
|------|---------|
| `src/run.rs` | 1, 2, 3 |
| `src/recorder.rs` | 1, 2, 3, 4 |
| `src/store.rs` | 1, 3, 4 |
| `src/stream.rs` | 1, 2, 4 |
| `tests/limits.rs` | 1, 3, 4 |

One person working alone should take them in order: 1, 2, 3, 4.

### Within Each User Story

- Tests first, and they must fail.
- Then tasks in ID order, except where marked [P].
- The story is complete when its tests, all earlier tests and its quickstart checks pass.

---

## Parallel Opportunities

- **Setup**: T002 and T003 after T001.
- **Foundational**: T006 to T014, nine tasks in separate files, after T004 and T005.
- **Story 1**: tests T018 to T021; then T022, T023 and T024; and the terminal tasks T029 to T031 alongside T025 to T028.
- **Story 3**: T040 and T041; T046 alongside T042 to T044.
- **Story 4**: T048 and T049; T052 at any time after Story 3's limits are final.
- **Polish**: T053, T055 and T057.

### Parallel Example: User Story 1

```bash
# Tests, all in different files:
Task: "Write tests/forwarding.rs"
Task: "Write tests/terminal.rs"
Task: "Write the record tests in tests/store_contract.rs"
Task: "Write tests/limits.rs"

# Then these three modules:
Task: "Implement src/platform/command.rs"
Task: "Implement src/outcome.rs"
Task: "Implement src/stream.rs"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Setup and Foundational.
2. Complete Story 1 up to T028 and try it with pipes and files.
3. Add the terminal tasks T029 to T032.
4. **Stop and check**: quickstart checks 1 and 2.

The MVP is fine for trying out. It does not yet pass on signals sent by other programs, end by the
same signal, keep to the 5-second total, limit the size of the store, or keep the end of long output.

### Incremental Delivery

1. Story 1: everyday commands
2. Story 2: safe in scripts and under service managers
3. Story 3: safe in parallel builds and unattended use
4. Story 4: easy to look things up
5. Polish: first release for Linux

### Later

macOS support is a separate feature. It starts with the five checks in `research.md` ("macOS checks").
