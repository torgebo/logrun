# Implementation Plan: Tests and Releases on GitHub

**Branch**: `007-github-ci-releases` | **Date**: 2026-12-30 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/007-github-ci-releases/spec.md`

## Summary

Two workflows on GitHub: `check.yml` tests every change on x86_64, on Alpine and on real ARM processors.
`release.yml` builds the four files of a release once, tests exactly these files, and publishes them if a
version tag has started it. Without a tag, it runs weekly as a rehearsal. Both only call scripts of the
project, so everything also works on a developer's computer.

Trials on the requester's computer confirmed the approach ([research.md](./research.md)). Five findings
shaped it:

1. With 4 processors, as on GitHub's machines, one test system needs 6.5 minutes for all scenarios. So
   each system gets a machine of its own (R2).
2. With fixed tools, the same commit gives the same bytes in every folder, for all four files. Everybody
   can build a release again and compare it (R4).
3. The whole test suite can run with a finished file. One test turned out to assume a slow program (R5).
4. A debug build shows no function names so far, and contains paths of the computer. Both can be solved
   with a few lines (R4, R6).
5. A proof of origin can be checked without an account if it is part of the release (R7).

The requester adds the remote and pushes. This feature supplies files and instructions, and contains no
account. What only GitHub can show, above all virtual machines with hardware support, is found out by a
rehearsal after the first push (R10).

## Technical Context

**Language/Version**: Rust 1.101 (stable), pinned in `rust-toolchain.toml`; scripts for `sh`; workflows
in the YAML format of GitHub Actions

**Primary Dependencies**: No new ones in the program. On GitHub four building blocks, all from GitHub:
`actions/checkout`, `actions/upload-artifact`, `actions/download-artifact`, `actions/attest`. From Nix,
in the version that is already pinned: `clang`, `gh`, `actionlint`, `zizmor`, `shellcheck`

**Storage**: None. Reports and files between jobs are kept by GitHub for 30 days

**Testing**: `tests/check` as the one entry for all checks; `tests/system/run`; self-tests of the
scripts with a pretended GitHub; after the first push, a rehearsal ([quickstart.md](./quickstart.md))

**Target Platform**: Linux 4.18 or newer on x86_64 and aarch64, unchanged. The workflows run on
`ubuntu-24.04` and `ubuntu-24.04-arm`

**Project Type**: Command-line tool, single package, with its build and release procedure

**Performance Goals**: Result for a change within 20 minutes (SC-001), release at most 4 hours after the
tag (SC-004)

**Constraints**: Machines with 4 processors, 16 GB of memory and 14 GB of disk space; at most 6 hours for
one job and 20 jobs at once; only one job may write; no private data and no account in any file; the
requester alone connects the project to GitHub and pushes

**Scale/Scope**: 2 workflows with about 25 jobs for a release; about 5 scripts with 500 lines; about 40
changed lines in `src/`; 13 test systems

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Before research | After design | How the design meets it |
|-----------|-----------------|--------------|-------------------------|
| I. Safety, performance, experience | Pass | Pass | Nothing is published before everything has passed. The need for time and space is estimated below. |
| II. Limits | Pass | Pass | Every job has a time limit, every file a largest size, every report a time after which it is deleted. The list of functions in a debug build has at most 64 KiB. |
| III. Memory at startup | Pass | Pass | The program is unchanged. A debug build allocates memory for the list of functions only when it is already stopping because of a fault, which the allocator allows today as well. |
| IV. Assertions and errors | Pass | Pass | Assertions stay on in both builds. The scripts stop at the first error, and "not run" is a failure. |
| V. Small functions | Pass | Pass | The rules for length and names also apply to the scripts. Workflows contain no logic, only calls. |
| VI. Own pace | Pass | Pass | No change to threads or the main loop. |
| VII. System edge cases | Pass | Pass | The tests of the platform layer run on a real ARM processor for the first time. |
| Technical constraints | Pass | Pass | No new dependency in the program. All versions that get into published files are locked. |
| Quality gates | Pass | Pass | The rule for releases is now enforced: all tests, speed and memory on each platform. For ARM, the requester has decided that emulation is enough for the system tests (FR-007), and all other tests run on real processors. |

No exceptions are needed.

### Changed requirement

FR-023 first demanded a fixed version of every component that the checks use. That is not possible for the
software on GitHub's machines and for the packages of Ubuntu and Alpine that only tests start. On 30 December
2026, the requester approved the present wording ([research.md](./research.md), R9).

### Resource estimates (Principle I)

| Resource | For each change | For a release or a rehearsal |
|----------|-----------------|------------------------------|
| Time | 5 to 10 minutes. The checks themselves take 1 minute with 4 processors (measured), the rest is setting up | About 2 hours, because of the emulated systems. Without them, about 40 minutes |
| Machines at once | 5 | Up to 20, the limit of the free plan. The others wait |
| Network | About 1 GB | About 30 GB: 13 times 1.5 GB of programs, 6.5 GB of images, emulator, compiler and packages (estimated) |
| Disk space on a machine | 3 GB | Up to 11 GB for NixOS, of 14 GB |
| Storage at GitHub | Reports, a few MB | 10 MB of files, reports of up to 100 MB |
| Cost | None, public project | None, public project |

The requester's metered line is not used for this: GitHub's machines download on their own.

## Project Structure

### Documentation (this feature)

```text
specs/007-github-ci-releases/
├── plan.md
├── spec.md
├── research.md
├── data-model.md
├── quickstart.md
├── prepare_history         # Used once: copy of the project with another address
├── contracts/
│   ├── checks.md
│   └── release.md
├── checklists/
│   └── requirements.md
└── tasks.md             # Created by /speckit-tasks
```

### Source Code (repository root)

Only files that are new or change:

```text
.github/
├── set_up                  # New: prepares a fresh machine; only runs on GitHub
└── workflows/
    ├── check.yml           # New: tests for every change
    └── release.yml         # New: build, test and publish; weekly without publishing
release/
├── verify                  # New: compares tag, version, change log, README and project
├── build                   # New: builds and packs the four files
├── unpack                  # New: takes the programs out of the files, for the system tests
├── changed                 # New: whether the weekly run is needed
├── readme_commands         # New: the commands for users, so that a job can run them
├── publish                 # New: draft, comparison, publication
├── evidence.py             # New: whether the results are complete and belong to the files
├── description.py          # New: the text of the release
└── shared.py               # New: names of the files, parts of documents, calls of `gh`
tests/
├── check                   # New: one entry for all checks
├── style.rs                # Rules for the workflows
├── common/mod.rs           # Tests a finished file if LOGRUN_TEST_PROGRAM is set
├── limits.rs               # The test that assumed a slow program
├── alpine/                 # A fixed image; also runs the tests with finished files
└── storage_faults.rs       # Functions in the message of a debug build; a stderr that nobody reads
tests/system/
├── default.nix             # The compiler for both platforms; tools for the checks
├── provide                 # New: gets one part of default.nix, for `run`, `check` and `build`
├── run                     # Disk space according to the number of machines; `--other-program`
├── runner/                 # Time limits for emulated systems; self-tests in several processes
└── self_tests/             # The new scripts, with prepared projects and a pretended GitHub
src/report.rs               # Functions after a fault, only with additional checks; a full stderr
src/platform/wait.rs        # Waiting for room in stderr, with a limit
Cargo.toml                  # Licence, profile `debug-build`, no paths of the computer
CHANGELOG.md                # New: takes over "Changes" from the README
LICENSE-MIT, LICENSE-APACHE # New
RELEASING.md                # New: instructions for maintainers
README.md                   # Download first; how ARM is tested; licence
specs/003-drop-glibc/{spec,quickstart}.md   # ARM tests now run on a real processor
```

**Structure Decision**: The program keeps its layout. `release/` holds what makes a release, `tests/`
what tests it. The workflows contain no commands of their own apart from setting up a machine.

## How the requirements are met

| Requirements | Where |
|--------------|-------|
| FR-001 to FR-006 | `check.yml`, `tests/check`, [checks.md](./contracts/checks.md) |
| FR-007 to FR-011 | Jobs `finished files`, `speed`, `system tests` in `release.yml`; R2, R3 |
| FR-012 to FR-019 | `release/verify`, `release/publish`, settings of the project; R7, R8 |
| FR-020, FR-021 | Profile `debug-build`, `src/report.rs`, checks in `release/build`; R4, R6 |
| FR-022 to FR-024 | Rights of the jobs, fixed versions, `zizmor`, `tests/style.rs`; R8, R9 |
| FR-025 to FR-027, FR-031 | Order of work below; R11, R12 |
| FR-028 to FR-030 | README, `RELEASING.md` |

## Order of work

**Part 1: on the computer. This is what the tasks cover.**

1. Licences, change log, both builds, scripts and their tests.
2. Workflows, README and instructions for maintainers.
3. `prepare_history`, tested with an invented address. Files and history are searched for private data, and
   the requester decides on each finding.
4. Checks 1 to 4 of the quickstart.

**Part 2: by the requester, whenever they want.** `RELEASING.md` describes each step:

1. Run `prepare_history` with their new address, and check the copy.
2. Enter the account in the README, add the remote, choose the settings on GitHub, and push.
3. Start the rehearsal. If something fails, it is corrected with normal commits.
4. Push the tag `v0.1.0`.

These parts of the specification can only be confirmed in part 2: SC-001, SC-003, SC-004, SC-006, and those
cases of SC-002, SC-005 and SC-007 that need a real release. Until then, they count as open, not as passed.

## Risks

| Risk | What happens then |
|------|-------------------|
| No hardware support for virtual machines on x86_64 at GitHub, now or later | GitHub does not promise it, and it only becomes known after the first push. Releases stop, because emulation is not allowed there. The files can still be tested on the requester's computer with `--program`, but the requester would have to allow that as a replacement |
| Measurements vary too much on shared machines | See R10. The requester decides, with the measured values |
| A supplier deletes an image | The run names it. The entry in `systems.json` has to be renewed |
| A fault in a building block from GitHub | Fixed versions. Only `publish` has rights, and it uses three of the four |

## Complexity Tracking

Empty, because the plan needs no exceptions.
