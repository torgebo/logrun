# Implementation Plan: Git Information in Records

**Branch**: `004-git-commit-history` | **Date**: 2026-12-28 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/004-git-commit-history/spec.md`

## Summary

Before the tool starts the command, it asks the installed Git which commit is checked out and whether there
are modified or untracked files. A helper process does this, for at most 100 ms. A rule in the kernel keeps
Git from starting any program that a repository names. The answer goes into a new table `run_git`. The flag
`--no-git` leaves all of this out for one run.

A prototype confirmed the approach ([research.md](./research.md)). It also changed two things:

1. New columns in `runs` would take 9.7 seconds in a store with a million runs, a table of its own takes
   less than 1 ms. In addition, older versions of the tool can go on using the store (R6).
2. With the rule in place, Git's answer can be wrong although its status is 0. Repositories with
   submodules or filters therefore need a second procedure (R3, R4).

## Technical Context

**Language/Version**: Rust 1.101 (stable), edition 2024, pinned in `rust-toolchain.toml`

**Primary Dependencies**: `libc` 0.2.192; `libsqlite3-sys` 0.41.0. No new ones. At run time, Git 2.18 or
newer if it is installed.

**Storage**: The existing SQLite store with one more table, layout version 1 as before
([git-information.md](./contracts/git-information.md))

**Testing**: `cargo test` on Ubuntu and Alpine, and the system tests of spec 002 with three more scenarios

**Target Platform**: Linux 4.18 or newer on x86_64 and aarch64

**Project Type**: Command-line tool, single package

**Performance Goals**: At most 1 ms more outside a repository; under 25 ms in total for a short command in
a repository with 10,000 files; the command starts at most 10 ms after the time limit (SC-003).
With `--no-git`, at most 1 ms more in any repository (SC-010)

**Constraints**: Nothing in the repository changes; no program is started except `git`; no message; every
command line that is valid today keeps its meaning; program file of at most 4 MB; under 64 MiB of memory for
the tool; no heap allocation in project code once the command has started

**Scale/Scope**: About 1,750 new lines in `src/`, with comments and without tests, of which 500 in the
platform layer (the estimate before was 750 and 250); 3 new test files; 3 new scenarios on 13 test systems

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Transparency comes before complete information. Estimates are below and measured with a prototype. |
| II. Limits | Pass | Pass | The whole lookup has a time limit. Submodules, filters, files and their paths have fixed numbers, see the contract. Submodules inside others are worked through as a list, without recursion. The arguments are gone through once. |
| III. Memory at startup | Pass | Pass | The lookup ends before the command starts. The helper uses buffers of fixed size and is a process of its own. Git gets a limit of 1 GiB. |
| IV. Assertions and errors | Pass | Pass | Everything that can go wrong with Git is an expected failure and leads to a reason in the record. A failed assertion in the helper stops the helper, so no doubtful information is recorded. Assertions check that the command and its arguments are the unchanged end of the command line. |
| V. Small functions | Pass | Pass | Checked by Clippy and `tests/style.rs`. Evaluating the answers is kept apart from running Git, so it can be tested without processes. |
| VI. Own pace | Pass | Pass | There is no further thread. The helper is a process that has ended, or been given up, before the main loop starts. The only connection is a pipe with messages of fixed size. |
| VII. System edge cases | Pass | Pass | Interrupted calls, a disk that does not answer, an ignored SIGCHLD, and signals during the lookup are covered (R5). |
| Technical constraints | Pass | Pass | No new dependency. `unsafe` only in `src/platform/`. macOS is not ruled out (see Risks). |
| Quality gates | Pass | Pass | Each requirement has a test, see below. Limits are tested below, at and above their value. Short command lines are tested exhaustively. |

No exceptions are needed.

### Resource estimates (Principle I)

For each run, measured with the finished program (release build, medians) on the developer's computer, unless
marked as estimated.

| Resource | Outside a repository | Small repository | 100,000 files |
|----------|----------------------|------------------|---------------|
| Latency before the command starts | 0.2 ms | 3 ms | 55 ms, at most 103 ms |
| Processor time | 0.1 ms (estimated) | 2 to 3 ms (estimated) | More than 80 ms, because Git uses several threads |
| Memory, for this time only | Under 1 MiB (estimated) | At most 12 MiB for Git | 24 MiB for Git |
| Disk | One more page of 16 KiB in the log, 61 bytes in the store | the same | the same |
| Network | None | None | None |

The program file has grown by 0.08 MB, from 2.92 to 3.00 MB. With `--no-git`, only the additional row in the
store is left of all this: 2.18 ms with 100,000 files and 2.16 ms outside a repository, for the whole run of
`true`.

The whole run of `true` outside a repository takes 2.47 ms instead of 2.07 ms with the version before, so
0.4 ms more, of which 0.2 ms are the lookup. With 10,000 files, it takes 10.7 ms, and directly 0.6 ms. If
Git waits forever, the command starts after 102.2 ms, at the latest after 103.0 ms (limit 100 ms, 50 runs).

## Project Structure

### Documentation (this feature)

```text
specs/004-git-commit-history/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── command-line.md
│   └── git-information.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
src/
├── git.rs                  # New: finds the repository, asks Git, evaluates the answers
├── platform/
│   ├── helper.rs           # New: helper process, running Git with limits, waiting with a deadline
│   ├── linux.rs            # Rule against new processes; end together with the parent
│   └── mod.rs              # A kind of call for injected faults
├── run.rs                  # Lookup before the signal handlers are installed. With the flag, its limit is 0
├── store.rs                # Creates `run_git` if it is missing; one more row for each run
├── store.sql               # The new table
├── settings.rs             # LOGRUN_GIT_WAIT_MS_MAX
├── invocation.rs           # The flag `--no-git`; help text for flag and setting
├── limits.rs               # New limits
└── lib.rs                  # The new module
tests/
├── git.rs                  # New: states of a repository, no side effects, time limit, signals, the flag
├── forwarding.rs           # Comparison suite in repositories and with the flag; mistakes; help
├── shared_store.rs         # New: stores of the previous version, forced end, both versions in turns
├── store_contract.rs       # Fourth table; new queries of the README
├── performance.rs          # Time inside and outside of repositories
├── helper.rs               # New: helper process and rule. A program with one thread, see below
├── limits.rs               # Setting, new limits, memory
├── signals.rs, storage_faults.rs   # Signals and failures during the lookup, which is turned off
│                           # where calls are counted or moments are measured
├── alpine/check_aarch64.sh # A run in a repository
└── common/mod.rs           # Creates repositories without the settings of the user
tests/system/
├── runner/scenarios/repositories.py   # New: C29 to C31
├── runner/scenarios/{__init__,restricted,stores}.py   # The new module; Git in C18; queries in C22
├── runner/{packages,exclusions,coverage}.py   # Git as a group; C22 on AlmaLinux 8; requirements
├── guest/find_packages.sh  # Name of the package with Git
├── guest/fingerprint.py    # New: notices any change in a repository, also of times
├── guest/start_delay.py    # New: measures in C31 when commands start while the disk stands still
├── packages/*.json, nixos.nix   # The supplier's Git for each system
├── broken/*.patch, check_detection   # Two faults that the scenarios must find
└── COVERAGE.md             # Generated again
Cargo.toml                                               # `tests/helper.rs` without the usual harness
README.md                                                # Setting, flag, columns, queries, limits
specs/001-command-capture/spec.md                        # Exception for signals in FR-012
specs/001-command-capture/contracts/{store.sql,cli.md}   # Table, setting, flag, limits
specs/001-command-capture/data-model.md                  # When the layout version changes
specs/002-linux-system-tests/{spec,data-model,tasks,contracts/scenarios}.md   # C29 to C31
```

**Structure Decision**: The layout of spec 001 stays. `git.rs` decides, and `platform/helper.rs` performs.
The contract files of spec 001 remain the only full description of store and command line, because the
tests compare the program with them.

## Design

### Command line

`Invocation::Run` holds the command as before and, in addition, whether Git information is left out. The
arguments are read as described in [research.md](./research.md) (R10). The command remains a part of the
original list of arguments, so nothing is copied or changed. `run::main` reads and checks all settings
first. If the flag was given, it then sets the time limit for the lookup to 0.

### Order at the start

```text
read arguments, settings ─ find program ─ LOOK UP ─ install signal handlers ─ connect output ─ start command
```

The lookup is before the signal handlers, so that Ctrl-C works as usual during it (R5), and as close to
the command as this allows. It is left out if the time limit is 0.

### Helper process

1. The tool creates a pipe and copies itself (`fork`). At that time it has one thread.
2. The helper sets its files, SIGCHLD and its end together with the tool. If one of these fails, for
   example because `/dev/null` does not exist, the reason is `the system does not allow it`.
3. It looks for a repository. If there is none, it answers at once.
4. It asks for the commit and sends it, then for the state and sends the complete answer.
5. The tool reads messages until the pipe is closed or the time is up. The last complete one counts.
6. If the time is up, the tool ends the helper with SIGKILL, waits up to 5 ms for its end, and goes on. The
   other half of the promised 10 ms is for everything else, such as a busy processor.

A message has a fixed size and contains only numbers and the identifier of the commit. Reasons are sent as
numbers, too, so neither names of files nor messages of Git can get into the record (FR-006).

`fork` copies only the calling thread. The usual test programs of Rust have several, so what they show
about the helper would not count for the tool. `tests/helper.rs` therefore is a program without the usual
harness (`harness = false`). It has one thread and goes through its checks one after another.

### Running Git

Each call is a further process with its output in two pipes, `/dev/null` as input, a memory limit, and the
rule against new processes, installed as the last step before `execve`. The helper reads both pipes at the
same time. It evaluates the output as it arrives and keeps only what it needs, so its size does not matter.

### Evaluating

`git.rs` turns the records of `git status` into three facts: is something certainly modified, is something
untracked, and which files are doubtful because a filter was needed. The procedure for submodules and
filters is in R4. This part works on bytes only and is tested with recorded answers, including cut-off and
unexpected ones.

### Store

`Store::open` looks for `run_git` and creates it in a transaction if it is missing. New stores contain it
from the beginning. `create_run` writes the additional row in its transaction, so a run and its Git
information exist together or not at all.

### System tests

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C29 | With the supplier's Git: a clean repository, a modified file, an untracked file, a submodule with a change, a repository of another user, a program named in `core.fsmonitor`, and a folder outside. Then without Git in `PATH`, and in a service with restricted system calls. In the repository with a modified file, also once with `--no-git` | Plain `git status` gives the expected state and starts the named program | The same commit and state as Git, or the documented reason. The program is not started, and all files of the repository are unchanged. With the flag: `off`, and the next run has Git information again |
| C30 | A store as the previous version creates it, with 1,000 runs. Then 100 runs at once, one of them killed at the start | The table `run_git` does not exist before | All earlier records are unchanged, the new ones have Git information, and the database check passes |
| C31 | The working directory is a repository on a disk that is stopped, and the store is on another one | Another program that reads a file there hangs | The command starts within the time limit plus 10 ms, the exit status is right, and the reason is the time limit |

C31 allows more time in emulation, like the existing scenarios.

### Where each requirement is covered

| Requirements | Designed in | Checked by |
|--------------|-------------|------------|
| FR-001 to FR-003, SC-001 | R1, R2, R4 | `git.rs` with the 41 states of R4 and 12 special ones, C29 |
| FR-004 | R5 | `git.rs`: a command that creates a commit |
| FR-005 | [data-model.md](./data-model.md#states) | `git.rs`, `shared_store.rs` |
| FR-006 | Messages without text | `git.rs`: searches the whole store for names, addresses and messages |
| FR-007, SC-002 | R5 | `forwarding.rs`: all scenarios again inside three repositories, and with the flag |
| FR-008, SC-003 | R2, R5, R7 | `git.rs` with a blocked file, `performance.rs`, C31 |
| FR-009, SC-004 | R5 | `git.rs`: checksums of all files, 100 commits at the same time; C29 |
| FR-010, SC-005 | R3 | `git.rs`: each setting and hook names a program; partial clone; C29 |
| FR-011 | R5 | `limits.rs`, `performance.rs` |
| FR-012, SC-007 | R6 | `store_contract.rs`, quickstart check 5 |
| FR-013, SC-006 | R6 | `shared_store.rs`, C30 |
| FR-014 | R6 | Quickstart check 4 with the real previous version, `shared_store.rs` |
| FR-015, SC-008 | R8 | C29 to C31, ten complete runs |
| FR-016, SC-009, SC-010 | R9 | `git.rs`: five states, with a `git` in `PATH` that leaves a trace when it is started; `performance.rs`; C29 |
| FR-017 | R9 | `git.rs`: environment of the command with and without the flag, a run inside a run, an invalid `LOGRUN_GIT_WAIT_MS_MAX` together with the flag |
| FR-018, FR-019, SC-011 | R10 | `invocation.rs` and `forwarding.rs`: the 15 command lines from [command-line.md](./contracts/command-line.md) |
| FR-020 | R10 | `invocation.rs`: all command lines of up to 4 arguments from 9 words, compared with the rule so far, which the test states on its own |
| FR-021, SC-012 | [command-line.md](./contracts/command-line.md#help-text) | Review, quickstart check 9 |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| Other versions of Git behave or write differently than 2.43 | Wrong or missing information | C29 with the Git of each supplier, before the rest is built on it |
| 100 ms are not enough on slower computers or for large repositories | `modified` and `untracked` are unknown more often than users expect | The commit is still recorded. The limit can be changed. Documented |
| 100 runs at once in a repository slow each other down | The same | Measured in `performance.rs`. Records stay complete in any case |
| A kernel, container or service forbids the rule | No Git information | The reason is recorded. Tested in a container (C18, with a stand-in for Git, because the container has none) and in a restricted service (C29) |
| macOS has no such rule | The feature needs another way there | The rule is behind one function of the platform layer. Until there is an equal one, for example a sandbox, the reason `the system does not allow it` applies |
| A later option is given a value, such as `--name VALUE` | "The first argument without a dash is the command" would no longer be enough | Not part of this feature. Such options would have to be one argument (`--name=VALUE`) |
| Scripts use `--no-git` with an older version | Status 125, and the command does not run | Documented. The older version refuses every unknown option |
| New programs in the images of the test systems | Other scenarios could change | Git is only added for C29 and C31, like the additional programs of other scenarios |

## Complexity Tracking

No exceptions.
