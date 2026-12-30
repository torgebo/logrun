---

description: "Task list for Tests and Releases on GitHub"
---

# Tasks: Tests and Releases on GitHub

**Input**: Design documents from `/specs/007-github-ci-releases/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md) (decisions R1 to
R13), [data-model.md](./data-model.md), [contracts/checks.md](./contracts/checks.md),
[contracts/release.md](./contracts/release.md), [quickstart.md](./quickstart.md)

**Tests**: Included, because the spec asks for them (SC-002, SC-005, SC-007, SC-008) and the constitution
requires them. They are written before the part they check and must fail first.

**Organization**: Tasks are grouped by user story. All of them are done on the computer. What only GitHub can
show is listed at the end and is not part of the tasks, because the requester connects the project and pushes.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on an unfinished task other than those named)
- **[Story]**: The user story the task belongs to
- Paths are relative to the repository root. `self_tests/` stands for `tests/system/self_tests/`

## Rules for every task

- Follow `.specify/memory/constitution.md`: functions of at most 70 lines, lines of at most 100 columns, no
  abbreviated names, units at the end of names, a limit for every wait and loop. This also applies to scripts
  and workflows.
- **GitHub is left to the requester.** No task adds a remote, pushes, creates anything on GitHub, or uses the
  login of `gh`. Tests of scripts that talk to GitHub use a pretended `gh`, and an empty folder for its
  settings (`GH_CONFIG_DIR`). No file contains an account: scripts take the project from `GITHUB_REPOSITORY`.
- No file, message or report contains private data: no email address, no path of the computer.
- A task that only writes tests is done when they fail for the expected reason. A test that passes at once has
  to prove itself: break the program or script for a moment so that it must fail.
- Any other task is done when `cargo fmt --check`, Clippy without warnings, `cargo test --features
  fault_injection` and `tests/system/run --self-test` pass, as far as it touches their files. From T008 on,
  this is `tests/check style tests tools`.
- **Never weaken a test to make it pass, and repeat nothing silently.** Only the requester approves exclusions
  and known limits. Commit only when the requester asks for it.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Files that every release contains

- [ ] T001 [P] Add `LICENSE-MIT` and `LICENSE-APACHE` (FR-026, R12). The Apache text is the unchanged official one. The copyright line of the MIT text has the year 2026 and the author's name as in the commits, without an address. Add `license = "MIT OR Apache-2.0"` to `Cargo.toml`, keep `publish = false`, and add a section "Licence" at the end of `README.md`, which also names `THIRD-PARTY-LICENSES.md`
- [ ] T002 [P] Create `CHANGELOG.md` from the section "Changes" of `README.md`, which becomes a link (FR-018, R12). One section `## 0.1.0`, because there was no release before: what the tool can do, the known limits (slow disks as in spec 005, the message for a full quota), and a part `### Stores` about stores of the unpublished earlier versions. The head of the file says what each section must contain. Check with `git grep` that no test or document points to the old section

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Finished files can be built the same way everywhere, and tested

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [ ] T003 Let the tests use a finished file (R5): in `tests/common/mod.rs`, `LOGRUN` is the file in `LOGRUN_TEST_PROGRAM` if this is set while the tests are built. Together with the feature `fault_injection`, building fails with a message, because such a file cannot simulate faults. Correct `endless_background_output_is_cut_off` in `tests/limits.rs`, which assumes that the tool records less than 64 MiB in 100 ms: the background process writes a small amount at a time instead. Proof: the whole suite passes with a finished program and a finished debug build, and fails with `/bin/true`
- [ ] T004 Add the build settings to `Cargo.toml` (R4, R6): `trim-paths` for `[profile.release]`, and the profile `debug-build`, which inherits `dev` and has `trim-paths` as well. Test first in `tests/portability.rs`: the tested file contains neither the home folder nor the project folder of the computer that built it. It applies to the release build and to finished files, not to the usual build for development
- [ ] T005 In `tests/system/default.nix`, replace `aarch64_build` by `program_build`, with `clang`, `llvm-ar` and musl's headers for both platforms, and add `check_tools` with `gh`, `actionlint`, `zizmor` and `shellcheck` (R4, R9). Use the first in `use_other_compiler` of `tests/system/run`. Proof: the aarch64 program is the same, byte for byte, as with the old attribute
- [ ] T006 Create `tests/check` with the parts `style` and `tests` from `contracts/checks.md`: several parts, all of them run even if one fails, one line for each with result and time, the names of failed tests at the end (FR-002), status 0, 1 or 2. It builds for the platform of the computer (`CARGO_BUILD_TARGET`), and prints the processor and the versions of the system and of the programs that tests start (FR-005, FR-006, FR-023). If `GITHUB_STEP_SUMMARY` is set, the summary goes there as well. Tests first in `self_tests/test_check.py`, with pretended `cargo` and `podman`: failure in the first of two parts, a failed test is named, unknown part, a tool is missing, ignored tests are counted and shown (FR-003), nothing is started twice (FR-004)

**Checkpoint**: `tests/check style tests` passes. The usual build and all existing tests work as before.

---

## Phase 3: User Story 1 - Every change is tested by itself (Priority: P1) 🎯 MVP

**Goal**: A workflow that tests every change on x86_64 with glibc and on Alpine, with the same commands as
on a computer

**Independent Test**: Checks 1 and 5 of `quickstart.md`, as far as they need no GitHub: deliberate faults in a
copy of the project are reported by the right part, with the name of the test

### Tests for User Story 1

- [ ] T007 [P] [US1] Add the rules for workflows from `contracts/checks.md` to `tests/style.rs`: every `uses:` has a commit identifier of 40 digits and the version as a comment; every job has a time limit and its rights; no `continue-on-error`, no `pull_request_target`; no `run:` with more than one command of the project. Lines of scripts and workflows have at most 100 columns, and functions in scripts at most 70 lines. Each rule is tried with a short example that breaks it. The test fails if there is no workflow at all

### Implementation for User Story 1

- [ ] T008 [US1] Add the parts `alpine` and `tools` to `tests/check`. `alpine` builds the container and runs the commands of the README in it. `tools` runs `shellcheck` on all scripts, `actionlint` and `zizmor` on the workflows, without access to the internet, and `tests/system/run --self-test`. In `tests/alpine/Containerfile`, fix the image of Alpine by its checksum (R9). Extend `self_tests/test_check.py`
- [ ] T009 [US1] Create `.github/set_up` for a fresh machine, with the parts `packages` (C compiler for musl and all programs that the README lists for tests), `nix` (fixed version and checksum of the installation script, R9) and `virtual_machines` (access to `/dev/kvm`; a message if it is missing). It refuses to run if `GITHUB_ACTIONS` is not set, because it changes the system. Tests in `self_tests/test_set_up.py` with pretended commands: a wrong checksum, no `/dev/kvm`, not on GitHub; and the list of packages is the one in the README
- [ ] T010 [US1] Create `.github/workflows/check.yml` with the jobs `style`, `tests (x86_64)`, `tests (x86_64, Alpine)` and `tools`, as in `contracts/checks.md` (FR-001, for ARM see T021): for pushes to `develop` and `master`, for pull requests, and for use by another workflow. Look up the commit identifiers of `checkout` and of the others from R9 in GitHub's public pages, without a login. `checkout` leaves no access token behind. T007 and `tests/check tools` pass
- [ ] T011 [P] [US1] Change "Develop" in `README.md`: `tests/check` first, then the single commands behind it. Say what runs on GitHub, and how to repeat a failed check on a computer (User Story 1, scenario 4)
- [ ] T012 [US1] Try deliberate faults in a copy of the project (SC-002): a compiler warning, a failing test, a test that fails only on Alpine, `htop` missing, a building block without a commit identifier. Each is reported by the right part and named in the summary. Record the results in `research.md`, "Results"

**Checkpoint**: `tests/check` passes completely. After a push, GitHub would test every change on x86_64.

---

## Phase 4: User Story 2 - Get a finished program (Priority: P1)

**Goal**: From a version tag to a release with the program for both platforms, or to no release at all

**Independent Test**: Check 2 of `quickstart.md`. With a pretended GitHub, a correct tag leads to a release
with all files, and each fault of FR-013, FR-014, FR-018 and FR-019 to none

### Tests for User Story 2

- [ ] T013 [P] [US2] Create `self_tests/test_release_verify.py` for `release/verify`, with small prepared projects and a pretended `gh`: everything fits; tag differs from `Cargo.toml` (both versions in the message); tag is not a version; no section in `CHANGELOG.md`, an empty one, one without "Stores"; README names another version, which is allowed only for trial versions; `OWNER` still in the README, or another project than the present one; release exists already; several problems at once are all named; without a tag; GitHub does not answer, which is a failure
- [ ] T014 [P] [US2] Create `self_tests/test_release_publish.py` for `release/publish`, with a pretended `gh` that keeps a list of releases and all calls: files and order as in `contracts/release.md`; without `--really`, nothing is written; a checksum differs from a test result, or a result is missing; the tag was moved; a draft from an interrupted attempt is replaced; a published release stops it; an interruption after every single step never leaves a visible incomplete release; a file changed while it was added; trial versions are marked and not the newest. The description contains the section of `CHANGELOG.md`, the tested systems, and the commands to check a file

### Implementation for User Story 2

- [ ] T015 [US2] Create `release/verify` as in `contracts/release.md` (FR-013, FR-018, R8). It needs no tools except those of a fresh machine, and builds nothing
- [ ] T016 [US2] Create `release/build` for both programs, as in `contracts/release.md` and `data-model.md` (FR-015, FR-016, FR-021, R4, R12): only from a committed state, from an export of the commit, with the tools of T005. Each `.tar.gz` has one folder with the program, both licences, `THIRD-PARTY-LICENSES.md` and `README.md`, always in the same order, with the same owner, rights and the time of the commit. `SHA256SUMS` has one line for each file. It fails for a file of more than 20 MB, for libraries, for `fault_injection`, for a path of the computer, and for another version. Tests first in `self_tests/test_release_build.py` with a pretended `cargo`, for each of these faults. Proof: two builds in different folders have the same `SHA256SUMS`
- [ ] T017 [US2] Add the part `finished` to `tests/check` (R5): compares the files with `SHA256SUMS`, unpacks the ones for this platform, and runs the whole suite and `tests/portability.rs` as a release build with them, on this system or, with `alpine` as a further argument, in the container. The summary contains the checksums of the file and of the program in it, as a file that `release/publish` can read. Extend `self_tests/test_check.py` and `contracts/checks.md`
- [ ] T018 [US2] Create `release/publish` as in `contracts/release.md` (FR-012, FR-014, FR-018, FR-019, R8). It takes the project and the rights only from the run on GitHub, and stops outside of it unless it only prints
- [ ] T019 [US2] Create `.github/workflows/release.yml` with the jobs `verify`, `build`, `check`, `finished files (x86_64)`, `finished files (x86_64, Alpine)`, `publish` and `download (x86_64)`. Started by tags `v*` and by hand. `publish` waits for all others, runs only for a tag, uses the environment `release`, and is the only job with rights to write (FR-022). It creates the proof of origin before the release and adds it as `logrun-VERSION.proof.jsonl` (FR-017, R7). Two runs for the same tag never overlap. Extend `tests/style.rs`: only `publish` may write, and it waits for every other job except `download`
- [ ] T020 [US2] Rewrite "Install" in `README.md` (FR-028): download first, with the commands of `contracts/release.md`, then the check of the origin with the oldest version of `gh` that knows it, looked up in its public list of changes; then building from the source. `OWNER` stands for the account. Test in `self_tests/test_documents.py`: the commands are those of the contract. Then run exactly these commands against the files of T016 from a local server, on this computer and in an Alpine container, also with one changed byte (SC-007)

**Checkpoint**: With a pretended GitHub, a tag leads to a complete release of two programs or to none.

---

## Phase 5: User Story 3 - Tested on real ARM processors (Priority: P2)

**Goal**: Everything that needs no virtual machine runs on ARM machines as well

**Independent Test**: The workflows start the same commands on `ubuntu-24.04-arm`. The scripts work with the
ARM program as far as emulation can show it

- [ ] T021 [US3] Add `tests (aarch64)` to `check.yml`, and `finished files (aarch64)` and `download (aarch64)` to `release.yml`, on `ubuntu-24.04-arm` with the same commands. `tests/check` fails if the program would be emulated, that is if its platform is not the one of the processor (FR-006). Test for this in `self_tests/test_check.py`
- [ ] T022 [US3] Add the part `speed` to `tests/check`: compares the checksums and runs `tests/performance.rs` with the finished program and no other work beside it. The measured values are in the summary, also if everything passes. Add `speed (x86_64)` and `speed (aarch64)` to `release.yml` (FR-014, SC-006)
- [ ] T023 [US3] Try the aarch64 program of `release/build` as far as possible on this computer: `tests/system/run --arch aarch64 --program … --native-program …` with C23, C25 and C32 on both systems, and the README commands of T020 in one of them. Look through the tests for anything that assumes x86_64, for example numbers of system calls, sizes of pages or names of folders, and correct it
- [ ] T024 [P] [US3] Update what is said about ARM (FR-029): "Tested systems" in `README.md` names, for each platform, the kind of processor and what was emulated; `specs/003-drop-glibc/spec.md` and `quickstart.md`, and the comment in `tests/alpine/check_aarch64.sh`, name the new tests instead of "a real computer"

**Checkpoint**: Both workflows contain all jobs for ARM.

---

## Phase 6: User Story 4 - The complete system tests before each release (Priority: P2)

**Goal**: All 13 systems are tested with exactly the files that are published

**Independent Test**: The command of a job works on this computer with 4 processors and at most 14 GB of new
data, and `release/publish` refuses files without complete results

- [ ] T025 [US4] In `tests/system/run`, make the disk space for running machines depend on how many run at once: 1 GB for each (R2). Tests first in `self_tests/test_run.py`: 4 and 8 processors, and `--jobs`. Measure the actual use for NixOS and for one emulated ARM system, from an empty folder and an empty Nix store if possible, with 4 processors. It has to stay below 14 GB
- [ ] T026 [US4] Create `release/changed`: says whether anything has changed since the last successful run of the release workflow (FR-008). It asks GitHub for the commit of that run. If there is none or no answer, the tests run. Tests first in `self_tests/test_release_changed.py` with a pretended `gh`
- [ ] T027 [US4] Add to `release.yml`: the weekly start with `release/changed`; the question to an ARM machine whether it offers hardware support for virtual machines, whose answer chooses the machine for both ARM systems (FR-007, R3); 13 jobs `system tests (…)` with `tests/system/run --program … --system …`, for emulated systems also `--native-program`; time limits of 60 and 240 minutes; the folder of results as a report for 30 days, for every run (FR-010). A failed system does not stop the others. Self-test: the systems in the workflow are exactly those in `tests/system/systems.json`
- [ ] T028 [US4] `release/publish` demands complete results for all 13 systems: the checksum of the program is the one in the release, every scenario has passed or is an approved exclusion (FR-009, FR-011). The description of the release names the systems, and for ARM whether they were emulated. Extend `self_tests/test_release_publish.py`: a missing system, a scenario that was not run, another checksum, an exclusion that nobody approved

**Checkpoint**: The release workflow contains everything that the constitution demands before a release.

---

## Phase 7: User Story 5 - A debug build of every release (Priority: P3)

**Goal**: A second file for each platform, which names functions and lines after a fault in the tool itself

**Independent Test**: Check 3 of `quickstart.md`

- [ ] T029 [US5] Add tests to `tests/storage_faults.rs` beside `a_failed_assertion_stops_the_tool` (FR-020, SC-008): in a build with additional checks, the first line is as before, followed by the called functions, among them `logrun::report::check_injected_assertion` with file and line; the whole text has at most 64 KiB and appears within the time limit for messages if nobody reads it; the outcome is the same as before. The test for a build without these checks: only one line. Both kinds are built in the test for the release build as well
- [ ] T030 [US5] Print the called functions in `stop` in `src/report.rs`, only with `debug_assertions`, through a buffer of fixed size with the limit `FAULT_TRACE_SIZE_BYTES_MAX` of 64 KiB in `src/limits.rs` (R6). Document it where `tests/limits.rs` demands it. The program stays as it is: compare its size before and after
- [ ] T031 [US5] Let `release/build` build all four files, and `tests/check finished` test both kinds. `release/publish` demands all four. Extend their self-tests. Proof: the suite passes with the debug build, on this computer and on Alpine; and a debugger from Nix shows function and line in it
- [ ] T032 [P] [US5] Add to `README.md` when and how to use a debug build: the name of the file, that it is slower, that it can use the same store, and what to send with a report of a fault, with a warning that commands and output may contain secrets

**Checkpoint**: All five user stories are built.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [ ] T033 Create `RELEASING.md` (FR-030, R10, R11, R13): the first push, with `prepare_history` as the first step and the warning not to push the old folder; the settings on GitHub from the end of `quickstart.md`, each with its place and reason; the rehearsal before the first tag; a release from start to end; what to do if a check fails, if a measurement varies, if an image is gone, if a release is faulty; how to renew fixed versions; how to switch the weekly run on again after 60 days without changes
- [ ] T034 Create `specs/007-github-ci-releases/prepare_history` as in `contracts/release.md` (FR-031, R11). The copy contains no old commit any more. Tests first in `self_tests/test_prepare_history.py` with a small prepared project: only the address differs, identifiers in files are replaced also where only their first digits are named, the original is unchanged, the folder exists already, the address is not one. Then try it with the actual project and an invented address (SC-009)
- [ ] T035 Search all files and the complete history for secrets and private data (FR-027, FR-024): with a tool from Nix made for this, and by hand for names, addresses, paths, and names of other projects and computers, also in `.claude/`, `.specify/`, `specs/` and `research/`. **Show each finding to the requester, who decides.** Do not write the findings into the project
- [ ] T036 [P] Check `THIRD-PARTY-LICENSES.md` against the files of `release/build`: list what the linker puts into the program, for both platforms and both kinds. The compiler is another one than before, so nothing of it may be in there that the file does not name (003/FR-016)
- [ ] T037 Run everything with the files of one final `release/build`: `tests/check`, `tests/check finished` here and on Alpine, `tests/check speed`, `tests/system/check_detection`, and the complete system tests on x86_64 with `--program`. Tell the requester before the last one, which takes about 26 minutes and the whole computer. Then `release/publish` with the actual results and a pretended GitHub: it accepts the x86_64 results and names exactly those missing that only GitHub can supply
- [ ] T038 Go through checks 1 to 4 of `quickstart.md`, and compare every requirement and success criterion with what was built. Record the results in `research.md`, "Results", with a list of what is open until the first run on GitHub (see below), and correct `plan.md` and the contracts where the work has led to something else

---

## After the tasks: by the requester

`RELEASING.md` describes these steps. They are not tasks, because they need the requester's GitHub account:

1. Create the copy with the actual address, enter the account in the README, create the public project
   (FR-025), add the remote, choose the settings, and push.
2. Start the rehearsal by hand. It answers the questions of R10.
3. Checks 5 to 7 of `quickstart.md`, then the tag `v0.1.0`, then check 8 with somebody who does not know the
   tool.

Until then, the following count as open: SC-001, SC-003, SC-004, SC-006, and those cases of SC-002, SC-005
and SC-007 that need a real release or an ARM machine.

## Dependencies & Execution Order

### Phases

```text
Setup (T001–T002) → Foundation (T003–T006) → US1 (T007–T012) → US2 (T013–T020) → US3 (T021–T024)
    → US4 (T025–T028) → US5 (T029–T032) → Polish (T033–T038)
```

- **US1** needs only the foundation. It is the first useful result.
- **US2** needs US1, because a release contains its checks. T016 also needs T001, and T015 needs T002.
- **US3** needs the workflows of US1 and US2.
- **US4** needs US2. T027 comes after T022, because both change `release.yml`.
- **US5**: T029 and T030 need only the foundation. T031 needs US2.
- **Polish** needs all stories.

### Within the phases

- Foundation: T003, T004 and T005 in any order, then T006.
- US1: T007 → T008 → T009 → T010 → T012. T011 at any time after T008.
- US2: T013 → T015, T016 → T017, T014 → T018, then T019 and T020.
- US4: T025 and T026 → T027 → T028.
- US5: T029 → T030 → T031 → T032.
- `README.md` is changed by T001, T002, T011, T020, T024 and T032, `tests/check` by T006, T008, T017, T021,
  T022 and T031, and `release.yml` by T019, T021, T022 and T027. One after the other.

### Parallel Opportunities

| Phase | At the same time |
|-------|------------------|
| Foundation | T004 and T005 beside T003 |
| US1 | T007 beside T008, T011 beside T009 |
| US2 | T013 beside T014, and T015 beside T016 |
| US3 | T024 beside T023 |
| US4 | T026 beside T025 |
| Polish | T036 beside T033 and T034 |

Runs of the system tests (T023, T025, T037) and the speed tests (T022, T037) use the whole computer. Only one
of them can run at a time.

## Parallel Example: User Story 2

```text
Task: "Prepared projects for release/verify in self_tests/test_release_verify.py"     (T013)
Task: "A pretended GitHub for release/publish in self_tests/test_release_publish.py"  (T014)
```

## Implementation Strategy

### MVP First (User Story 1)

1. Setup and foundation (T001 to T006).
2. User Story 1 (T007 to T012). **Stop and check**: from here on, the requester could already push and have
   every change tested on x86_64.

### Incremental Delivery

1. US2 completes the way to a release. **No tag may be pushed yet**: US3 and US4 are missing, which the
   constitution demands before a release.
2. US3 and US4 add jobs. After them, a release is possible.
3. US5 adds the debug builds, which the request asks for. The first release waits for them.

## Notes

- After each phase, report the results to the requester, including faults found in the tool.
- Workflows cannot run on a computer. That is why they contain as little as possible, and why the first run
  on GitHub is a rehearsal.
- Spec 005 is planned but not built. Its known limit is part of the first release (T002).
