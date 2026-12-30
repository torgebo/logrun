# Implementation Plan: Environment Variables in Records

**Branch**: `006-record-environment` | **Date**: 2026-12-30 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/006-record-environment/spec.md`

## Summary

With the flag `--record-env`, the tool turns the variables that it passes on to the command into a JSON
object and stores it as one value, in the column `variables` of a new table `run_environment`. The value
is prepared before the command starts and written in the transaction that creates the run. Without the
flag, nothing is read or written.

A prototype confirmed the approach ([research.md](./research.md)). Three findings shaped it:

1. A column in `runs` would take 1.3 seconds in a store with a million runs, a table of its own takes 2 ms
   (R1).
2. JSON cannot hold bytes that are not valid text. In that rare case, the value is a BLOB with the unchanged
   bytes (R3).
3. The memory that SQLite may use is not enough for the largest environments, so it is raised by the size of
   the value while the record is created (R4).

## Technical Context

**Language/Version**: Rust 1.101 (stable), edition 2024, pinned in `rust-toolchain.toml`

**Primary Dependencies**: `libc` 0.2.192; `libsqlite3-sys` 0.41.0. No new ones

**Storage**: The existing SQLite store with one more table, layout version 1 as before
([environment.md](./contracts/environment.md))

**Testing**: `cargo test` on Ubuntu and Alpine, and the system tests of spec 002 with one more scenario

**Target Platform**: Linux 4.18 or newer on x86_64 and aarch64

**Project Type**: Command-line tool, single package

**Performance Goals**: At most 1 ms more with the flag and an environment of up to 64 KiB, and at most 1 ms
more without the flag than before (SC-004)

**Constraints**: Without the flag, no variable gets into the store; every command line that is valid
today keeps its meaning; earlier versions can go on using the store; under 64 MiB of memory; no heap
allocation in project code once the command has started

**Scale/Scope**: About 250 new lines in `src/`, with comments and without tests; 1 new test file; 1 new
scenario and 2 extended ones on 13 test systems

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Secrets are stored only on request, and the help says so. Estimates are below and measured with a prototype. |
| II. Limits | Pass | Pass | The value has at most 8 MiB and 1,000,000 variables. The list is gone through once to find the size and once to write, without recursion. |
| III. Memory at startup | Pass | Pass | The value is prepared before the command starts, with its exact size. SQLite always has a hard limit: 8 MiB, and while the record is created, 8 MiB plus the size of the value, which is known at startup. |
| IV. Assertions and errors | Pass | Pass | Finding the size and writing use the same code, and an assertion compares the results. Too large an environment is an expected failure with a warning, not a fault. |
| V. Small functions | Pass | Pass | Checked by Clippy and `tests/style.rs`. Forming the value needs no system calls, so it is tested with lists of entries. |
| VI. Own pace | Pass | Pass | No further thread or process. The value is handed to the storage thread with the other facts about the start of a run. |
| VII. System edge cases | Pass | Pass | Entries that only system calls can pass on are covered: without `=`, empty, repeated, not valid text. |
| Technical constraints | Pass | Pass | No new dependency. `unsafe` only in `src/platform/`. macOS has the same list of variables. |
| Quality gates | Pass | Pass | Each requirement has a test, see below. Limits are tested below, at and above their value. |

No exceptions are needed.

### Resource estimates (Principle I)

Measured with the prototype on the developer's computer (release build, medians), for a whole run of `true`:

| Resource | Without the flag | 5 KB, as usual | 64 KiB | Largest |
|----------|------------------|----------------|--------|---------|
| Additional time | Not measurable, 0.1 ms at most | 0.1 ms | 0.5 ms | 29 ms (3.6 MB) |
| Memory of the tool | 3.1 MiB as before | The same | About 0.2 MiB more (estimated) | 21.9 MiB instead of 8.8 MiB (5.6 MiB) |
| Disk, for each run | Nothing | About 6 KB | About 70 KB | Up to 8 MiB |
| Network | None | None | None | None |

The program file grows by 0.01 MB, from 3.00 to 3.01 MB.

## Project Structure

### Documentation (this feature)

```text
specs/006-record-environment/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── command-line.md
│   └── environment.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
src/
├── environment.rs          # New: turns the list of variables into the value
├── platform/
│   ├── command.rs          # The list that the command receives, for reading
│   └── database.rs         # More memory while one large value is stored
├── invocation.rs           # The flag `--record-env`; help text
├── run.rs                  # Prepares the value if the flag was given
├── recorder.rs             # Gives the value back once the record exists
├── store.rs                # Creates missing tables; one more row
├── store.sql               # The new table
├── report.rs               # Message for too large an environment
├── limits.rs               # New limits, and their relation to the memory of the tool
└── lib.rs                  # The new module
tests/
├── environment.rs          # New: exactness, unusual entries, nothing without the flag, removal
├── forwarding.rs           # Comparison suite with the flag; mistakes; help
├── shared_store.rs         # Stores of both earlier versions
├── store_contract.rs       # Fifth table; new queries of the README
├── storage_faults.rs       # Disk full while the environment is stored
├── limits.rs               # New limits, memory with the largest environment
├── performance.rs          # Time with and without the flag
└── common/mod.rs           # Starts the tool with any list of entries; creates both earlier layouts
tests/system/
├── runner/scenarios/restricted.py     # New: C32
├── runner/scenarios/{stores,repositories}.py   # New part of C22; the flag in C30
├── runner/{records,coverage,exclusions}.py     # Reads environments; requirements; C22 on AlmaLinux 8
├── guest/unusual_environment.py       # New: starts the tool with entries that no shell can pass on
├── broken/*.patch, check_detection    # One fault that C32 must find
└── COVERAGE.md             # Generated again
README.md                                                # Flag, note on secrets, queries, removal, limits
specs/001-command-capture/spec.md                        # "Not recorded" becomes "only on request"
specs/001-command-capture/contracts/{store.sql,cli.md}   # Table, flag, limits
specs/002-linux-system-tests/{spec,contracts/scenarios}.md   # C32, and what is new in C22 and C30
specs/004-git-commit-history/contracts/command-line.md   # Points to the new help text
```

**Structure Decision**: The layout of spec 001 stays. `environment.rs` only forms the value. Reading the
list needs `unsafe` and therefore lies in the platform layer, next to the function that passes the same
list on to the command. The contract files of spec 001 remain the only full description of store and
command line.

## Design

### Command line

`parse` skips the flags at the beginning and notes which of them occur. The rest is read as before.
`Invocation::Run` gets a second field, whether the environment is recorded. The command remains a part of
the original list of arguments.

### Forming the value

One function goes through the entries and passes the parts of the JSON object on to a function that it is
given. It is used twice: first to add up the size and to notice bytes that are not text, then to write
into memory of exactly that size. If the object is not possible or too large, the entries are copied as
they are. If those are too large as well, the result is an error that the storage thread reports as a
storage failure.

The value has its own type with the two forms, so that text and BLOB cannot be confused on the way to the
store.

### Order at the start

```text
read arguments, settings ─ find program ─ look up Git ─ install signal handlers ─ FORM VALUE
    ─ connect output ─ start command ─ storage thread: create run, arguments, Git information, ENVIRONMENT
```

Nothing is formed if there will be no record because the output cannot be captured.

### Store

`Store::open` counts the two tables that were added later. If one is missing, it runs the end of the
layout, which creates only what does not exist. `create_run` writes the additional row in its
transaction. The memory limit of SQLite is raised just before and lowered again just after that, also if
it fails.

### System tests

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C32 | A command prints its environment, started with `--record-env`: as usual, with unusual entries, and with bytes that are not text. Then with both flags, and without the flag | The output contains the unusual entries | The record holds exactly what was printed. With both flags also `off` for Git. Without the flag, a marked value is in none of the files of the store |
| C22, new part | The queries of the README and the removal, with the supplier's client | Its version is 3.37 or newer | The results that the README describes |
| C30 | As before, with the flag for every second of the 100 runs | The store has none of the later tables before | In addition: 50 runs with an environment |

**Exclusion**, approved by the requester on 30 December 2026: The new part of C22 does not run on AlmaLinux 8,
whose client 3.26 cannot open the store. The other three parts are excluded there for the same reason.

### Where each requirement is covered

| Requirements | Designed in | Checked by |
|--------------|-------------|------------|
| FR-001, FR-002, SC-001 | R3, R5 | `environment.rs` with at least 15 environments, C32 |
| FR-003, FR-005 | R1, [data-model.md](./data-model.md#states) | `store_contract.rs` and unit tests, both also with an empty environment |
| FR-004, FR-020, SC-005 | R4 | `limits.rs` with the largest environment, `storage_faults.rs` |
| FR-006 | R5 | `environment.rs`: a command that cannot be started; the record is read before the command ends |
| FR-007, SC-002 | R1, R7 | `environment.rs`: searches all files of the store for a marked value, C32 |
| FR-008, FR-012, SC-003 | R6 | `forwarding.rs` with the flag; `environment.rs`: a run inside a run |
| FR-009 | Messages without variables | `environment.rs`: looks for the marked value in messages, also after failures |
| FR-010 | [command-line.md](./contracts/command-line.md#help-text) | `invocation.rs` compares help and contract; review |
| FR-011 | R7 | `store_contract.rs` with the statements of the README, C22 |
| FR-013, FR-014, SC-006 | R6 | `invocation.rs` and `forwarding.rs`: the 23 command lines of the contract |
| FR-015 | R6 | `invocation.rs`: all command lines of up to 4 arguments from 10 words, compared with the rule so far |
| FR-016, FR-018 | R1 | `shared_store.rs`; quickstart check 5 with the real earlier versions |
| FR-017, SC-007 | R2 | `shared_store.rs` with stores of both earlier versions, C30 |
| FR-019, SC-008 | [environment.md](./contracts/environment.md#queries-for-the-readme) | `store_contract.rs` and C22 with at least 10 cases |
| FR-021, SC-009 | R8 | C22, C30, C32, one complete run |
| SC-004 | R5 | `performance.rs` |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| Users record secrets without thinking of it, for example through an alias | Passwords in a file that is copied or passed on | The flag has to be given, help and README name the risk beside it, the README shows the removal |
| Someone passes on a store after a plain `DELETE` | Old values can still be found in the file | The README says so, and shows `VACUUM` (R7) |
| A client without the functions for JSON | Queries fail, the value can still be read | All clients of the test systems have them. C22 notices a change |
| A kernel that accepts larger environments | The run is not recorded, with a warning | The limit is one constant |
| Spec 005 is built before or after this | Its storage process would hold a second copy of the value | The tool gives its copy back when that process has started. To be checked by whichever is built second |

## Complexity Tracking

No exceptions.
