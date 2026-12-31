# Implementation Plan: Slow and Failing Disks

**Branch**: `005-slow-disks` | **Date**: 2026-12-29 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/005-slow-disks/spec.md`

## Summary

Whatever waits for the disk moves out of the tool. The storage thread becomes a process of its own that
shares only the queue with the tool. Merging the log, the only work that needs the disk itself, moves on
to a second program, `logrun-merge`, which hands the data over in small steps. At most one of them works
per store, and it may finish after the prompt has come back. At the end of a run, the storage process
also asks the disk once whether everything has arrived. The tool waits only briefly for the answer.

A prototype confirmed the approach ([research.md](./research.md)). With 1 MB per second, 13 of 22 runs
ended too late with the tool of today, by up to 20.9 seconds, and none of 94 with the prototype. It also
showed three things that were not expected:

1. A separate merge alone, the smaller change, is not enough. Ordinary writing gets stuck as well (R1,
   R2).
2. The storage part must not even share its memory with the tool (R1).
3. The solution covers disks that do not answer at all, a known limit until now (R9).

## Technical Context

**Language/Version**: Rust 1.101 (stable), edition 2024, pinned in `rust-toolchain.toml`

**Primary Dependencies**: `libc` 0.2.192; `libsqlite3-sys` 0.41.0. No new ones

**Storage**: The existing SQLite store, layout unchanged. Byte 0 of the lock file gets a meaning
([data-model.md](./data-model.md))

**Testing**: `cargo test` on Ubuntu and Alpine; the system tests of spec 002, with C03, C04, C05 and C28
changed

**Target Platform**: Linux 4.18 or newer on x86_64 and aarch64

**Project Type**: Command-line tool, single package

**Performance Goals**: At most 5 seconds of waiting for storage per run on any disk (SC-001); at most 1
ms more for a short command (SC-005); merging at least at two thirds of the speed of the disk (SC-003)

**Constraints**: The layout of the store and earlier versions stay valid; both processes together stay
under 64 MiB of memory; no heap allocation in project code once the command has started, in none of the
processes

**Scale/Scope**: About 700 new or changed lines in `src/` (estimated; the prototype, without tests,
checks and error handling, needed 235), half of them in the platform layer; 2 new test files; 4 changed
scenarios on 13 test systems

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Corrects a fault that is recorded as an exception in 002/plan.md. Estimates are below and measured. |
| II. Limits | Pass | Pass, with an exception | Every wait of the tool has a limit, also for the lock of the queue. The other processes have limits as well, but the kernel can hold them beyond that (Complexity Tracking). |
| III. Memory at startup | Pass | Pass | The shared memory is reserved before the start of the command. The guard against allocations is switched on in each process. The limit for SQLite applies to each process. |
| IV. Assertions and errors | Pass | Pass | The death of the storage process is an expected failure, a failed assertion in it stops the tool. The merge can be ended at any moment. |
| V. Small functions | Pass | Pass | Checked by Clippy and `tests/style.rs`. |
| VI. Own pace | **Exception needed** | Exception | The principle allows one helper thread for storage. Now it is a process, and a second one merges (Complexity Tracking). |
| VII. System edge cases | Pass | Pass | A failed sync is a storage failure and is never repeated. It is now noticed in all runs of at least 0.1 seconds. |
| Technical constraints | Pass | Pass | No new dependency. `unsafe` only in `src/platform/`. macOS is not ruled out (R10). |
| Quality gates | Pass | Pass | Each requirement has a test, see below. Limits are tested below, at and above their value. |

The exceptions need the word of the project owner. Changing Principle VI would be more honest than a
lasting exception, for example: "One helper thread **or process** MAY perform storage work, and one more
process per store MAY wait for the disk." That would be a commit of its own (Governance, Amendments).

### Resource estimates (Principle I)

Measured with the prototype on the developer's computer, unless marked as estimated.

| Resource | Short command | 1 GB of output | Slow disk, 1 MB per second |
|----------|---------------|----------------|----------------------------|
| Time | As before: 2.46 instead of 2.51 ms | 0.39 s, before 0.39 to 0.53 s, plus at most 40 ms for the check | At most 5 s more than a direct run |
| Processor | About 0.1 ms for copying the process (estimated) | As before | Hardly any |
| Memory | 16 MiB as before, plus about 1 MiB (estimated) | The same. While merging, up to 10 MiB more (estimated) | About 1 MiB for each process left behind (estimated) |
| Disk writes | As before | As before. Large merges are not repeated any more | The same |
| Disk waiting | None below 0.1 s. Otherwise one sync, usually 1.4 ms | One sync, not awaited beyond 40 ms | Not awaited beyond the limits |

## Project Structure

### Documentation (this feature)

```text
specs/005-slow-disks/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── storage-processes.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
src/
├── merge.rs                # New: the merging process: one at a time, passes, emptying, limits
├── recorder.rs             # Loop of the storage process; check at the end; starts the merge
├── store.rs                # Starts a merge instead of merging; rules for the size of the log
├── queue.rs                # Lies in shared memory; new answer `Checked`
├── run.rs                  # Phase for the check; death of the storage process; name `logrun-merge`
├── limits.rs, report.rs    # New limits, dropped limits; the new reason
└── platform/
    ├── shared.rs           # New: shared memory, robust lock and wake-up call between processes
    ├── storage_process.rs  # New: starting it apart from the tool; is the tool still there?
    ├── database.rs         # Sync of the log; writing in steps
    ├── locks.rs            # Byte 0 of the lock file
    ├── linux.rs            # `sync_file_range`
    └── allocator.rs        # The guard in each process
tests/
├── storage_process.rs      # New: what it holds open, death of either side, killed tools, unrecorded runs
├── merge.rs                # New: one at a time, forced ends, earlier versions, steps, emptying
├── storage_faults.rs       # Failed syncs in the check and in the merge
├── limits.rs               # Size of the log; new limits
└── performance.rs          # Cost with and without the check; memory of all processes
tests/system/
├── runner/scenarios/storage.py   # C03 small run, C04 and C28 without the known limit, C05 during a merge
├── broken/*.patch          # A fault that C28 must find: the tool waits for the merge
└── COVERAGE.md             # Generated again
README.md                                          # Known limits, limits, processes
specs/001-command-capture/{spec,plan,research}.md   # No sync per run, R7, R9
specs/001-command-capture/contracts/cli.md          # Known limits, limits, processes
specs/002-linux-system-tests/{spec,plan}.md, contracts/scenarios.md   # Known limit, exception, C03 to C05, C28
```

**Structure Decision**: The layout of spec 001 stays. `recorder.rs` keeps the rules for saving and
`merge.rs` gets those for merging. How a process is started, shares memory and hands over data lies in
the platform layer.

## Design

### Start of a run

```text
… ─ connect output ─ shared memory with queue ─ START STORAGE PROCESS ─ start command ─ guard on
```

The storage process is a copy of the tool from the moment when the thread is started today. The tool
still has a single thread then. It opens the store only after the command has been started, as before
(001/R9). If the command cannot be started or its output cannot be captured, the tool tells the storage
process to end before it goes on. Its first step is `block_all` of spec 008, so that it receives none of
the 62 signals, and musl does not leave 33 and 34 unblocked.

With `--record-env` (spec 006), the facts about the start contain the environment, which can have 8 MiB.
Today, one thread stores it and gives its memory back. With two processes, both have a copy, so both have
to give it back. The tests of this feature also run with the flag.

### Loop of the storage process

`recorder.rs` keeps its loop. Three things are new:

1. Waiting for work takes at most 1 second. If the tool has died in the meantime, the process saves what
   is in the queue, leaves the record unfinished and ends.
2. In a pause, or if the log is larger than 4 MiB at the end, it starts `logrun-merge` and goes on at
   once.
3. Before saving, it waits if the log is larger than 256 MiB, until the merge has caught up or the tool
   stops it.

### End of a run

1. The tool sends the outcome. The storage process completes the record and answers `Finished`.
2. If the run took at least 100 ms, the storage process takes byte 0 of the lock file, syncs the log and
   answers `Checked`, or `Failed` if the sync has failed. In that case it marks the record as incomplete.
3. The tool waits for this answer, for at most a tenth of the duration and at most 1 second.
4. The storage process deletes old runs, starts a merge if necessary, and answers `Maintained`. If step 3
   had no answer in time, the tool does not wait for this. Otherwise it does, within its 5 seconds, as
   before.
5. The tool shows a warning if there is one, and ends. It does not wait for the end of the storage
   process.

If the 5 seconds are used up at any point before `Finished`, recording is given up as before. The tool
then ends at once, whatever state the storage process is in.

### Merging process

The program looks at its own name first. As `logrun-merge`, it only merges, see
[research.md](./research.md) (R4). It opens the store like a run does, with the same checks of owner,
version and layout, but it never creates one.

### System tests

| ID | Today | New |
|----|-------|-----|
| C03 | 10 MB with a long pause, in which the tool syncs, and a disk that fails after 0.5 seconds | In addition a small run and 10 MB without a long pause. A warning is always required |
| C04 | The tool ends when the disk is back | The tool ends within its 5 seconds. The remaining process ends after the disk is back |
| C05 | Power failure during a run | In addition during a merge on a slow disk |
| C28 | Late ends are allowed | 50 runs with 1 MB per second, all of them on time. One system with 100 KB per second. The store has caught up in time, and nothing is left behind |

All other scenarios stay as they are and have to pass again, on all 13 systems.

### Order of the work

User Story 1 and 2 belong together, because the prototype has shown that neither works without the other.
The storage process comes first, since it can be tested with all existing tests. Merging follows, then
User Story 3. Each of these steps leaves a working tool.

### Where each requirement is covered

| Requirements | Designed in | Tested in |
|--------------|-------------|-----------|
| FR-001, SC-001, SC-002 | R2, R3, R9 | C04, C28 |
| FR-002, FR-006 | R2, R4 | C28; `merge.rs`: recording while a merge is held up |
| FR-003 | R3 | `storage_process.rs`: open files, folder, session, signals; C09 and C10 |
| FR-004, SC-004 | R3, R4 | `storage_process.rs`, `merge.rs`, C28 |
| FR-005, SC-003 | R4 | `merge.rs`: the log stays small; C28 |
| FR-007 | R6 | `limits.rs` |
| FR-008, SC-007 | R4 | `merge.rs`: 50 forced ends; C05 |
| FR-009 | R6 | `limits.rs`; C28 |
| FR-010, FR-011, SC-006 | R5 | `storage_faults.rs`; C03, C28 |
| FR-012 | R4 | `shared_store.rs`; C30 |
| FR-013, SC-005 | R7 | `performance.rs` |
| FR-014 | [storage-processes.md](./contracts/storage-processes.md) | `limits.rs` compares documents and constants; review |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| A central part of the tool changes, shortly after ten complete runs of the system tests | New faults in cases that have been tested so far | All tests and scenarios have to pass again. The ten complete runs are needed once more before a release |
| Errors in the lock between processes | The tool hangs or loses output | One small file with its own tests, robust lock, a limit for each wait. Tests end either side at many moments |
| A service manager reports or ends processes that are left | Messages in logs; the merge starts again with the next run | Only happens on slow disks. Documented. C09 checks a service |
| Replaced functions of SQLite's files behave differently in a later version | Faults in the merge | The version is pinned. The steps are an improvement only: without them, the merge is right but larger |
| Injected faults are counted per process | Existing tests set off faults at other places | Shared counters, or faults that name their process |
| A dying disk answers only after the limit of the check | No warning in this run | Documented as a known limit |
| Slow disks other than the limited virtual ones | Unknown behaviour, for example with many small writes | Try a memory card before a release (R10) |

## Complexity Tracking

> Exceptions according to the constitution. They need the approval of the project owner before the
> implementation.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|-------------------------------------|
| Storage work is done by a process instead of the one helper thread, and a second process per store merges (Principle VI) | A process ends only with its last thread, and the kernel does not interrupt a thread that waits for the disk. The merge would otherwise hold up the saving of the same run | One helper thread and a separate merge: 2 or 3 of 44 to 72 runs still ended late, by up to 57 seconds (R2) |
| The storage process and the merge can last longer than their limits (Principle II) | The kernel ends no process that waits for a disk, not even with SIGKILL. No program can change that | Known limit as today: then the user waits instead of a process in the background |
