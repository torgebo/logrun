---

description: "Task list for Git Information in Records"
---

# Tasks: Git Information in Records

**Input**: Design documents from `/specs/004-git-commit-history/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md) (decisions R1
to R10), [data-model.md](./data-model.md), [contracts/git-information.md](./contracts/git-information.md),
[contracts/command-line.md](./contracts/command-line.md), [quickstart.md](./quickstart.md)

**Tests**: Included, because the spec asks for them (FR-015, SC-001 to SC-011) and the constitution
requires them. They are written before the part they check and must fail first.

**Organization**: Tasks are grouped by user story. The time limit and the rule against other programs are
part of the foundation, so that Git is never started without them, not even during development.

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
  check does not exist yet. Until then, all other tests pass.
- Any other task that changes Rust files is done when `cargo fmt --check`, Clippy without warnings and
  `cargo test --features fault_injection` pass, except for the new tests of a later task. For Python or
  Nix files, these are `tests/system/run --self-test` and `cargo test --test style`.
- Repositories for tests are created in folders of their own and without the settings of the user. No
  test changes the repository of this project.
- **Never weaken a test or scenario to make it pass, and repeat nothing silently.** If a scenario shows
  that `logrun` breaks a spec, correct `src/`, add a test in `cargo test` if the fault can be shown there,
  and run the complete existing test suite.
- Only the requester approves exclusions and known limits.
- Show the progress of every large download. Commit only when the requester asks for it.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: What later tasks compare with

- [X] T001 Build the previous version for comparisons: `git archive d1079e4` into `target/previous/source/`, then `cargo build --release` there with `CARGO_TARGET_DIR=target/previous/build`. Do not use `git worktree`, because it writes into the repository of the project. Record its size (about 2.9 MB) and its time for `true`, for T028
- [X] T002 [P] Add `Repository` to `tests/common/mod.rs`: creates a repository in a given folder with `git init -b main`, commits, adds submodules (`-c protocol.file.allow=always`), and runs any other Git command. All calls and the tool itself get `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null` and a made-up author. `Place::new` is below `target/tmp/` and therefore inside the repository of this project, so a test that needs "no repository" uses `Place::in_memory`. Also add a way to read the row of `run_git` for a run

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: A place in the store, and a safe way to ask Git

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [X] T003 Add the setting `LOGRUN_GIT_WAIT_MS_MAX` ("default 100, 0 to 10000. 0 turns it off") to `src/settings.rs` and to the settings in `HELP` in `src/invocation.rs` ("time to look up Git information, 0 for none (default: 100)"), and all new limits to `src/limits.rs`: 5 ms for the end of the helper, 65,536 for the numbers of files that it closes one by one, 1,000 submodules with "paths of up to 256 KiB in total", 100 doubtful files, 100 filters, 1 GiB of memory for Git, and the number of folders searched upwards (from the longest path of 4,096 bytes, so it cannot be reached). Tests first: `settings_have_ranges` in `tests/limits.rs` with -1, 0, 10000, 10001 and text; `settings_are_documented_as_they_are` and `limits_are_documented_as_they_are`, which force the rows for "Settings" and "Fixed limits" in `specs/001-command-capture/contracts/cli.md` and `README.md` in the same task. The help names every setting
- [X] T004 Add the table `run_git` exactly as in `contracts/git-information.md` to `src/store.sql` and to `specs/001-command-capture/contracts/store.sql` (`tests/store_contract.rs` compares both). `PRAGMA user_version` stays 1. In `src/store.rs`, `Store::open` creates the table in a transaction if it is missing, and `create_run` writes the row in the transaction of the run. `RunStart` gets the information as a value of fixed size: `lookup` one of `complete`, `incomplete`, `no_repository`, `off`; `problem` one of the 10 fixed reasons; `commit_id` of 40 or 64 hexadecimal digits; `modified` and `untracked` true, false or unknown (FR-005). Until T013, the value is always `off`. Tests first in `tests/store_contract.rs`: a new store has the table; a store without it gets it on first use; deleting old runs also deletes their rows. Add a store without the table to the sweep in `tests/storage_faults.rs`, so that each failing call during its creation leads to a complete record or one warning
- [X] T005 Add the kinds `Fork` and `Rule` to `fault::Call` in `src/platform/mod.rs`, and the rule against new processes to `src/platform/linux.rs` (R3): `PR_SET_NO_NEW_PRIVS`, then a seccomp filter that refuses every call of another architecture and, on x86_64, numbers from 0x40000000 (EPERM); `fork` and `vfork` (EPERM; they do not exist on aarch64); `clone3` (ENOSYS, so that the C library falls back to `clone`); `clone` without `CLONE_THREAD` (EPERM). Everything else is allowed. Tests first, in `tests/helper.rs` from T006 and through T007: a shell cannot start another program, and Python can start a thread but no process
- [X] T006 Create `src/platform/helper.rs` with the helper process (R5, plan "Helper process"): pipe, `fork` while the tool has one thread, `/dev/null` as stdin, stdout and stderr, all other files closed, SIGCHLD at its default, all other signals as the tool found them, `PR_SET_PDEATHSIG` with a check that the parent still lives. If one of these steps fails, for example without `/dev/null`, the result is `the system does not allow it`, without a message. All files are closed with `close_range` (Linux 5.9); if that fails, each number up to the limit for open files, at most 65,536. Messages have a fixed size below `PIPE_BUF` and contain only numbers and the identifier of the commit. The tool reads until the pipe is closed or the deadline is reached; the last complete message counts. Then SIGKILL and at most 5 ms of waiting; ECHILD counts as ended, because SIGCHLD may be ignored. Tests first, in `tests/helper.rs`: a program with one thread, like the tool, without the usual harness (`harness = false` in `Cargo.toml`), which goes through its checks one after another. It checks: answer in time; two messages, then a hang; a helper that ends without an answer, by a signal or by a failed assertion (nothing on stderr, reason `the lookup ended unexpectedly`); a message cut off in the middle; which files, signals and streams the helper has, with and without `close_range` (fault `control`)
- [X] T007 Add running a program to `src/platform/helper.rs` (plan "Running Git"): `fork`, output into two pipes, `/dev/null` as input, `PR_SET_PDEATHSIG`, `RLIMIT_DATA` of 1 GiB, the rule from T005 as the last step, then `execve` with a given environment. If the rule cannot be installed, nothing is started. Both pipes are read at the same time and passed on in pieces, so the size of the output does not matter. The result is the exit status, or the signal. Tests first in `tests/helper.rs`, with small shell scripts: more than 64 KiB on both pipes at once, no output, an unknown program, end by a signal, a missing rule (fault `rule:1:22`)
- [X] T008 Turn the lookup off with `LOGRUN_GIT_WAIT_MS_MAX=0` where tests count calls: `with_fault` and `sweep` in `tests/storage_faults.rs`, `a_failed_search_means_not_found`, and the part with `LOGRUN_FAULT` in `tests/signals.rs`. Also in `early_signals_are_not_lost`, which sends signals during the first 6 ms and expects records: there, the lookup would take up most of that time. T022 checks signals during the lookup. The expected results stay the same

**Checkpoint**: All existing tests pass, every new record has a row in `run_git` with `off`, and the
previous version from T001 can record into the same store.

---

## Phase 3: User Story 1 - See which code a run used (Priority: P1) 🎯 MVP

**Goal**: Each record in a repository contains the commit, `modified` and `untracked`, as Git reports them

**Independent Test**: Quickstart check 1. `tests/git.rs` compares every state in [the list below](#states-of-a-repository) with plain `git status`

### Tests for User Story 1

- [X] T009 [P] [US1] Create `src/git.rs`, add it to `src/lib.rs`, and write unit tests there for evaluating the answers of Git, without processes. Recorded answers of `git status --porcelain=v2 -z`: records `1`, `2`, `u`, `?` and `#`; `# branch.oid (initial)`; 40 and 64 digits; names with line breaks and spaces; an answer cut off at each byte; unknown kinds of records, which make the result unknown and never false. Messages for the three known errors, "not a git repository", "must be run in a work tree" and "dubious ownership" (earlier "unsafe repository"), and `cannot fork` with status 0
- [X] T010 [P] [US1] Create `tests/git.rs` with the states 1 to 16 and the special states S1 to S12 from the list below (FR-001 to FR-003, SC-001). Each test runs `true` through the tool, compares commit, `modified` and `untracked` with plain Git (`git rev-parse HEAD`, `git status --porcelain --untracked-files=normal --ignore-submodules=none`), and the reason with the contract. Also: a folder below the top; a command that creates a commit itself (FR-004); a command that cannot be started; and FR-006: no name, address, message or file name of the repository appears anywhere in the store

### Implementation for User Story 1

- [X] T011 [US1] Add the first steps to `src/git.rs`: search for `.git` or `HEAD` in the working directory and the folders above it, unless `GIT_DIR` is set; without a find, the answer is `no_repository`, and Git is not started (R2). This happens in the helper, because the disk may not answer. If the working directory has been deleted, or if a folder above cannot be examined for another reason than a missing file, Git is asked, and its error leads to `git failed`. Find `git` only in absolute folders of `PATH` (R1); otherwise `git is not installed`. Build the environment once: that of the tool without `GIT_TRACE*`, with `GIT_TRACE2=0`, `GIT_TRACE2_EVENT=0`, `GIT_TRACE2_PERF=0`, `GIT_OPTIONAL_LOCKS=0` and `LC_ALL=C`
- [X] T012 [US1] Add the two calls to `src/git.rs`, each with `--no-pager -c core.fsmonitor=`: `rev-parse --verify --quiet HEAD`, whose commit is sent at once, then `status --porcelain=v2 -z --branch --no-ahead-behind --no-renames --untracked-files=normal --ignore-submodules=none`. The commit named by the second one counts. Bare repositories and folders inside `.git`: `there are no working files here`, with the commit. A `.git` that Git does not recognize: `no_repository` with its reason. An older Git that does not know an option: `git failed`, with the commit
- [X] T013 [US1] Start the lookup in `main` of `src/run.rs` after the program has been found and before `Signals::install` (plan "Order at the start"), only if stdout and stderr could be reserved. Pass the result on in `RunStart`. A leftover helper that could not be ended must not confuse the main loop: its SIGCHLD can arrive later
- [X] T014 [P] [US1] Add `git` to `GROUPS` in `runner/packages.py` as a group of its own, so that other scenarios keep their systems unchanged, and to `tests/system/guest/find_packages.sh` where the package has another name. Create the lists again for `git` with `tests/system/update_packages` for the 12 systems in `tests/system/packages/` without changing the existing entries. NixOS gets it like its other programs. Note size and versions in `research.md` (R8)
- [X] T015 [US1] Create `runner/scenarios/repositories.py` with the first part of C29 (FR-015) as in the plan: clean, modified and untracked, a folder outside, and `PATH` without Git, each compared with the supplier's Git. Run it **on all 11 systems before T016**: so far, only Git 2.43 has been tried. Run it on the emulated Alpine for aarch64 as well, because the rule from T005 is different there. Correct options and messages for other versions now, with a recorded answer of that version in the tests of T009
- [X] T016 [US1] Add the second procedure (R4) to `src/git.rs`, for a failed status, `cannot fork` on stderr even with status 0, or a file `.gitmodules`. Tests first: states 17 to 41 in `tests/git.rs`, and unit tests for each decision. (1) Names of filters: `config -z --name-only --get-regexp '^filter\..*\.(clean|process|required)$'`. (2) Status again with `--ignore-submodules=dirty` and `-c filter.NAME.required=false` for each name. (3) Doubtful are only records `1 .M N...` whose mode in the index and in the folder is the same, and only if `cannot fork` was reported; `check-attr -z filter` decides whether they have one of these filters. (4) Submodules: entries with mode 160000 of `ls-files --stage -z` that contain a `.git`; ask in each one in the same way, as a list with fixed limits and without recursion. Something modified or untracked in a submodule makes `modified` true
- [X] T017 [US1] Work through quickstart check 1 and run all tests on the developer's computer and in the Alpine container (`README.md`, "Develop")

**Checkpoint**: Records contain Git information that agrees with Git, on all systems.

---

## Phase 4: User Story 2 - The command and the repository notice nothing (Priority: P2)

**Goal**: Whatever state the repository is in, the command, Git and all files are as without the tool

**Independent Test**: Quickstart checks 2 and 3, and the comparison suite inside three repositories

### Tests for User Story 2

- [X] T018 [P] [US2] Extend `tests/forwarding.rs` (FR-007, SC-002): `recorded_commands_behave_like_direct_ones` runs in a folder outside any repository and inside a clean, a changed and a damaged one, as separate tests, so that they run at the same time
- [X] T019 [US2] Add to `tests/git.rs` (FR-009, SC-004): content, times and names of all files below the repository, including `.git`, are the same after 100 runs, also if the index is out of date and Git would like to rewrite it. 100 commits, each at the same moment as a run, all succeed
- [X] T020 [US2] Add to `tests/git.rs` (FR-010, SC-005): one program that leaves a trace is named in `core.fsmonitor`, `core.hooksPath` with every hook, `filter.*.clean`, `smudge` and `process`, `core.pager`, `pager.status`, `diff.external`, `diff.*.command` and `textconv`, `core.sshCommand`, `core.gitProxy`, `core.askPass`, `core.editor`, `credential.helper`, `gpg.program` and `alias.status`, also in a submodule, and in the matching variables such as `GIT_SSH_COMMAND` and `GIT_EXTERNAL_DIFF`. No run leaves the trace; plain `git status` does, as evidence. Also: a partial clone whose contents are missing, with an address that would leave a trace, and `an external program is needed` if Git cannot answer without them; and `git` in a relative folder of `PATH`
- [X] T021 [US2] Add to `tests/git.rs` (FR-008): with a FIFO as `.git/config`, nothing is known, and with a FIFO as `.git/index`, the commit is, both with `the time limit was reached`. The command starts at most 10 ms after the limit (measured generously here, exactly in T025), of which the tool spends at most 5 ms on waiting for the end of the helper. The same with 1 ms, and with 0 (`off`, no Git started). No process is left afterwards, and the FIFO is not held open
- [X] T022 [US2] Add to `tests/signals.rs`, with a FIFO that keeps the lookup waiting: SIGINT, SIGTERM and SIGHUP end the tool by the same signal, the command is not started, there is no record, and no process is left; Ctrl-C in a terminal does the same; Ctrl-Z and `fg` go on; ignored and blocked signals stay as they were for the command; SIGCHLD ignored at the start
- [X] T023 [US2] Add to `tests/storage_faults.rs`: `fork`, `rule` and the pipes of the lookup fail in turn, with few open files as well. The command is not affected, there is no message, and the record is complete with `the system does not allow it`
- [X] T024 [US2] Add to `tests/limits.rs`, each just below, at and above its value: 1,000 submodules and 256 KiB of paths (created with `git update-index --index-info`, with `LOGRUN_GIT_WAIT_MS_MAX=10000`), 100 doubtful files, 100 filters, and 1 GiB for a `git` that asks for more. Above the limit, `modified` is unknown unless a change has been found before. The reasons are `there are too many submodules`, `an external program is needed` (filters and doubtful files) and `git failed` (memory). The memory of the tool stays below 64 MiB (FR-011)
- [X] T025 [US2] Add to `tests/performance.rs` (SC-003), with settled files and in turns, comparing medians: outside a repository at most 1 ms more than with the lookup turned off; under 25 ms in total with 10,000 files; at most 10 ms after the limit with a FIFO, also for the slowest of 50 runs; 100 runs at once in one repository, all records complete. With 100,000 files, print the times

### Implementation for User Story 2

- [X] T026 [US2] Correct `src/git.rs`, `src/platform/helper.rs` and `src/run.rs` until T018 to T025 pass. Enter the measured times into the table of `research.md` (R2) if they differ
- [X] T027 [US2] Complete C29 in `runner/scenarios/repositories.py`: a submodule with a change, a repository of another user, and a program in `core.fsmonitor` that plain `git status` starts; all files unchanged. Also a run in a service with restricted system calls, on systems with systemd. In C18 (`runner/scenarios/restricted.py`), add a run in a repository in the container, with a shell script as a stand-in for `git`, which shows that the rule can be set up there. Add C31: the repository is on a disk that is stopped, the store on another one, and the kernel's memory of files is emptied before; evidence: another program that reads there hangs; the command starts within the limit plus 10 ms, with more time in emulation; the disk is resumed at the end. Run both on all 11 systems
- [X] T028 [US2] Work through quickstart checks 2 and 3. Compare the time for `true` outside a repository with the previous version from T001: at most 1 ms more (SC-003). Add the section "Known limits" of `contracts/git-information.md` to `README.md` and `specs/001-command-capture/contracts/cli.md`, which must be the same

**Checkpoint**: The tool can stay in front of all commands, in any repository.

---

## Phase 5: User Story 3 - Earlier records stay usable (Priority: P2)

**Goal**: Existing stores go on working, in both directions

**Independent Test**: Quickstart check 4 with the real previous version from T001

- [X] T029 [US3] Create `tests/shared_store.rs` with a store as the previous version makes it (`src/store.sql` without `run_git`) and 1,000 runs. Tests: all earlier records are the same byte for byte after the first new run, and have no row in `run_git`; 100 runs at once prepare the store once and are all recorded; the tool is killed at 50 different moments during the preparation, and each time the store passes the integrity check and the next run completes it (SC-006); preparing a store with 100,000 runs takes at most 10 ms longer than one with 10, as the median of 10 (FR-013; new columns in `runs` would take about 1,000 ms); statements of the previous version, taken from `d1079e4`, record and delete runs in a prepared store (FR-014)
- [X] T030 [US3] Correct `src/store.rs` until T029 passes
- [X] T031 [US3] Add C30 to `runner/scenarios/repositories.py`: a store as the previous version creates it, with 1,000 runs, then 100 runs at once, one of them killed at the start. Evidence: `run_git` is missing before. Run it on all 11 systems
- [X] T032 [P] [US3] Update `specs/001-command-capture/data-model.md`, "Versions" ("The layout version stays 1. It changes only if an older tool could no longer work with the store correctly"), and describe `run_git` there. Add to `README.md`, "Changes", that earlier versions can use the same store and that their records contain no Git information
- [X] T033 [US3] Work through quickstart check 4 with both real versions, in turns and with 100 runs of both at once

**Checkpoint**: Updating is safe, and so is going back.

---

## Phase 6: User Story 4 - Find runs by commit (Priority: P3)

**Goal**: The README answers "which runs used this commit?" and "since when does it fail on unchanged code?"

**Independent Test**: Quickstart check 5, using only the README

- [X] T034 [US4] Extend `tests/store_contract.rs` first: both queries from `contracts/git-information.md` are taken from the README as printed (FR-012). Runs on three commits, with modified and new files, and one with unknown fields, which must not appear as unchanged. `statements_in_the_readme_work` expects 6 blocks instead of 4 and checks that the documented deletion leaves nothing in `run_git`
- [X] T035 [US4] Update `README.md`, "Look up runs": both queries after "The arguments", the columns of `run_git` with all values and reasons under "What a record says", how to ask for a "dirty" repository, and `DELETE FROM run_git` under "Delete runs"
- [X] T036 [US4] Extend C22 in `runner/scenarios/stores.py`, which reads the queries from the README, with a new part "runs of a commit". On AlmaLinux 8 the supplier's `sqlite3` 3.26 cannot open any store. **The requester approved leaving out this part there on 28 December 2026.** Enter it in `runner/exclusions.py` next to the two others, with this date. Run C22 on all 11 systems
- [ ] T037 [US4] Work through quickstart check 5. SC-007 needs a person who has not used the feature, so ask the requester, best together with T043

**Checkpoint**: The information can be used, not only stored.

---

## Phase 7: User Story 5 - Leave out Git information for one run (Priority: P3)

**Goal**: `logrun --no-git <command>` looks nothing up, and nothing else changes

**Independent Test**: Quickstart checks 6 to 8

### Tests for User Story 5

- [X] T038 [US5] Extend the tests in `src/invocation.rs` (R10): the 15 command lines from `contracts/command-line.md` (FR-018, FR-019, SC-011), and all command lines of up to 4 arguments from the 9 words `--no-git`, `--`, `--help`, `--version`, `-x`, `--no-git=1`, `--no-gti`, an empty one and `ls`. After removing the flags in front, the result is that of the rule so far, which the test states on its own (FR-020)
- [X] T039 [US5] Extend `tests/forwarding.rs`: the comparison suite once more with `--no-git` (SC-002), the messages and statuses under "Mistakes" in `contracts/command-line.md`, and help and version after the flag. Extend `tests/git.rs`: five states (clean, modified, untracked, damaged, FIFO as `.git/config`) with a `git` in `PATH` that leaves a trace when it is started: `off`, no trace (FR-016, SC-009); the next run without the flag has Git information again; the environment of the command is the same with and without the flag; a run inside a run has Git information; an invalid `LOGRUN_GIT_WAIT_MS_MAX` is still a mistake (FR-017)

### Implementation for User Story 5

- [X] T040 [US5] Read the arguments in `src/invocation.rs` as in R10. `Invocation::Run` gets the command and whether Git information is left out. Assert that the command is the unchanged end of the arguments. Replace the beginning of `HELP` with the text in `contracts/command-line.md`, "Help text". In `src/run.rs`, set the time limit for the lookup to 0 after all settings have been read and checked
- [X] T041 [US5] Describe the flag in `README.md`, "Use" and "Settings", and in `specs/001-command-capture/contracts/cli.md` (FR-021): for one run only; the setting for a whole session and for commands that use `logrun` themselves. Replace "Only the first argument can be an option" in both
- [X] T042 [US5] Add the run with `--no-git` and the one after it to C29 in `runner/scenarios/repositories.py`, and SC-010 to `tests/performance.rs`: with 100,000 files, `--no-git` takes at most 1 ms longer than a run outside a repository
- [ ] T043 [US5] Work through quickstart checks 6 to 8. Check 9 (SC-012) needs a person who does not know the flag, so ask the requester

**Checkpoint**: All user stories work.

---

## Phase 8: Polish & Cross-Cutting Concerns

**Purpose**: Evidence for the success criteria, and the ten complete runs

- [X] T044 [P] Add C29 to C31 to `specs/002-linux-system-tests/spec.md`, `data-model.md` ("`C01` to `C28`") and `contracts/scenarios.md`. Let `runner/coverage.py` also read the requirements of this feature, with a reason for each one without a scenario, and create `tests/system/COVERAGE.md` again
- [X] T045 [P] Create `tests/system/broken/git_starts_programs.patch`, which leaves out the rule from T005 and `core.fsmonitor=`, and `unknown_state_as_clean.patch`, which records unknown as 0. Add them to `tests/system/check_detection`: C29 and C31 must find them
- [X] T046 Run all tests of `README.md`, "Develop", on the developer's computer and in the Alpine container, including `portability` (one file without libraries, at most 4 MB) and `performance`. Extend `tests/alpine/check_aarch64.sh` with a run in a repository: Git information, or `the system does not allow it` if the emulator does not know the rule, but no other result
- [X] T047 Run the complete system tests once on x86_64, and C25 and C29 to C31 on the two emulated aarch64 systems. No scenario takes more than 3 minutes on one system. Explain and correct every failure before T049
- [X] T048 Compare `README.md`, `cli.md`, `store.sql` and both contracts of this feature with the finished program. Enter measured times, memory and size into `plan.md` and `research.md`. Go through all requirements and success criteria of `spec.md` once more
- [X] T049 Ten complete runs of `tests/system/run` in a row on x86_64 (SC-008, 002/SC-002). **Agree on the time with the requester first**: they need the whole computer for about 4.5 hours (26 minutes each, measured once). Compare the ten `results.json`. A result that differs even once is a fault to be explained, not a reason to repeat. If `src/` or a scenario has to be corrected, all ten start again
- [X] T050 Enter the result into `research.md` here and in `specs/002-linux-system-tests/`, mark T063 in `specs/002-linux-system-tests/tasks.md` as done, and report to the requester

---

## States of a repository

For `tests/git.rs`. The prototype tried 1 to 41 with Git 2.43 (R4). "Unknown" means that `modified` is
unknown with the reason `an external program is needed`, while Git itself starts the filter and reports no
change. In all other states, both fields are the same as in plain `git status`.

| States | What is in them |
|--------|-----------------|
| 1–4 | Clean; file changed; staged; staged and undone in the file |
| 5–6 | New file; the same after `git add -N` |
| 7–11 | File deleted; renamed with `git mv`; made executable; ignored file and empty folder; file replaced by a link |
| 12 | Line break in a name, `new\n? line`, and another file changed |
| 13–14 | No commit with new files; no commit with files added |
| 15 | Merge conflict |
| 16–17 | Another repository inside; its clean form after `git add` without `.gitmodules` |
| 18 | The same with a new file in it |
| 19–22 | Submodule: clean; new file in it; file changed in it; other commit |
| 23–24 | Submodules on three levels: clean; innermost file changed |
| 25–26 | Submodule without files (`deinit`); submodule that names a program in `core.fsmonitor` |
| 27–31 | Optional filter: clean but just written (unknown); only the time changed (unknown); its file changed; another file changed as well; and a new file |
| 32–36 | The same with a required filter |
| 37–38 | Optional and required filter: only the time changed, but another file has a change of the same size |
| 39–40 | Submodule with a filter: only the time changed (unknown); and a new file in it |
| 41 | Filter, clean and settled |

States 17 and 18 need the second procedure although there is no `.gitmodules`.

| Special state | Expected |
|---------------|----------|
| S1 Bare repository; S2 folder inside `.git` | `there are no working files here`, with the commit |
| S3 `HEAD` is missing | `no_repository` with `git does not recognize the repository` |
| S4 Damaged index; S5 damaged settings | `git failed`; with the commit in S4 |
| S6 `GIT_DIR` and `GIT_WORK_TREE` from elsewhere; S7 additional working tree | As in plain Git |
| S8 Repository with SHA-256 | As in plain Git, with 64 digits |
| S9 `status.showUntrackedFiles=no` and `submodule.*.ignore=all` | Both fields as if these were not set |
| S10 `GIT_CEILING_DIRECTORIES` hides the repository | As in S3, because Git does not use the repository either |
| S11 Working directory that has been deleted | `git failed` |
| S12 Working directory below a folder that the user may not look into | `git failed` |

A repository of another user cannot be created without the rights of the administrator. C29 checks it, and
T009 the message.

---

## Dependencies & Execution Order

### Phases

```text
Setup (T001–T002) → Foundation (T003–T008) → US1 (T009–T017) → US2 (T018–T028) → US3 (T029–T033)
    → US4 (T034–T037) → US5 (T038–T043) → Polish (T044–T050)
```

- **US1** needs only the foundation. It is the first useful result.
- **US2** needs US1. No release is sensible without it.
- **US3** needs only T004. Its scenario C30 needs T015.
- **US4** needs US1.
- **US5** needs T013. Its speed test uses the repositories from T025.
- **Polish** needs all stories. T049 comes last, because each correction of the tool would make the ten
  runs worthless.

### Within the phases

- Foundation: T003 first. T004 and T005 are independent of each other. T006 → T007; the tests of T005 need
  T007. T008 needs T003.
- US1: T011 → T012 → T013 → T015 → T016. T014 can be done beside T011 to T013. T017 comes last.
- US2: T018 to T025 before T026. T019 to T021 change the same file, so one after the other.
- US4 and US5 change `README.md`, like T028 and T032. One after the other.

### Parallel Opportunities

| Phase | At the same time |
|-------|------------------|
| Setup | T002 beside T001 |
| Foundation | T004 beside T005 to T007 |
| US1 | T009 and T010; T014 beside T011 to T013 |
| US2 | T018 beside T019 to T021, T022, T023, T024 and T025, which are in different files |
| US3 | T032 beside T029 to T031 |
| Polish | T044 and T045 |

Runs of the system tests (T015, T027, T031, T036, T047, T049) and the speed tests (T025, T042, T046) use
the whole computer. Only one of them can run at a time.

## Parallel Example: User Story 1

```text
Task: "Unit tests for evaluating the answers of Git in src/git.rs"            (T009)
Task: "States 1 to 16 and S1 to S12 in tests/git.rs"                          (T010)
Task: "Git in the package lists of the test systems"                          (T014)
```

## Implementation Strategy

### MVP First (User Story 1)

1. Setup and foundation (T001 to T008). The time limit and the rule against other programs exist before
   Git is started for the first time.
2. User Story 1 (T009 to T017). **T015 is the most important check**: does the approach work with the Git
   of all 11 systems? If not, it is corrected before the more difficult part (T016) builds on it.
3. **Stop and check**: records contain the right information.

### Incremental Delivery

1. US2 makes the feature safe for daily use, US3 safe for existing stores.
2. US4 and US5 are small and need little more than documentation and tests.
3. The ten complete runs come last, once for this feature and for spec 002.

## Notes

- After each phase, report the results to the requester, including faults found in the tool and proposals
  for exclusions.
- A scenario that passes at the first attempt has to prove itself too: check its evidence in the folder of
  the run before the task is marked as done.
