---

description: "Task list for Pass On All Signals"
---

# Tasks: Pass On All Signals

**Input**: Design documents from `/specs/008-pass-on-signals/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md) (decisions R1
to R12), [data-model.md](./data-model.md), [contracts/signals.md](./contracts/signals.md),
[quickstart.md](./quickstart.md)

**Tests**: Included, because the spec asks for them (FR-014, SC-001 to SC-007) and the constitution
requires them. They are written before the part they check and must fail first.

**Organization**: Tasks are grouped by user story. Each story corrects one of the three faults, and leaves
the tool better than before even if the next one is never built.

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
- A task that only writes tests is done when they fail for the expected reason, which is the fault that
  the story corrects. Until then, all other tests pass. A test that passes at once has to prove itself:
  change the program for a moment so that it must fail.
- Any other task that changes Rust files is done when `cargo fmt --check`, Clippy without warnings and
  `cargo test --features fault_injection` pass, except for the new tests of a later task. For Python or
  Nix files, these are `tests/system/run --self-test` and `cargo test --test style`.
- The existing tests of signals and terminals are not changed (SC-005). `tests/signals.rs` and
  `tests/terminal.rs` only get additional ones.
- **Never weaken a test or scenario to make it pass, and repeat nothing silently.** If one shows that
  `logrun` breaks a spec, correct `src/` and run the complete existing test suite.
- Tests wait for something that happens, not for a time. To see that a signal does not arrive twice, a test
  waits until it has arrived, **then** sends another one as a marker, and looks at everything up to that. If
  both were sent at once, the marker could overtake one of the seven fault signals (R1). The marker is 64,
  and 63 for the test of 64 itself.
- Only the requester approves exclusions and known limits. Commit only when the requester asks for it.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: What the tests need, and what later tasks compare with

- [X] T001 [P] Build the version before this feature, `c5e0863`, for comparisons: `git archive` into `target/previous-signals/` and `cargo build --release` there with its own `CARGO_TARGET_DIR`. Do not use `git worktree`, because it writes into the repository of the project. Needed by T020 and T027
- [X] T002 [P] Create `tests/common/signals.pl` (R12), which asks the kernel directly through `syscall`, with the numbers for x86_64 (`rt_sigaction` 13, `rt_sigprocmask` 14, `rt_sigtimedwait` 128, `rt_sigqueueinfo` 129) and aarch64 (134, 135, 137, 138), and stops with a message on any other architecture. Three uses: `hear` blocks all signals, prints `ready` with its process ID, then number, reason (`si_code`) and sender of each signal, and ends with status 0 after the marker, whose number is an argument, or with status 1 after 12 seconds without a signal; `send` reads lines with process and signal from stdin and sends each one with the reason `SI_QUEUE` and the sender 0, as the kernel shows a process outside the container; `ignore COMMAND…` makes all signals except 9 and 19 ignored and then becomes the command. Add to `tests/common/mod.rs` a type for a running listener: start it directly or through the tool, read its next signal within `TIME_MAX`, and collect all up to the marker. Test it in `tests/signals.rs` without the tool: `hear` reports each of the 62 signals once, from `send` with the sender 0 and from `send_signal` with the ID of the test, also after `ignore`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: The calls to the kernel and the shape of the code. The behaviour of the tool does not change
yet

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [X] T003 Add to `src/platform/linux.rs`: reading and setting the action of a signal with the kernel's structure (handler, flags, restorer, mask), which `reset_signal_action` then uses as well, and a descriptor for blocked signals (`signalfd4` with `SFD_CLOEXEC` and `SFD_NONBLOCK`). Setting a valid action cannot fail, so a failure is an assertion and no place for fault injection (R11); `replace_action` in `src/platform/signals.rs` follows suit. Creating the descriptor can fail and gets the new kind `signals` in `Call`, in `src/platform/mod.rs`. Unit tests first: the action of signal 34 can be read, set and reset; a blocked signal of this thread can be read from the descriptor with number, reason and sender, also one that is ignored
- [X] T004 Prepare `src/platform/signals.rs` and `src/run.rs` without changing the behaviour. In `Signals`, a mask of the signals that were ignored when the tool started replaces `original_actions`, because after the start of a program each action is either the default or "ignored"; `restore` uses it, and `was_ignored` asks for one signal. In `run.rs`, split `take_signal` as in the plan, "Deciding": what the event means for the tool, whether the command has it already, sending, and `take_late_signal` for the time after the end of the command. All existing tests pass unchanged. Run `tests/signals.rs` and `tests/terminal.rs` five times
- [X] T005 Add tests to `tests/terminal.rs` that protect what works today (FR-004, FR-006, SC-004). A command counts INT, QUIT and TSTP while Ctrl-C, Ctrl-\ and Ctrl-Z are pressed 20 times each, also in a run inside a run: exactly one signal for each key. The existing tests cannot show this: none presses Ctrl-\, the one for Ctrl-C removes its trap after the first signal, and the one for Ctrl-Z does not count. A command counts CONT and WINCH in a shell with job control: Ctrl-Z and `fg`, the same twice, `bg` and then `fg`, and STOP to the group followed by `fg`, each with as many CONT as in a direct run; for each of 8 changes of the window size, exactly 2 WINCH. The same with one run inside another: the same number of CONT, and at most 3 WINCH for each change, also if the output of the inner run goes to a file. A command whose reader has gone away gets one PIPE, from its own writing. They pass with today's version. Prove them by letting `take_signal` pass on every CONT, every WINCH of another process, and INT, QUIT and TSTP of the system for a moment: the tests for the keys, for CONT, and for WINCH in a run inside a run, must fail

**Checkpoint**: All existing tests pass. A run behaves exactly as before.

---

## Phase 3: User Story 1 - Containers stop as they should (Priority: P1) 🎯 MVP

**Goal**: INT, QUIT and TSTP from outside a container reach the command, and Ctrl-C still does so only once

**Independent Test**: Quickstart check 1, and `tests/signals.rs` with a sender that the tool cannot see

### Tests for User Story 1

- [X] T006 [US1] Add to `tests/signals.rs` (FR-002, FR-003): HUP, INT, QUIT, TERM, USR1, USR2, ALRM, TSTP, TTIN and TTOU with the sender 0 to the tool alone; the command receives each exactly once. Fails today for all except USR1, USR2, ALRM and TERM. Extend the unit test `signals_from_the_terminal_have_reached_the_command` in `src/platform/signals.rs` with a companion: events with every combination of reason (kernel, process, `SI_QUEUE`, `SI_TKILL`) and process (0, own, the command, another), and what `has_reached` says about INT, HUP and ALRM

### Implementation for User Story 1

- [X] T007 [US1] In `src/platform/signals.rs`, let only the reason decide whether the sender is `Sender::System` (R2). `Sender::Process(0)` is a process that the tool cannot see, which the comment on the type says. T006 passes, and so do the tests of Ctrl-C, Ctrl-\ and Ctrl-Z from T005 (FR-004)
- [X] T008 [US1] Work through quickstart check 1, then stop 20 containers each with INT, QUIT and TERM (SC-003): 0 of 60 are killed by force, and each exit status is that of the command. Run one interactive container (`podman run -it`) with the tool as its first program, and press Ctrl-C once: the command receives INT once

**Checkpoint**: Fault 1 is corrected. Can be published by itself.

---

## Phase 4: User Story 2 - The tool does not leave the command behind (Priority: P1)

**Goal**: No signal ends the tool while the command goes on, and a fault of the tool itself still ends it
at once

**Independent Test**: Quickstart checks 2 and 5. `tests/signals.rs` with all signals that end a program

### Tests for User Story 2

- [X] T009 [US2] Add to `tests/signals.rs` (FR-001, FR-003, FR-005, SC-001): all signals from 1 to 64 except 9 and 19, one after the other, to the tool alone; the command receives each exactly once, in 10 runs with a visible sender and 10 with the sender 0. WINCH, PIPE, CHLD and CONT are in a list of exceptions until T016. Also: once with all signals ignored at the start (FR-009, R3), which today loses every one; ten different signals and three times the same real-time signal at once, to a running tool and to one that is stopped with STOP, where all arrive. Fails today for ILL, TRAP, ABRT, BUS, FPE, SEGV, STKFLT, URG, XCPU, VTALRM, PROF, IO, PWR, SYS and 32 to 64
- [X] T010 [US2] Add to `tests/signals.rs` (FR-005, FR-008, SC-002): each of the 62 signals to a tool whose command is `sleep`, compared with a direct run: ended by which signal, suspended or not affected, no process left, right record. PIPE, which ends `sleep` as well, is an exception until T016. As in `every_signal_ends_the_tool_like_the_command`, `prlimit --core=1` keeps crash dumps away. Each of the 62 after the end of the command, while a background process keeps the output open: HUP, INT, QUIT, TERM and ABRT end the wait with the exit status of the command, and none ends the tool by the signal. The same five have no effect if they were ignored at the start. At that point, a second ABRT also stops waiting for a reader that has stopped reading, and in a shell with job control, TSTP, TTIN and TTOU suspend the tool, which ends as usual after `fg`. A signal between the installation of the handlers and the start of the command reaches the command, or ends the tool before: a new test with ABRT and 40 and the method of `early_signals_are_not_lost`
- [X] T011 [P] [US2] Add tests for faults of the tool itself (FR-007, R1), of which the first two pass today and must go on passing. The new kind of fault `crash` in `src/platform/mod.rs`, only with `fault_injection`, reads from an invalid address; `check_injected_assertion` in `src/report.rs` asks for it as well. In `tests/storage_faults.rs`: after `crash`, the tool ends by SEGV, after `assertion` by ABRT with its message, and a listener as the command has received nothing in either case. If the descriptor for blocked signals cannot be created (`signals:1:24`), the command runs without a record and with one warning, and starts with the blocked and ignored signals of the caller, as in `blocked_signals_stay_blocked`; this test fails until T012 creates the descriptor. Add `signals` to the kinds in `every_failure_is_harmless_and_reported`

### Implementation for User Story 2

- [X] T012 [US2] Receive all signals in `src/platform/signals.rs` as in `data-model.md`, "Groups of signals": "Each of the 62 signals belongs to exactly one group, from the start of the tool to its end." Handled: all others, and CHLD in any case. Read: ILL, TRAP, ABRT, BUS, FPE, SEGV and SYS, and those that were ignored when the tool started except CHLD. `install` creates pipe and descriptor before it changes anything, so that a failure leaves nothing behind. 32 to 34 get the action that the kernel has for a signal that musl has just installed (R4). While a handler runs, all signals are blocked (R10). `next` empties the pipe first, then the descriptor, and returns the same kind of event for both. `DESCRIPTORS_MAX` in `src/platform/wait.rs` becomes 9, and `src/run.rs` waits for both. `HANDLED` and its assertion in `next` go away; an assertion in `install` checks that the groups together are the 62 signals and do not overlap
- [X] T013 [US2] In `src/run.rs`, set the mask again right after the command has been started (R4). In `src/platform/signals.rs`, `stop_by` gives the stopping signal and CONT their default action and unblocks both for this moment, then restores actions and mask (R3, R7); its two paths for STOP and the other three share the code. In `src/recorder.rs`, the storage thread blocks all signals as its first step by asking the kernel (R5), and the comment on `with_all_blocked` says what is true. In `src/platform/terminal.rs`, `with_background_writes_allowed` changes the mask with `change_signal_mask` instead of musl's `pthread_sigmask`, which loses 32 to 34 (R4). Add a test to `tests/signals.rs` that reads `SigBlk` of both threads from `/proc`: the storage thread blocks all except 9 and 19, and the main thread exactly the groups that are read, also after the start of the command and with 32 to 34 ignored. Add one to `tests/terminal.rs`: all signals ignored at the start, the command calls `stty raw -echo` on its own terminal (`<&2`, because stdin is the real one), and 32, 33, 34 and 40 still arrive
- [X] T014 [US2] In `src/run.rs`, let `take_late_signal` end the wait for ABRT as well, and give signals that were ignored at the start no effect (FR-008, R9). An event of the group of faults from the system or from the tool itself stops the tool with a message through `report::stop` (R9, "When the tool ends itself"). T009 to T011 pass
- [X] T015 [US2] Work through quickstart checks 2 and 5. Try job control with TSTP, TTIN, TTOU and CONT ignored at the start as in R3, in a shell with `stty tostop`: in the background, with Ctrl-Z, and with a command that sets TSTP to its default. Add the last case to `tests/terminal.rs`

**Checkpoint**: Fault 2 is corrected. The tool can no longer be ended without the command, except by KILL.

---

## Phase 5: User Story 3 - Signals with a special meaning arrive (Priority: P2)

**Goal**: WINCH, PIPE, CHLD and CONT from other processes arrive as well, and nothing arrives more often
than before. URG already does since T012

**Independent Test**: Quickstart checks 3 and 4

### Tests for User Story 3

- [X] T016 [US3] Remove the exceptions of T009 and T010 in `tests/signals.rs`, so that all 62 signals are expected. Add: WINCH, CONT, PIPE and CHLD to a run in the background of a terminal and to one in the foreground whose window has not changed, each received once. These fail today for all four. CONT to a command that is stopped continues it, and is received once, which must pass before and after

### Implementation for User Story 3

- [X] T017 [US3] Pass on WINCH, PIPE and CHLD from other processes in `src/platform/signals.rs` and `src/run.rs` as in the table of R6: not from the command, not from the kernel, and PIPE and WINCH not from the tool itself. CHLD still makes the tool ask what happened to the command, and WINCH still makes it look at the window size, both before anything is passed on
- [X] T018 [US3] Pass on CONT in `src/run.rs` by the second rule of R7: first ask what happened to the command; if it is stopped, send CONT as before; if it has been continued since the main loop began to take signals in this pass, send nothing; otherwise pass it on if another process has sent it. T005 must still pass
- [X] T019 [US3] Do not pass on a WINCH that only repeats the news of a window size, in `src/run.rs` (R8): "Valid for 150 ms" after the kernel's own, only in the foreground. The time is the new constant `WINDOW_SIZE_NEWS_MS_MAX` in `src/limits.rs`, with a constant assertion that it is three times `TERMINAL_CHECK_INTERVAL_MS`. Tests first: `limits_are_documented_as_they_are` in `tests/limits.rs`, which forces the row from `contracts/signals.md`, "Limits", into "Fixed limits" of `specs/001-command-capture/contracts/cli.md` and "Limits" of `README.md` in the same task. A function that gets the elapsed time decides, and its unit test asks for 149, 150 and 151 ms: up to 150 ms, the signal counts as a repetition. In `tests/terminal.rs`: a WINCH 200 ms after a change of the window size is passed on. T005 and T016 pass
- [X] T020 [US3] Work through quickstart checks 3 and 4. Repeat the measurement of R8 with the finished program and the version from T001, at least 40 changes for each arrangement, and enter the numbers into `specs/008-pass-on-signals/research.md`

**Checkpoint**: All three faults are corrected, and all 62 signals arrive.

---

## Phase 6: Polish & Cross-Cutting Concerns

**Purpose**: Documentation, every supported system, and evidence for the success criteria

- [X] T021 [P] Replace and add the known limits in `README.md` and `specs/001-command-capture/contracts/cli.md` with the texts from `contracts/signals.md`, "Known limits" (FR-011, FR-012); `tests/limits.rs` compares both. Try each statement once with the finished program: `timeout` and `timeout --foreground` with a command that cleans up, `kill %1`, `setsid`, `kill -TERM -$$` and `kill -TERM 0`. Add the changes from `contracts/signals.md`, "Changes for users of earlier builds", to `CHANGELOG.md` (FR-013)
- [X] T022 [P] Bring spec 001 into line (FR-013): FR-006 in `specs/001-command-capture/spec.md` speaks of all signals and points to this spec, and R6 in `specs/001-command-capture/research.md` describes who sends what, both ways of receiving, and what is not passed on. In `specs/005-slow-disks/plan.md` and `research.md`, one sentence each: the storage process has to block all signals with the function of T013, because musl unblocks 33 and 34, and must not receive any of the 62
- [X] T023 [P] Create `tests/system/guest/hear_signals.py` for Python 3.6 and newer, with `ctypes` as in `block_signals.py`: listen as in T002, with the numbers for both architectures; start a program as the first process of a new PID namespace (`unshare` with `CLONE_NEWPID`, then `fork`) and send signals to it from outside; ignore chosen signals and then start a program. It prints what the command has received and how the program ended, for the direct run and for the tool, and gives up after 30 seconds, before the runner does
- [X] T024 Add C33 to `runner/scenarios/sessions.py` with the parts "signals 1 to 64", "from outside a container" and "ignored at the start" as in the plan, "System test". The evidence is that the direct run receives the same signals, and that the sender has the number 0 in the namespace. Let `runner/coverage.py` read the requirements of this spec, with a reason for each one that no scenario checks (FR-007, FR-008, FR-010 to FR-013). C11 checks FR-004 and FR-006, which are added to its row in spec 002 and to its `checks` in `runner/scenarios/interactive.py`. C33 checks FR-001 to FR-003, FR-005, FR-009 and FR-014. Add C33 to the tables in `specs/002-linux-system-tests/spec.md` and `contracts/scenarios.md`, "`C01` to `C33`" to `data-model.md` there, and create `tests/system/COVERAGE.md` again. Run it on all 11 x86_64 systems. **Look at AlmaLinux 8 first**, with the oldest kernel (4.18) and Python 3.6
- [X] T025 Create `tests/system/broken/outside_taken_for_terminal.patch`, which takes a sender with the number 0 for the kernel, as before T007 (C33, 008/FR-002). Adapt `signal_not_passed_on.patch` to the new code, with the same fault. SC-003 in `specs/002-linux-system-tests/spec.md` and the file list in `plan.md` there speak of seven versions, but there are eight: name all nine, also that of spec 006. `tests/system/check_detection` must detect both, and all other patches must still fit
- [X] T026 Run all parts of `tests/check` (style, tests, alpine, tools) on the developer's computer, and `portability` and `performance` with a release build (SC-005). Run `tests/signals.rs` and `tests/terminal.rs` 20 times on two busy processors, as on GitHub: no failure. Explain every one that occurs
- [X] T027 Compare the time for `true` with the version from T001, in turns, 1,500 runs each: at most 1 ms more (SC-006). Enter time, system calls, memory and size of the program into `plan.md` and `research.md` (R11) of this feature, replacing those of the prototype
- [X] T028 Run the complete system tests, `tests/system/run`, once on x86_64 (SC-007). They need the whole computer for about 27 minutes, so tell the requester before. Then run C26 and C33 on the two emulated aarch64 systems, because nothing of this has been tried on ARM. Explain and correct every failure. A correction of `src/` or of a scenario means that the complete run is repeated
- [X] T029 Compare `README.md`, `cli.md`, `CHANGELOG.md` and `contracts/signals.md` with the finished program. Go through all requirements and success criteria of `spec.md` once more, and report to the requester, including what only the ARM job on GitHub can show

---

## Dependencies & Execution Order

### Phases

```text
Setup (T001–T002) → Foundation (T003–T005) → US1 (T006–T008) → US2 (T009–T015) → US3 (T016–T020)
    → Polish (T021–T029)
```

- **US1** needs only the foundation. It is the smallest change and useful by itself.
- **US2** does not need US1, but T009 also sends from outside, which needs T007.
- **US3** needs US2: PIPE, CHLD, WINCH and CONT that were ignored at the start arrive through the descriptor
  of T012, and `stop_by` of T013 keeps CONT from arriving twice.
- **Polish** needs all stories.

### Within the phases

- Foundation: T003 → T004 → T005. T005 needs T002, and its proof changes `src/run.rs` like T004.
- US1: T006 → T007 → T008.
- US2: T009 → T010, and T011 beside them. Then T012 → T013 → T014 → T015.
- US3: T016 → T017 → T018 → T019 → T020.
- Polish: T023 → T024 → T025. T026 to T029 come last, in this order.
- T017, T018 and T019 change `src/run.rs`. T009, T010, T013 and T016 change `tests/signals.rs`. One after
  the other.
- T019 and T021 change `README.md` and `cli.md`. One after the other.

### Parallel Opportunities

| Phase | At the same time |
|-------|------------------|
| Setup | T001 beside T002 |
| US2 | T011 beside T009 and T010 |
| Polish | T021, T022 and T023, which are in different files |

The foundation, US1 and US3 have none: their tasks change the same files.

Runs of the system tests (T024, T025, T028) and the measurements (T020, T026, T027) use the whole computer.
Only one of them can run at a time.

## Parallel Example: User Story 2

```text
Task: "All signals, and how runs end, in tests/signals.rs"                (T009, then T010)
Task: "Faults of the tool itself in tests/storage_faults.rs"              (T011)
```

## Implementation Strategy

### MVP First (User Story 1)

1. Setup and foundation (T001 to T005). Nothing changes for users, and what must not change is protected.
2. User Story 1 (T006 to T008). **Stop and check**: does a container stop, and does Ctrl-C arrive once?

### Incremental Delivery

1. US2 is the largest part, with the second way of receiving signals.
2. US3 adds the rules for the four signals that the tool needs for itself.
3. One complete run of the system tests comes last. Ten are not needed.

## Notes

- After each phase, report the results to the requester, including faults found in the tool.
- The prototype behind `research.md` is not part of the project. It shows that the design works, and does
  not replace a test.
- Spec 005 is planned but not built. If it is built first, T009 and T013 also cover its storage process.
