# Implementation Plan: Linux System Tests

**Branch**: `002-linux-system-tests` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/002-linux-system-tests/spec.md`

## Summary

One command, `tests/system/run`, starts 11 Linux systems as virtual machines and runs 28 corner cases in
them with the program file that users get. Nix provides the emulator, the systems' images and the test
runner in fixed versions. The runner itself runs with the developer's rights, because Nix builds cannot
use the hardware support for virtual machines on this computer
([research.md](./research.md), R1).

Planning has found a fault in the tool: if the disk with the store hangs or is very slow, the tool
cannot end before the disk has finished the save in progress, although spec 001 allows 5 seconds (R9).
The requester has decided to keep this as a documented known limit. The complete runs have found a second
fault: some systems do not tell the tool that the disk has failed. It is a known limit as well until
spec 005 is implemented (R17).

A prototype has tried the design on real virtual machines with Alpine 3.25 and with AlmaLinux 8 and its
old kernel 4.18, including a hanging disk, write errors and a power failure. The tool worked on both
([Trial](./research.md#trial)).

## Technical Context

**Language/Version**: Python 3 from Nix for the runner and the scenarios; Nix 2.36 for the environment;
POSIX shell for the start script. The tool stays Rust 1.101.

**Primary Dependencies**: From the package collection of NixOS 26.11, for the tests only: QEMU
(emulator), nbdkit (disk with faults), OpenSSH (commands), xorriso (setup data). No Python packages.
The tool gets no new dependency.

**Storage**: Results as JSON and text files in `target/system-tests/`. The format of the store does not
change.

**Testing**: `tests/system/run`; its own checks with `--self-test`; `tests/style.rs` for the coding
rules

**Target Platform**: Tests run on Linux with hardware support for virtual machines. Tested systems: 11
on x86_64 and 2 on aarch64 ([list](./spec.md#requirements-mandatory))

**Project Type**: Command-line tool with a separate test runner

**Performance Goals**: Complete x86_64 run in 60 minutes, basic scenario on all systems in 5, one
scenario in 3, emulated aarch64 run in 2 hours

**Constraints**: No administrator rights; no internet access in scenarios; nothing written outside
`target/system-tests/` and the Nix store; 16 GB of memory and 30 GB of disk space

**Scale/Scope**: 27 scenarios × 11 systems = 297 tests on x86_64, 28 scenarios on 2 systems on aarch64.
About 5,400 lines of Python and shell, 1,600 lines of self-tests and 170 lines of Nix

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | **Pass with an exception** | Estimates are below. The fault from R9 stays as a known limit, recorded under Complexity Tracking. |
| II. Limits | Pass | Pass | Every wait, number of machines and size of a record has a limit with a name ([data-model.md](./data-model.md#limits)). |
| III. Memory at startup | Pass | Pass | Applies to the tool, which does not change. |
| IV. Assertions and errors | Pass | Pass | The runner checks each result. A scenario without evidence fails. Nothing is repeated silently. |
| V. Small functions | Pass | Pass | `tests/style.rs` also checks the Python files for 70 lines and 100 columns. Each scenario starts with its goal and method. |
| VI. Own pace | Pass | Pass | The tool does not change. The rejected option B of R9 would have needed a change to this principle. |
| VII. System edge cases | Pass | Pass | This feature tests them: hanging disk, write errors, power failure. |
| Technical constraints | Pass | Pass | The tool stays Rust with two dependencies. The programs from Nix are used by the tests only and have fixed versions. |
| Quality gates | Pass | Pass | The tests of a release now include `tests/system/run`. Each correction of the tool also gets a test in `cargo test` if it can be shown there. |

### Resource estimates (Principle I)

| Resource | Amount | Known from |
|----------|--------|------------|
| Network | 7 GB once, 1.1 GB more for aarch64 | Mostly measured (R14) |
| Disk | 15 GB, of which 3 GB only during a run. 5 GB more for aarch64 | Measured (R14) |
| Memory | 12 GB with 8 machines | Chosen, and enough |
| Processor | All cores, 23 to 27 minutes for a complete run. 61 minutes for aarch64 in emulation | Measured |

## Project Structure

### Documentation (this feature)

```text
specs/002-linux-system-tests/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── images.tsv           # Addresses and checksums of the images
├── quickstart.md
├── contracts/
│   ├── command.md
│   └── scenarios.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
tests/
├── style.rs                     # Also checks the Python files
└── system/
    ├── run                      # Start script: checks, build, Nix, runner
    ├── check_detection          # Tests the broken versions
    ├── update_packages          # Creates lists of packages again
    ├── default.nix              # Environment of the runner, images, packages
    ├── nixpkgs.nix              # Version and checksum of the package collection
    ├── systems.json             # The test systems
    ├── nixos.nix                # Configuration of the NixOS test system
    ├── packages/*.json          # Supplier's packages with checksums, one file per system
    ├── runner/
    │   ├── __main__.py          # Options, order, parallel machines
    │   ├── limits.py            # All limits
    │   ├── places.py            # Folders and programs
    │   ├── process.py           # Helpers for processes and sockets
    │   ├── pool.py              # Jobs at the same time
    │   ├── worker.py            # One scenario on one system, in its own process group
    │   ├── running.py           # Folder of a run in progress, which others leave alone
    │   ├── systems.py           # Reads and checks systems.json
    │   ├── downloads.py         # Images and packages, with progress bar
    │   ├── machine.py           # Start, stop, power failure, control channel
    │   ├── disk.py              # Store disk with faults
    │   ├── remote.py            # Commands over SSH
    │   ├── console.py           # Serial console and messages
    │   ├── prepare.py           # Prepared images
    │   ├── packages.py          # Installs packages without a network
    │   ├── package_lists.py     # Creates the lists, for update_packages
    │   ├── terminal.py          # Terminal that a scenario types in
    │   ├── records.py           # Reads a copy of the store
    │   ├── compare.py           # Direct run and run with the tool
    │   ├── results.py           # Status, summary, JSON
    │   ├── coverage.py          # Overview of requirements
    │   ├── exclusions.py        # Listed exclusions with reasons
    │   └── scenarios/
    │       ├── basic.py         # C25
    │       ├── storage.py       # C01 to C07, C28
    │       ├── sessions.py      # C08 to C10, C14, C26, C33
    │       ├── interactive.py   # C11 to C13
    │       ├── restricted.py    # C15 to C21, C27
    │       └── stores.py        # C22 to C24
    ├── guest/                   # Run in the test system: facts, outcome of a command, signals
    ├── self_tests/test_*.py     # Tests of the runner, one file per module
    ├── broken/*.patch           # Nine faults for SC-003
    └── COVERAGE.md              # Created by the runner
README.md                        # Tested systems, use of the system tests, known limit (R9)
specs/001-command-capture/
└── contracts/cli.md             # Known limit on hanging and very slow disks (R9)
```

**Structure Decision**: Everything is in `tests/system/`, so `cargo test` does not see it and works
without Nix (FR-008). `src/` changes only if a scenario finds a fault (FR-018).

## Design

### Course of a run

1. `run` checks the computer (FR-019). It downloads nothing before that.
2. It builds the program file or takes the given one, and determines its checksum.
3. Nix provides the runner and its programs. The runner downloads missing images and packages with a
   progress bar (FR-022).
4. The runner prepares images that are new (R6).
5. Scenarios run on as many machines at once as memory and processor allow. C25 comes first, then the
   longest ones. C31 measures milliseconds and comes last, on so few machines that each has its processors
   for itself.
6. Each scenario gets a new machine, copies the program file into it, compares the checksum, and does
   its work.
7. The runner writes the result, deletes the machine, and at the end prints the summary.

Every process that the runner starts belongs to one group for each machine. The group is ended after
each scenario, at the time limit and on Ctrl-C (SC-008).

### Direct run and run with the tool

`compare.py` runs the same command twice on the same system, directly and through the tool, and compares
both streams byte by byte and the status. Scenarios describe only the command and what else is expected.
This implements "as in a direct run" in one place (FR-015).

### Reading the store

The runner copies the store out of the test system and reads it with the SQLite of its own Python. So
the test system needs no database client, and the check does not depend on the tool.

### Order of work

| Step | Contents | Reason |
|------|----------|--------|
| 1 | Runner, C25, AlmaLinux 8 and Alpine 3.25 | The two most different systems first. Their images are already downloaded |
| 2 | The other nine systems, checks before the start, results, overview | Completes User Story 1 |
| 3 | C01 to C07 and C28 | User Story 2 |
| 4 | C08 to C23, C26, C27 | User Story 3 |
| 5 | aarch64, C24 | User Story 4 |
| 6 | Broken versions, ten complete runs, README | Success criteria |

### Where each requirement is covered

| Requirements | Designed in | Checked by |
|--------------|-------------|------------|
| FR-001, FR-005 to FR-007, SC-007 | [command.md](./contracts/command.md), R3 | Self-test, quickstart 1 and 7 |
| FR-002 | R6 | On a system: a file from one scenario is missing in the next |
| FR-003, FR-008, SC-008 | R1, [command.md](./contracts/command.md#places) | Quickstart 3 and 5 |
| FR-004 | R2, R5, R7, R11 | Checksums; each machine checks that it reaches no address |
| FR-022 | R5, [command.md](./contracts/command.md#downloads) | Quickstart 1: interrupt a download and start it again |
| FR-019, SC-009 | R2, [command.md](./contracts/command.md#checks-before-the-start) | Self-test, quickstart 2 |
| FR-009 to FR-011, FR-020 | R4, R5, [data-model.md](./data-model.md) | C25, quickstart 1 and 6 |
| FR-012, FR-013, SC-005 | R13 | Quickstart 8 |
| FR-014, FR-015, FR-017, SC-001 | [scenarios.md](./contracts/scenarios.md), R8, R12 | Quickstart 5 |
| FR-016, SC-006 | R16 | Self-test |
| FR-018 | R9, Complexity Tracking | Review of each failure |
| FR-021 | README | Self-test compares the README with `systems.json` |
| SC-002 | Fixed versions, no silent repetition | Ten complete runs |
| SC-003 | R15 | Quickstart 4 |
| SC-004 | R6, R14 | Quickstart 1 and 5 |

## Risks

| Risk | Effect | Response |
|------|--------|----------|
| Nine systems had not been tried when this was planned, and NixOS has no ready image | Some may need their own setup | Did not happen: all 11 use the same setup, and Nix builds the image of NixOS |
| A complete run takes longer than 60 minutes | SC-004 is missed | Did not happen: 23 to 27 minutes (R14). Saved states (R6) are not needed |
| Real disks and old systems show more faults in the tool | More work than planned | FR-018. Each one is reported with a proposal and not hidden by a weaker scenario |
| Suppliers delete old images or packages | A fresh computer cannot download them | The message names the image. Updating is one entry with a new checksum |
| Packages cannot be listed with fixed versions on some system | C11, C12, C18 or C22 cannot run there | Listed exclusion that the requester approves |
| Ubuntu 22.04 is no longer maintained from mid-2027 | The list of systems is out of date | Changed deliberately, as the specification says |

## Complexity Tracking

> Exceptions according to the constitution

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|-------------------------------------|
| A fault of the tool that planning has found is not corrected at once (Principle I): on a hanging or very slow disk, it ends only when the save in progress is finished (R9) | Decided by the requester on 27 December 2026 (FR-018). Output, warning and status are right, only the end comes late. It becomes a documented known limit that C04 and C28 check | There is no small correction: the kernel does not let a program end while one of its threads is in such a write. A separate storage process would change the central parts of the tool and Principle VI |
| A second fault is not corrected at once (Principles I and VII): if the disk fails during a run, some systems do not tell the tool, and there is no warning (R17) | Decided by the requester on 29 December 2026 (FR-018). It is a documented known limit until spec 005 is implemented. C03 checks the warning for runs with a long pause | A sync at the end of each run would report the failure, but on a slow disk it would hold the tool up without a limit, which is the first fault above |
