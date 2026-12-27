---

description: "Task list for Linux Support Without glibc"
---

# Tasks: Linux Support Without glibc

**Input**: Design documents from `/specs/003-drop-glibc/`

**Prerequisites**: plan.md, spec.md, research.md (decisions R1 to R14), data-model.md, contracts/build-and-test.md, quickstart.md

**Tests**: Included, because the spec asks for them (FR-005, FR-010 to FR-013) and the constitution
requires a test for every fault that is fixed. New tests are written first and must fail before the fix.

**Organization**: Tasks are grouped by user story. The switch to musl itself comes first, because every
story needs it.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on an unfinished task of the same phase
  other than those named)
- **[Story]**: The user story the task belongs to
- Paths are relative to the repository root

## Rules for every task

- Follow `.specify/memory/constitution.md`: functions of at most 70 lines, lines of at most 100 columns,
  at least two assertions per function on average, no heap allocation after startup, `unsafe` only in
  `src/platform/` and `src/main.rs`, and a comment with goal and method at the start of each test.
- Change an existing test only as described here. It must check at least as much as before (FR-012). If a
  test shows a fault in the tool, fix the tool.
- Do not change `src/store.sql`, the settings of SQLite in `src/store.rs` or the versions in
  `Cargo.lock` (FR-003, FR-009).
- A task that changes code is done when `cargo fmt --check`,
  `cargo clippy --all-targets --features fault_injection -- -D warnings` and
  `cargo test --features fault_injection` pass, except for tests whose fix is still to come.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Plain `cargo` commands build the program without glibc

- [X] T001 Install the C compiler for musl, which `.cargo/config.toml` (T002) will need, and a database client for the checks: `sudo apt install musl-tools sqlite3`. This needs administrator rights, so the developer has to do it. Done when `x86_64-linux-musl-gcc --version` and `sqlite3 --version` (3.38 or newer) work
- [X] T002 Make musl the default (R1, R2): create `.cargo/config.toml` with `[build]` and `target = "x86_64-unknown-linux-musl"`, plus a comment that ARM computers set `CARGO_BUILD_TARGET=aarch64-unknown-linux-musl`; add `targets = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]` to `rust-toolchain.toml`. Done when `cargo build` creates `target/x86_64-unknown-linux-musl/debug/logrun` and `file` calls it `static-pie linked`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: The existing tests pass under musl on the developer's computer, and there is an Alpine system
to run them on

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [X] T003 [P] Show the number of unknown system errors in `src/platform/mod.rs` (R5, FR-008): in `Display` for `SystemError`, get the C library's text through a helper that returns `None` if it does not fit or is not UTF-8, and write `system error <number>` if there is no text or if it equals the text for 4095 (`ERROR_NUMBERS_END - 1`), which the kernel never uses. No heap memory. The existing test `system_errors_have_a_description` fails under musl before and passes afterwards
- [X] T004 [P] In `src/platform/linux.rs`, compare the names in the test `signal_names_match_the_numbers` with the kernel's fixed numbers 34 (`SIGRTMIN`) and 64 (`SIGRTMAX`) instead of `libc::SIGRTMIN()` and `libc::SIGRTMAX()` (R5, FR-007). Do not change the table `SIGNAL_NAMES`
- [X] T005 [P] Create `tests/alpine/Containerfile` (R11): `FROM docker.io/library/alpine:3.25`; packages `gcc musl-dev rustup file` and those listed for Alpine under "Required programs" in `contracts/build-and-test.md`; `RUSTUP_HOME` and `CARGO_HOME` below `/opt`, writable for every user; Rust 1.101.0 with `clippy`, `rustfmt` and both targets from `rust-toolchain.toml`; `/opt/cargo/bin` in `PATH`. Explain in comments why the tests must run as a normal user, without `--init`, with a shell as the first process and with 4 GiB for `/dev/shm`

**Checkpoint**: On the developer's computer, all 146 tests pass with `cargo test --features fault_injection`.
In the Alpine container (quickstart check 3), only the four tests listed in R7 fail

---

## Phase 3: User Story 1 - Run the tool on any Linux system (Priority: P1) 🎯 MVP

**Goal**: One program file runs and records on every Linux system of its architecture

**Independent Test**: Quickstart check 2: the same file on Alpine, Debian 12 and 13, AlmaLinux 8 and 10,
and a system that contains nothing but the tool

### Tests for User Story 1

- [X] T006 [US1] Write `tests/portability.rs` (R13, FR-005, SC-007) with two tests. `the_program_needs_no_libraries` reads the file `LOGRUN`, checks that it is a 64-bit little-endian ELF file, goes through its program headers, and fails with a clear message if there is a loader (`PT_INTERP`, type 3) or if the dynamic section (type 2) names a library (`DT_NEEDED`, tag 1). `the_release_program_is_small` allows at most 4,000,000 bytes and has `#[cfg_attr(debug_assertions, ignore = "only for release builds")]`. Confirm that the first one fails for a glibc build: `cargo test --target x86_64-unknown-linux-gnu --test portability`

### Implementation for User Story 1

- [X] T007 [US1] Say in the introduction of `README.md` where the tool runs (FR-015): on every Linux system on x86_64 and aarch64 whose supplier still maintains it, with glibc, with musl or without any C library, as one file per architecture without installation
- [X] T008 [US1] Work through quickstart check 2 with `cargo build --release` (FR-001, FR-002, SC-001) and enter date, systems and results in the table "Results" of `specs/003-drop-glibc/research.md`. Run `cargo test --release --test portability` for the same build. If a newer version of Debian or AlmaLinux is out, add it to `specs/003-drop-glibc/quickstart.md`

**Checkpoint**: The program can be copied to any of these systems and used there

---

## Phase 4: User Story 2 - Trust the tool as much as before (Priority: P1)

**Goal**: All tests check the released variant and pass on a glibc system and on Alpine

**Independent Test**: Quickstart checks 1 and 3. Then break the tool on purpose, and the tests report it on
both systems

### Tests for User Story 2

- [X] T009 [P] [US2] Report missing programs in `tests/common/mod.rs` (R12, FR-013): `require(program)` looks for the program in `PATH` and panics with `not run: the program '<name>' is not installed`. Call it from `Place::command` for names without a slash. Move the search from `is_installed` in `tests/terminal.rs` here
- [X] T010 [P] [US2] In `tests/limits.rs`, replace the silent `NOT TESTED` for `python3` by `require`, call `require("bash")` where the tool starts `bash`, and add a test with `#[should_panic(expected = "...")]` that a missing program is reported by name (depends on T009)
- [X] T011 [P] [US2] In `tests/terminal.rs`, split `full_screen_programs_react_to_single_keys` into one test per program, ten in total, that share a helper and use a `Place` of their own (R12). Each calls `require` for every program it needs, including `less` for `git log` and for the pipeline. Start `vi` as `vi file` without `-u NONE` (R7). Remove the message `NOT TESTED` (depends on T009)
- [X] T012 [P] [US2] In `tests/forwarding.rs`, let `commands_may_start_with_a_dash` use a small shell script named `-echo` instead of a link to `/bin/echo` (R7). Let `sh` create the file, because a file that the test process has open for writing cannot be run
- [X] T013 [P] [US2] In `tests/signals.rs`, name the copy of the shell in `a_crash_is_passed_on_without_a_second_dump` `sh` instead of `shell` (R7), and call `require("bash")` where the tool starts `bash` (depends on T009)
- [X] T014 [P] [US2] In `tests/storage_faults.rs`, make `every_failure_is_harmless_and_reported` independent of the system's folders (R7): `PATH` consists of exactly two folders of the test, each with a link named `sh` to `/bin/sh`. Let `warnings()` accept the warning `run not recorded: output cannot be captured: ` before the command's output, as `specs/001-command-capture/contracts/cli.md` describes, but nowhere else. Add a test with a single folder in `PATH` that lets the first, second, third... `control` call fail until the program is not found: status 127, message `command not found`, and a record with outcome `not_started`
- [X] T015 [US2] In `tests/storage_faults.rs`, let `a_failed_sync_during_the_run_does_not_stop_it` wait for the failure instead of 0.5 seconds (R8): the command prints `seq 1 1000000` and then waits for a file, and the test creates the file once the record says `incomplete`. Keep all assertions, and use `Place::in_memory` (same file as T014)
- [X] T016 [P] [US2] In `tests/store_contract.rs`, let `arrival_order_covers_both_streams` create the store with a first run of `true` and use `Place::in_memory`, so that the pauses are not shorter than the creation of the store (R8). Query only the second run, and keep all assertions
- [X] T017 [US2] Make the lost diagnostic visible (R6): in `src/report.rs`, let `check_injected_assertion` use `assert_eq!` with `Ok(())`, so that the message contains values; in `tests/storage_faults.rs`, let `a_failed_assertion_stops_the_tool` also expect `src/report.rs:` in the message for the case `assertion`. This must fail with `memory was allocated after startup` (same file as T014 and T015)

### Implementation for User Story 2

- [X] T018 [US2] Fix the lost diagnostic (R6): in `src/platform/allocator.rs`, `Guard::check` allows the allocation and returns if `std::thread::panicking()`, instead of reporting it as a fault; in `src/report.rs`, the hook writes the reason on one line by replacing line feeds with spaces, without heap memory, and with a unit test. An allocation without a failed assertion must still stop the tool (depends on T017)
- [X] T019 [US2] Update the section "Develop" of `README.md` (FR-011, FR-013): the five commands under "Testing" in `contracts/build-and-test.md`, the required programs with the packages for Debian, Ubuntu and Alpine, the meaning of `not run`, and the commands for the Alpine container from quickstart check 3
- [X] T020 [US2] Work through quickstart checks 1 and 3 completely, including the performance tests on both systems (FR-010, SC-003, R9). Examine every failure as in R8 before changing anything: does it also occur with `--target x86_64-unknown-linux-gnu`? Enter the figures in the tables of `specs/003-drop-glibc/research.md` (depends on T005 and T009 to T018)
- [X] T021 [US2] Check that the tests notice faults: in a temporary copy of the project, change `src/` so that the tool returns a wrong exit code, changes a byte of the output, does not pass on SIGTERM, and marks cut output as complete, one after the other. The tests must fail for each on the developer's computer and in the Alpine container. Enter the result in `specs/003-drop-glibc/research.md`, and do not keep the changes

**Checkpoint**: The complete test suite passes on both systems, and no test passes without having checked
anything

---

## Phase 5: User Story 3 - Update without noticing (Priority: P2)

**Goal**: Stores, records and the way commands end are the same as with the previous version, also for
signals that the C library reserves

**Independent Test**: Quickstart checks 4 and 5: end by signal 34, and use the previous and the new version
with one store at the same time

### Tests for User Story 3

- [X] T022 [US3] Add two tests to `tests/signals.rs` (R4, FR-006, FR-007), which must fail before T024. `every_signal_ends_the_tool_like_the_command`: for all numbers from 1 to 64 except those that do not end a program (CHLD, CONT, STOP, TSTP, TTIN, TTOU, URG, WINCH), send the signal from outside to a copy of `sleep` in the test's folder, started by `ulimit -c 0; echo $$; exec ./sleep 60`, once directly and once through the tool. Both must end by the same signal without a crash dump, and the record must show `killed`, the number and `signal_name(number)`. `blocked_signals_stay_blocked`: `python3` blocks 32, 33, 34 and 40 with the direct system call `rt_sigprocmask` (14 on x86_64, 135 on aarch64) and replaces itself with `grep SigBlk /proc/self/status`, directly and through the tool. Both must print the same (after T013, same file)

### Implementation for User Story 3

- [X] T023 [US3] Add two functions with direct system calls to `src/platform/linux.rs` (R4): `change_signal_mask(operation, mask: u64) -> u64` with `SYS_rt_sigprocmask`, which returns the previous mask, and `reset_signal_action(signal)` with `SYS_rt_sigaction` and a structure of four zero words, checked through `call`. "All 64 signals can be represented, including those that the C library reserves" (`data-model.md`). Explain in comments why the C library is bypassed, and test both with signal 34
- [X] T024 [US3] Use them in `src/platform/signals.rs` (R4): replace `set_of` and `change_mask` by a `u64` in which "bit `n - 1` stands for signal `n`"; read the original mask in `Signals::install` before the first handler is installed, because musl unblocks 33 and 34 at that moment; block all signals in `with_all_blocked`; use `reset_signal_action` in `end_by`; convert the mask to `sigset_t` only for `posix_spawn`. "The command starts with exactly this mask. If the tool replaces itself with the command, the same applies" (`data-model.md`). The tests from T022 pass afterwards (depends on T022 and T023)
- [X] T025 [US3] Add a short section "Changes" to `README.md` (FR-015): some system errors are worded differently in messages and in `start_error`, so queries should use `outcome` and `exit_code`; `LD_PRELOAD` and similar variables affect only the command; commands killed by the signals 32 to 34 no longer make the tool crash; stores of the previous version can be used as they are, also at the same time
- [X] T026 [US3] Work through quickstart checks 4 and 5 (SC-004), including a run of the previous version that is still going on while the new one is used. For SC-005, also let both versions record a command killed by each of the signals from T022 and compare number and name, except for 32 and 33, where the previous version crashes after recording. Enter the results in `specs/003-drop-glibc/research.md`

**Checkpoint**: Nobody notices the update, except where the tool used to crash

---

## Phase 6: User Story 4 - Build the tool from its source (Priority: P3)

**Goal**: One documented command builds the program that runs everywhere, on glibc systems and on Alpine

**Independent Test**: Follow only `README.md` on a fresh Debian and a fresh Alpine system, and run each
result on the other one

### Implementation for User Story 4

- [X] T027 [US4] Rewrite the section "Install" of `README.md` (FR-014, FR-015) from "Building" in `contracts/build-and-test.md`: required packages for Debian, Ubuntu and Alpine, `cargo install --path .`, the folder `target/x86_64-unknown-linux-musl/release/`, the variable for ARM computers, the error message if the compiler is missing, and the advice to run `cargo clean` once, because a program that needs glibc can be left in `target/release/`. Say that `THIRD-PARTY-LICENSES.md` has to accompany the program when it is passed on
- [X] T028 [P] [US4] Create `THIRD-PARTY-LICENSES.md` (R14, FR-016): name, version, source and full licence text of everything in the program file. Find the components with `cargo rustc --release --bin logrun -- --print link-args`. Take the texts for musl and Rust's standard library with its packages from `share/doc/rust/COPYRIGHT-library.html` and `share/doc/rust/licenses/` in the folder that `rustc --print sysroot` prints, those for `libc` and `libsqlite3-sys` from their packages, and note that SQLite is in the public domain. Leave out packages that are only used while building, such as `cc`
- [X] T029 [P] [US4] Create `tests/alpine/check_aarch64.sh` (R10, FR-004): in the container from T005, as its administrator, install `clang`, `llvm` and `qemu-aarch64`, put Alpine's `musl-dev` and `linux-headers` for aarch64 into a folder of their own, build with `clang` and this folder as `--sysroot`, `llvm-ar` and the linker `rust-lld`, show the result of `file`, and start the program in the emulator with a command that writes to both streams and returns 7. The script ends with an error if anything differs from the expected result in quickstart check 7
- [X] T030 [US4] Check the documentation on fresh systems (SC-006): in a new container with Debian 13 and one with Alpine 3.25, follow only the section "Install" of `README.md`, and run each result in the other system. Then work through quickstart check 6 (R3) without `musl-tools` and once with `CC=gcc`: both builds must stop with an error and must not create a program. Correct `README.md` and `specs/003-drop-glibc/contracts/build-and-test.md` where they are incomplete (depends on T027)
- [X] T031 [US4] Work through quickstart check 7 with `tests/alpine/check_aarch64.sh` and enter the result in `specs/003-drop-glibc/research.md` (depends on T029)

**Checkpoint**: A developer who knows only the documentation can produce the program

---

## Phase 7: Polish & Cross-Cutting Concerns

**Purpose**: Confirm the success criteria and leave consistent documents

- [X] T032 [P] Adapt `specs/001-command-capture/quickstart.md` to the new default: prerequisites with the C compiler for musl, and `target/x86_64-unknown-linux-musl/release` in the setup
- [X] T033 Compare `README.md`, `specs/003-drop-glibc/contracts/build-and-test.md`, `specs/003-drop-glibc/quickstart.md` and `tests/alpine/Containerfile`: packages, commands, folders and versions must be the same in all of them
- [X] T034 Review all changes in `src/` and `tests/` against every principle in `.specify/memory/constitution.md` and fix what does not comply
- [X] T035 Run the functional and the performance tests ten times on the developer's computer and ten times in the Alpine container (SC-002), one run after the other, because the performance tests need the computer for themselves. This takes about half an hour. Examine every failure as in R8, fix its cause and start the ten runs again. Enter the result in `specs/003-drop-glibc/research.md` (depends on all tasks that change code)
- [X] T036 Compare the results in `specs/003-drop-glibc/research.md` with every success criterion in `specs/003-drop-glibc/spec.md`, and update the last notes in `specs/003-drop-glibc/checklists/requirements.md`. The tests on a real ARM computer stay open until the first release for aarch64

---

## Dependencies & Execution Order

### Phase Dependencies

```text
Setup ─► Foundational ─┬─► US1 ─┐
                       ├─► US2 ─┼─► Polish
                       ├─► US3 ─┤
                       └─► US4 ─┘
```

- **Setup**: T001 before T002. T001 needs the developer.
- **Foundational**: T003 to T005 in any order. Blocks all stories.
- **User Stories**: Each needs only Foundational. None needs the result of another one.
- **Polish**: Needs all stories. T035 comes after the last change to code.

### Files shared between stories

The stories are independent, but these files are changed by more than one. One person working alone should
take the stories in order: 1, 2, 3, 4.

| File | Stories | Tasks |
|------|---------|-------|
| `README.md` | 1, 2, 3, 4 | T007, T019, T025, T027, T030 (a separate section each) |
| `tests/signals.rs` | 2, 3 | T013, T022 |
| `src/platform/linux.rs` | Foundational, 3 | T004, T023 |
| `tests/storage_faults.rs` | 2 | T014, T015, T017, in this order |
| `specs/003-drop-glibc/research.md` | 1, 2, 3, 4 | T008, T020, T021, T026, T031, T035 |

### Within Each User Story

- Tests first. Tests for a fault must fail before it is fixed: T006 (with a glibc build), T017, T022.
- Then tasks in ID order, except where marked [P].
- The story is complete when its tests, all earlier tests and its quickstart checks pass.

---

## Parallel Opportunities

- **Foundational**: T003, T004 and T005.
- **Story 2**: T009, T012, T014 and T016 at once. Then T010, T011 and T013 after T009, and T015 after
  T014.
- **Story 4**: T028 and T029 alongside T027.
- **Polish**: T032 alongside T033.
- **Not in parallel**: T020 and T035 measure speed and need the computer for themselves.

### Parallel Example: User Story 2

```bash
# At once, all in different files:
Task: "Report missing programs in tests/common/mod.rs"
Task: "Use a script named -echo in tests/forwarding.rs"
Task: "Make the test independent of the system's folders in tests/storage_faults.rs"
Task: "Create the store beforehand in tests/store_contract.rs"

# After the first of them:
Task: "Replace the silent NOT TESTED in tests/limits.rs"
Task: "One test per full-screen program in tests/terminal.rs"
Task: "Rename the copy of the shell in tests/signals.rs"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Setup and Foundational: T001 to T005.
2. Complete Story 1: T006 to T008.
3. **Stop and check**: quickstart check 2.

The MVP is good for trying the tool on other systems. It should not be passed on yet: a command that is
killed by signal 34 still makes it crash (Story 3), and the tests do not pass on Alpine (Story 2).

### Incremental Delivery

1. Story 1: one file for all systems
2. Story 2: the tests vouch for it on both kinds of systems
3. Story 3: nothing gets worse for existing users
4. Story 4: others can build and pass it on
5. Polish: ten complete runs on each system

### Later

- The full test suite on a real ARM computer, before the first release for aarch64.
- Complete systems instead of containers: [Linux System Tests](../002-linux-system-tests/spec.md).
