---

description: "Task list for Environment Variables in Records"
---

# Tasks: Environment Variables in Records

**Input**: Design documents from `/specs/006-record-environment/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md) (decisions R1
to R8), [data-model.md](./data-model.md), [contracts/environment.md](./contracts/environment.md),
[contracts/command-line.md](./contracts/command-line.md), [quickstart.md](./quickstart.md)

**Tests**: Included, because the spec asks for them (FR-021, SC-001 to SC-009) and the constitution
requires them. They are written before the part they check and must fail first.

**Organization**: Tasks are grouped by user story. The flag and its warning in the help text come in the
same task, so that there is never a version that stores secrets without saying so.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on an unfinished task other than those
  named)
- **[Story]**: The user story the task belongs to
- Paths are relative to the repository root. `runner/` stands for `tests/system/runner/`

## Rules for every task

- Follow `.specify/memory/constitution.md`: functions of at most 70 lines, lines of at most 100 columns,
  no abbreviated names, units at the end of names, a limit for every wait and loop, no recursion, no
  compound conditions in `src/`, on average two assertions per function, `unsafe` only in
  `src/platform/`. Each test begins with its goal and method.
- A task that only writes tests is done when they fail for the expected reason, which is that the part they
  check does not exist yet. Until then, all other tests pass. A test that passes at once has to prove
  itself: change the program for a moment so that it must fail.
- Any other task that changes Rust files is done when `cargo fmt --check`, Clippy without warnings and
  `cargo test --features fault_injection` pass, except for the new tests of a later task. For Python or
  Nix files, these are `tests/system/run --self-test` and `cargo test --test style`.
- Secrets in tests are made up. No test prints the environment of the developer, not even when it fails,
  and all of them start the tool with an environment of their own where its contents are recorded.
- **Never weaken a test or scenario to make it pass, and repeat nothing silently.** If a scenario shows
  that `logrun` breaks a spec, correct `src/`, add a test in `cargo test` if the fault can be shown there,
  and run the complete existing test suite.
- Only the requester approves exclusions and known limits. Commit only when the requester asks for it.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: What later tasks compare with

- [ ] T001 Build both earlier versions for comparisons, each with `git archive` into a folder below `target/` and `cargo build --release` there with its own `CARGO_TARGET_DIR`: `d1079e4`, without Git information, in `target/previous/` (exists since spec 004, check that it starts), and `8a5d1da`, with Git information, in `target/previous-git/`. Do not use `git worktree`, because it writes into the repository of the project. Record the size of the second one (3,000,128 bytes) and its time for `true` with an environment of 5 KB and of 64 KiB, for T034
- [ ] T002 [P] Create `tests/system/guest/unusual_environment.py`: starts a program with exactly the entries that it reads from stdin, each followed by a zero byte, and with a stack without a limit if an argument says so. It uses `ctypes` and `execve`, because no shell and no standard library passes on entries without `=` or repeated names. Add to `tests/common/mod.rs`: a way to start the tool through this script, which adds `LOGRUN_STORE_PATH` as the first entry; and `recorded_environment`, which reads the row of `run_environment` for a run and restores the entries, for JSON with Python (`json.loads` with `object_pairs_hook=list`, so repeated names and the order are kept; `null` means "without `=`"), for a BLOB by splitting at the zero bytes. If the hard limit for the stack is too low for large environments, the test says so and fails

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: The value, its limits, and a place in the store. Nothing uses them yet

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [ ] T003 Add the limits of R4 to `src/limits.rs`: `ENVIRONMENT_SIZE_BYTES_MAX` of 8 MiB for the stored value and `ENVIRONMENT_ENTRIES_MAX` of 1,000,000. Add constant assertions: all memory at the start of a run (queue, database with its additional share, both copies of the value, stack, 6 MiB for the environment itself) stays below 64 MiB, and a value fits into the room that is set aside in the store (`FREE_SIZE_BYTES_MAX`). Tests first: `limits_are_documented_as_they_are` in `tests/limits.rs`, which forces the row "Environment variables of a run" from `contracts/environment.md`, "Limit", into "Fixed limits" of `specs/001-command-capture/contracts/cli.md` and "Limits" of `README.md` in the same task, and the addition to "Database memory" there
- [ ] T004 Create `src/environment.rs`, add it to `src/lib.rs`, and form the value there as in `contracts/environment.md`, "Value" (R3; plan "Forming the value"): one function goes through the entries and passes the parts of the JSON object on; used once to find the size and once to write into memory of exactly that size, with an assertion that both agree. The type has two forms, text and BLOB. Too many entries, or a BLOB over the limit, are an error, not a fault. Unit tests first, with lists of entries and the exact text that is expected: no entry (`{}`), one, several; every escape, all control characters; without `=`, empty, `=value`, repeated names; bytes that are not UTF-8, also half a character at the end of an entry and surrogates; 8 MiB of JSON, where one byte more leads to a BLOB; a BLOB of 8 MiB, where one byte more is an error; 1,000,000 entries and one more
- [ ] T005 [P] Add to `src/platform/command.rs` a function that returns the entries of `environ`, the same list that `start` passes on to the command, in order and with a limit for their number (`std::env::vars_os` leaves out entries without `=`). Add to `src/platform/database.rs` a way to give SQLite more memory for one statement: 8 MiB plus the size of the value, and 8 MiB again afterwards, also after an error (R4). Tests first, next to `the_memory_limit_is_enforced`: a value of 8 MiB is refused without and stored with the additional memory, and the usual limit applies again after both
- [ ] T006 Add the table `run_environment` exactly as in `contracts/environment.md` to the end of `src/store.sql` and to `specs/001-command-capture/contracts/store.sql`; both later tables become `CREATE TABLE IF NOT EXISTS` (R2). `PRAGMA user_version` stays 1. In `src/store.rs`, `Store::open` looks for both later tables with one query and, if one is missing, runs the end of the layout from `run_git` on, in one transaction with the check of the version. `RunStart` gets the environment, if there is one. `create_run` writes the row in the transaction of the run, or fails with the new problem `the environment is too large` in `src/report.rs`. `begin` in `src/recorder.rs` gives the memory for the value back once the record exists. Until T010, there is never an environment. Tests first in `tests/store_contract.rs`: five tables in a new store (SQLite does not keep `IF NOT EXISTS`, so the comparison with the contract has to leave it out); the same layout in a new store and in stores of both earlier versions, for which `create_earlier_store` in `tests/common/mod.rs` gets both layouts; with a `Store` that the test opens itself: an empty environment is `{}` and differs from none (FR-005), one that is too large leaves no run behind (FR-004); environments of 5 MiB count towards the size limit and are deleted with their runs (FR-016). `tests/limits.rs` creates a `RunStart` as well

**Checkpoint**: All existing tests pass. Both versions from T001 can record into a new store.

---

## Phase 3: User Story 1 - Keep the environment of a run (Priority: P1) 🎯 MVP

**Goal**: `logrun --record-env <command>` records exactly what the command received

**Independent Test**: Quickstart checks 1 and 2. `tests/environment.rs` compares [the environments
below](#environments) with what the command itself reports

### Tests for User Story 1

- [ ] T007 [P] [US1] Create `tests/environment.rs` with the environments E1 to E19 from the list below (FR-001 to FR-003, SC-001). Each test runs `cat /proc/self/environ` through the tool, restores the entries from the record and compares them byte by byte, and checks whether the value is text or a BLOB. If they differ, it shows the position and at most 100 bytes. Also: a command that cannot be started, once not found and once not executable, has its environment in the record (FR-006); the value is there while the command is still running, before its first output; a command that changes its own variables, and `env CC=clang` as the command, whose variables are not in the value; a shell function that `bash` has exported
- [ ] T008 [P] [US1] Add to `tests/limits.rs` (FR-020, SC-005): the tool with E14, E15, E17 and E18 stays below 64 MiB, and so it does if the command then writes more than both parts of the output keep. Read the largest use from `VmHWM` in `/proc/$PPID/status`, because `ru_maxrss` includes the program that started the tool. Add to `tests/storage_faults.rs` (FR-004): with a full disk and an environment of 5 MiB, there is no record, one warning, and an unchanged command; and with `LOGRUN_FAULT` for each call while the environment is stored, there is a complete record with all of it, or one warning
- [ ] T009 [P] [US1] Add to `tests/performance.rs` (SC-004), in turns and comparing medians: with an environment of 5 KB and of 64 KiB, `true` takes at most 1 ms longer with the flag than without it. With 3.6 MB, print the times

### Implementation for User Story 1

- [ ] T010 [US1] Read `--record-env` in `src/invocation.rs` (R6): flags in front in any order and number, `Invocation::Run` gets whether the environment is recorded, `HELP` begins with the text from `contracts/command-line.md`, "Help text", **with the sentence about passwords and tokens** (FR-010). `the_help_begins_as_in_the_contract` now compares with this contract, and "Help text" in `specs/004-git-commit-history/contracts/command-line.md` points to it. In `src/run.rs`, form the value from the list of T005 after the signal handlers have been installed and before the output is connected (plan "Order at the start"), only with the flag. Then T007 to T009 pass
- [ ] T011 [US1] Add the query for one variable from `contracts/environment.md`, "Queries for the README", to `README.md`, "Look up runs", with the sentence on "malformed JSON" and how to see such an environment. Its test comes first, in `tests/store_contract.rs`: a variable that was set, one that was empty, one that was not set, all of them, and the way with `writefile` for a BLOB. The README then has seven blocks of SQL. `statements_in_the_readme_work` there and `queries` in `runner/scenarios/stores.py` expect six in a fixed order: let both find a statement by its text, because T014 and T028 add more, and still fail if a block is not covered
- [ ] T012 [US1] Work through quickstart checks 1 and 2 and run all tests on the developer's computer and in the Alpine container (`README.md`, "Develop")

**Checkpoint**: The request itself is fulfilled. Not to be published before User Story 2.

---

## Phase 4: User Story 2 - Nothing is recorded without being asked for (Priority: P1)

**Goal**: No secret gets into the store unnoticed, and a recorded one can be removed for certain

**Independent Test**: Quickstart check 3

### Tests for User Story 2

- [ ] T013 [US2] Add to `tests/environment.rs`, with a variable whose value occurs nowhere else: after 100 runs without the flag, it is found 0 times in all files of the store, also while a command is still running (FR-007, SC-002), and at least once after a run with the flag, as evidence; a run without the flag after one with it has no row; a run inside a run (`logrun --record-env logrun env`) is recorded without an environment, and the inner command receives exactly the same variables as without the flag (FR-008, FR-012); no message contains the value, with a command that is not found, a full disk and a store that cannot be opened (FR-009)

### Implementation for User Story 2

- [ ] T014 [US2] Update `README.md`: the note "Secrets" at the top, "Use" with the flag, its warning, and that it is for one run only, "What a record says" with the table and its two forms, and "Delete runs" with the removal from `contracts/environment.md`, "Removing environments", and the additional line for deleting a run (FR-010, FR-011). Tests first in `tests/store_contract.rs`, with the statements from the README as printed: after the removal from one run, everything else in all tables is the same; after the removal from all runs, `VACUUM` and the checkpoint, the answer is `0|0|0`, the marked value is found 0 times, also in a store that has deleted old runs before (R7), and the next run is recorded as usual. Correct "environment variables are not recorded" in `specs/001-command-capture/spec.md`, "Assumptions", to "only on request", and describe the flag in `specs/001-command-capture/contracts/cli.md`, "Usage"
- [ ] T015 [US2] Create C32 in `runner/scenarios/restricted.py` with the parts "as usual", "unusual entries", "bytes that are not text" and "without the flag" as in the plan ("System tests", FR-021), with `tests/system/guest/unusual_environment.py`. `runner/records.py` reads `run_environment` if the store has it, and restores the entries. What the command prints is the witness, not a direct run. "Without the flag" searches all files of the store for a marked value. Let `runner/coverage.py` read the requirements of this spec, with a reason for each one that no scenario checks; those of T025 and T029 (FR-011, FR-017, FR-019) are listed there until then. Add C32 to the table in `specs/002-linux-system-tests/spec.md` and create `tests/system/COVERAGE.md` again. Run it on all 11 systems. **Look at AlmaLinux 8 first**: the prototype has not shown yet whether `ctypes` of its Python 3.6 can start the tool like this
- [ ] T016 [P] [US2] Create `tests/system/broken/environment_without_flag.patch`, which records the environment of every run. `tests/system/check_detection` must report that C32 finds it because of 006/FR-007. Check that the seven other patches still fit, because `src/run.rs` and `src/store.rs` have changed
- [ ] T017 [US2] Work through quickstart check 3

**Checkpoint**: The flag can be published.

---

## Phase 5: User Story 3 - The flag fits in with the others (Priority: P2)

**Goal**: Every command line does what its order says, and none that worked before has changed

**Independent Test**: Quickstart check 4

- [ ] T018 [US3] Extend the tests in `src/invocation.rs`: the 23 command lines of `contracts/command-line.md` (FR-013, FR-014, SC-006), and `--record-env` as the tenth word in `earlier_command_lines_keep_their_meaning`, which are 11,111 command lines. After removing the flags in front, the result is that of the rule from before there were flags, and each flag has its own effect only. A line without `--record-env` means the same as in the version before (FR-015)
- [ ] T019 [P] [US3] Extend `tests/forwarding.rs`: the comparison suite once more with `--record-env`, where every record has an environment (SC-003, FR-012), and the messages and statuses under "Mistakes" in the contract, without a record and without a start; help and version after both flags
- [ ] T020 [US3] Add to `tests/environment.rs`: in a repository, both flags in either order lead to `off` and an environment (FR-013); `--record-env` alone leaves the Git information as it is; a command that prints its arguments gets `--record-env` unchanged after its name and after `--`. Add the part "both flags" to C32 in `runner/scenarios/restricted.py`, and run it on all 11 systems
- [ ] T021 [US3] Correct `src/invocation.rs` until T018 to T020 pass, and work through quickstart check 4

**Checkpoint**: Both flags can be used in aliases and scripts.

---

## Phase 6: User Story 4 - Earlier records stay usable (Priority: P2)

**Goal**: Stores of both earlier versions go on working, in both directions

**Independent Test**: Quickstart check 5 with the real versions from T001

- [ ] T022 [US4] Extend `tests/shared_store.rs` to stores of both earlier versions, without and with `run_git` (FR-016 to FR-018, SC-007): 1,000 earlier records, with their Git information if there is some, are the same byte for byte after the first run with the flag; 100 runs at once prepare the store once, each with its environment; killed at 50 different moments during the preparation, the store passes the integrity check each time and the next run completes it; preparing a store with 100,000 runs takes at most 10 ms longer than one with 10. The statements of `8a5d1da` record a run in a prepared store and delete one with an environment, of which nothing is left
- [ ] T023 [US4] Add both earlier versions to the sweep in `tests/storage_faults.rs`, with the flag, so that each failing call during the preparation leads to a complete record or one warning. Correct `src/store.rs` until T022 and T023 pass
- [ ] T024 [P] [US4] Describe `run_environment` in `specs/001-command-capture/data-model.md`, also under "Versions". Add to `README.md`, "Changes": the flag, that stores of earlier versions get the table on first use, and that earlier versions can use the same store but record no environment (FR-018)
- [ ] T025 [US4] Extend C30 in `runner/scenarios/repositories.py`: the store has neither of the later tables before, every second of the 100 runs gets the flag, and exactly those 50 have an environment. Replace the reason for FR-017 in `runner/coverage.py`. Run it on all 11 systems
- [ ] T026 [US4] Work through quickstart check 5 with the real versions in turns, and once with 100 runs of the new and one earlier version at the same time

**Checkpoint**: Updating is safe, and so is going back.

---

## Phase 7: User Story 5 - Find out what was different (Priority: P3)

**Goal**: The README answers "what was different?" and "which runs had this value?"

**Independent Test**: Quickstart check 6, using only the README

- [ ] T027 [US5] Write the tests in `tests/store_contract.rs` first (FR-019, SC-008), with the queries from the README as printed, which must be the same as in `contracts/environment.md`. At least 10 cases: a variable that was added, removed, changed, emptied; no difference; a value of several lines; a name with special characters; an entry without `=`; a repeated name; a run without an environment, one with a BLOB and one of a version before among those that are searched. Those that the contract lists under "What they do not cover" give exactly the answer described there
- [ ] T028 [US5] Add both queries to `README.md`, "Look up runs", with "What they do not cover" in a few sentences
- [ ] T029 [US5] Add the part "environments" to C22 in `runner/scenarios/stores.py`: all queries and the removal from the README, with the supplier's client and at least 10 cases (SC-008). Variables of the login session, such as `SSH_CONNECTION` and `XDG_SESSION_ID`, differ between two runs and are expected. On AlmaLinux 8 the supplier's `sqlite3` 3.26 cannot open any store. **The requester approved leaving out this part there on 30 December 2026.** Enter it in `runner/exclusions.py` next to the three others, with this date. Replace the reasons for FR-011 and FR-019 in `runner/coverage.py`. Run C22 on all 11 systems
- [ ] T030 [US5] Work through quickstart check 6, using only the README

**Checkpoint**: All user stories work.

---

## Phase 8: Polish & Cross-Cutting Concerns

**Purpose**: Evidence for the success criteria

- [ ] T031 [P] Bring the documents of spec 002 up to date: C32 and the new parts of C22 and C30 in `specs/002-linux-system-tests/contracts/scenarios.md` and `spec.md`, and "`C01` to `C31`" in `data-model.md`. Create `tests/system/COVERAGE.md` again: no requirement of this spec is open
- [ ] T032 Run all tests of `README.md`, "Develop", on the developer's computer and in the Alpine container, including `portability` (one file without libraries, at most 4 MB) and `performance`. Extend `tests/alpine/check_aarch64.sh` with a run with the flag, whose environment is compared
- [ ] T033 Run the complete system tests, `tests/system/run`, once on x86_64 (SC-009). They need the whole computer for about 26 minutes, so tell the requester before. Then run C22, C30 and C32 on the two emulated aarch64 systems, whose images are prepared again first, which takes longer. Explain and correct every failure. A correction of `src/` or of a scenario means that the complete run is repeated
- [ ] T034 Compare the time for `true` with the version `8a5d1da` from T001, in turns: without the flag at most 1 ms more, with 5 KB and with 64 KiB (SC-004). Enter measured times, memory and size into `specs/006-record-environment/plan.md` and `research.md` there, replacing those of the prototype
- [ ] T035 Compare `README.md`, `cli.md`, `store.sql` and both contracts of this feature with the finished program. Go through all requirements and success criteria of `spec.md` once more, and add a sentence to `specs/005-slow-disks/plan.md`: its storage process gets the environment too, both copies have to be given back, and its tests also run with the flag. Report to the requester

---

## Environments

For `tests/environment.rs` and the unit tests in `src/environment.rs`. The first entry is always
`LOGRUN_STORE_PATH`, except in E19. The prototype recorded all of these kinds exactly.

| ID | What is in it | Stored as |
|----|---------------|-----------|
| E1 | Nothing else | JSON |
| E2 | About 85 variables, 5 KB, as usual | JSON |
| E3 | Empty value; value with `=` in it; value that consists of spaces | JSON |
| E4 | Values with line feed, carriage return and tab, also at the beginning and end | JSON |
| E5 | Quotation marks and backslashes, also in names | JSON |
| E6 | All other control characters, 1 to 31, and 127 | JSON |
| E7 | Letters outside ASCII and a character of four bytes, in names and values | JSON |
| E8 | The same name twice, with different values and with the same one | JSON |
| E9 | Entry without `=` | JSON |
| E10 | Empty entry, also as the last one | JSON |
| E11 | `=value` and `=` alone | JSON |
| E12 | Shell function: `BASH_FUNC_f%%=() {  echo` with line breaks | JSON |
| E13 | One entry of the largest size, 131,071 bytes and its zero | JSON |
| E14 | More than 5 MiB in 5,900 entries | JSON |
| E15 | 390,000 entries of a few bytes | JSON |
| E16 | Bytes that are not UTF-8: in a value, in a name, half a character at the end | BLOB |
| E17 | 3,900 entries of quotation marks, just under 8 MiB as JSON | JSON |
| E18 | 5,900 entries of quotation marks, more than 8 MiB as JSON | BLOB |
| E19 | No entry at all. The tool does not know where the store is then, so this is checked with the function that forms the value (T004) and with a `Store` (T006). Started like this, the tool gives its usual warning and records nothing | `{}` |

E14, E15, E17 and E18 need a stack without a limit, because Linux allows only a quarter of it for arguments
and environment.

---

## Dependencies & Execution Order

### Phases

```text
Setup (T001–T002) → Foundation (T003–T006) → US1 (T007–T012) → US2 (T013–T017) → US3 (T018–T021)
    → US4 (T022–T026) → US5 (T027–T030) → Polish (T031–T035)
```

- **US1** needs only the foundation. It is the first useful result.
- **US2** needs US1. No release is sensible without it.
- **US3** and **US4** need US1. T020 and T025 also need T015.
- **US5** needs T011, and T029 needs T014 and T015.
- **Polish** needs all stories.

### Within the phases

- Foundation: T003 → T004 → T006, and T005 before T006.
- US1: T007 to T009 before T010, then T011 and T012.
- US2: T013 → T014 → T015 → T016 → T017. T014 can also be done beside T015.
- US4: T022 → T023 → T026. T024 and T025 at any time.
- US5: T027 → T028 → T029 → T030.
- T011, T014, T024 and T028 change `README.md`. One after the other.

### Parallel Opportunities

| Phase | At the same time |
|-------|------------------|
| Setup | T002 beside T001 |
| Foundation | T005 beside T004 |
| US1 | T007, T008 and T009, which are in different files |
| US2 | T016 beside T017 |
| US3 | T019 beside T018 and T020 |
| US4 | T024 beside T022, T023 and T025 |
| Polish | T031 beside T032 |

Runs of the system tests (T015, T016, T020, T025, T029, T033) and the speed tests (T009, T032, T034) use the
whole computer. Only one of them can run at a time.

## Parallel Example: User Story 1

```text
Task: "Environments E1 to E19 in tests/environment.rs"                        (T007)
Task: "Memory and a full disk in tests/limits.rs and tests/storage_faults.rs" (T008)
Task: "Time with and without the flag in tests/performance.rs"                (T009)
```

## Implementation Strategy

### MVP First (User Stories 1 and 2)

1. Setup and foundation (T001 to T006). The store can hold environments, but nothing writes one.
2. User Story 1 (T007 to T012). **Stop and check**: does the record hold exactly what the command received?
3. User Story 2 (T013 to T017), which has the same priority. Only then is the feature fit for use: the
   documentation names the risk and shows the way back.

### Incremental Delivery

1. US3 and US4 are mostly tests, because the foundation and T010 already contain what they need.
2. US5 adds two queries and their tests.
3. One complete run of the system tests comes last. Ten are not needed (spec, "Assumptions").

## Notes

- After each phase, report the results to the requester, including faults found in the tool.
- A scenario that passes at the first attempt has to prove itself too: check its evidence in the folder of
  the run before the task is marked as done.
- Spec 005 is planned but not built. If it is built first, T006 also covers its storage process.
