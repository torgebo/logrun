# Feature Specification: Linux Support Without glibc

**Feature Branch**: `003-drop-glibc`

**Created**: 2026-12-27

**Status**: Draft

**Input**: User description: "Drop reliance on glibc for wider linux support. Check that SQLite can be compiled / used without it. Ensure all tests pass under musl."

In this document, "the tool" is `logrun`, and "spec 001" is [Transparent Command Capture](../001-command-capture/spec.md) together with its contracts. Requirements of spec 001 are written as 001/FR-004. glibc and musl are two versions of the C library, the system component that most Linux programs need in order to start. Most distributions ship glibc, and some, such as Alpine, ship musl.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Run the tool on any Linux system (Priority: P1)

A developer copies the tool to a computer or container and uses it there. It does not matter which distribution it is, how old it is, or whether it has glibc.

**Why this priority**: This is the purpose of the feature. Today the program file starts only on systems whose glibc is at least as new as the one it was built for: it starts neither on Alpine nor on Debian 11.

**Independent Test**: Copy one program file to fresh installations of Alpine, an old and a new glibc system. Run a command through it on each, and compare output, outcome and record with a direct run.

**Acceptance Scenarios**:

1. **Given** a fresh Alpine system without additional packages, **When** a command is run through the tool, **Then** its output and exit code are the same as in a direct run, and there is a complete record.
2. **Given** a system whose glibc is older than that of the computer on which the tool was built, **When** the same program file is used there, **Then** the same holds.
3. **Given** an environment that contains only the tool and one program, without any C library, **When** the program is run through the tool, **Then** it runs and is recorded.

---

### User Story 2 - Trust the tool as much as before (Priority: P1)

A developer changes the tool and wants to know that it still follows spec 001. They run the existing tests against the program that users get, on their own computer and on a system that has only musl. All tests pass on both.

**Why this priority**: The C library takes part in everything the tool promises: signals, terminals, starting programs and storage. Without the tests, wider support would only be a claim.

**Independent Test**: Run the complete test suite with the documented commands on a glibc system and on Alpine. Then break the tool deliberately and check that the tests report it on both.

**Acceptance Scenarios**:

1. **Given** a glibc system, **When** the developer enters the documented test commands, **Then** the tests check the program without glibc, and all pass.
2. **Given** an Alpine system with the programs that the tests need, **When** the developer enters the same commands, **Then** all tests pass there too.
3. **Given** a program that a test needs is missing, **When** the tests run, **Then** the result names the test and the program and does not count the test as passed.
4. **Given** the performance tests, **When** they run against the program without glibc, **Then** all targets of spec 001 are met.

---

### User Story 3 - Update without noticing (Priority: P2)

Someone who already uses the tool replaces it with the new version. Their store, settings and queries keep working, and the records look the same as before.

**Why this priority**: Nobody may lose records because of a change they cannot see. It ranks below the first two stories because the format of the store does not change.

**Independent Test**: Create a store with the previous version, add runs with the new one, also while the previous one is still running, and run the documented queries.

**Acceptance Scenarios**:

1. **Given** a store written by the previous version, **When** the new version records a run, **Then** old and new records can be read with the documented queries.
2. **Given** a long run with the previous version, **When** the new version is used at the same time with the same store, **Then** both runs are recorded completely.
3. **Given** a command that is killed by a signal, for any signal that can kill a program, **When** it is run with either version, **Then** both records contain the same signal number and signal name.

---

### User Story 4 - Build the tool from its source (Priority: P3)

A developer has a fresh copy of the project and wants to build the program that runs everywhere. The documentation names the required software and one command.

**Why this priority**: Without it, only people who know the build system in detail could produce the program. One person can do this for all others, so it ranks last.

**Independent Test**: Follow the documentation on a fresh glibc system and a fresh Alpine system, and copy each result to the other system.

**Acceptance Scenarios**:

1. **Given** a fresh glibc system with the documented software, **When** the developer enters the documented command, **Then** the result also runs on Alpine.
2. **Given** a fresh Alpine system with the documented software, **When** the developer enters the documented command, **Then** the result also runs on a glibc system.
3. **Given** required software is missing, **When** the developer builds the tool, **Then** the build stops with an error. It does not silently produce a program that needs glibc.

### Edge Cases

- **Signals with different names**: glibc and musl give the name `SIGRTMIN` to different numbers (34 and 35). The tool keeps the names it has used so far, so a signal is called the same in every record.
- **Errors with different texts**: the C library supplies texts such as "Permission denied", and some differ between glibc and musl. For numbers it does not know, musl gives a text without the number. The message must still contain the number then.
- **Settings for dynamically linked programs**: variables such as `LD_PRELOAD` no longer change the tool itself. The command still inherits them and behaves as in a direct run.
- **Commands that need glibc**: the tool runs them as before. It does not matter that the tool and its command use different C libraries.
- **Small systems**: on Alpine, one program often stands for many commands and behaves differently from the usual one. Tests must not fail because of that, and must not pass without having tested anything.
- **`sh` or other programs exist in only one folder**: tests that make single system calls fail must expect that the command is then not found, as in a direct run.
- **Signals that the C library reserves**: glibc keeps the signals 32 and 33 for itself, and musl also 34. A command can still be killed by them, or be started with them blocked. The tool must then behave as in a direct run.
- **Busy computer**: two tests failed once each in the first run under musl. [research.md](./research.md) (R8) shows that they expect a fast disk and fail with glibc too if it is slow. Tests must not depend on that.

## Requirements *(mandatory)*

### Functional Requirements

**The program**

- **FR-001**: The released program MUST start and work without a C library or any other library installed on the system.
- **FR-002**: For each architecture there MUST be one program file for all Linux systems. There MUST NOT be separate files for different distributions.
- **FR-003**: The database MUST be part of the program file, in the same version and with the same settings, limits and safety against power failures as before.
- **FR-004**: The program MUST be available for x86_64 and aarch64.
- **FR-005**: An automated check MUST fail if the released program needs glibc or any other library of the system.

**Behaviour**

- **FR-006**: All requirements of spec 001 MUST hold unchanged on systems with and without glibc.
- **FR-007**: Records MUST NOT depend on the C library: the same signal MUST have the same number and name on every system, and the names used so far MUST stay.
- **FR-008**: Messages about system errors MUST describe the problem in words. If the system has no description, they MUST contain the error number. The wording may differ from that of earlier versions.
- **FR-009**: Stores of the previous version MUST be usable without conversion, also while the previous version is still running.

**Tests**

- **FR-010**: The complete test suite, including fault injection and performance tests, MUST pass against the program without glibc, both on a glibc system and on a system that has only musl.
- **FR-011**: The documented test commands MUST test the program without glibc by default, so that developers test what users get.
- **FR-012**: A test MAY be changed only if its expectation depends on the C library, on programs of one distribution, or on a speed that spec 001 does not promise. It MUST check at least as much afterwards as before. If a test shows a fault in the tool, the tool MUST be corrected.
- **FR-013**: A test that cannot run because a program is missing MUST be reported as not run, with the name of the program. The documentation MUST list the programs that a complete run needs.

**Building and documentation**

- **FR-014**: One documented command MUST build the released program on glibc systems and on Alpine. If something is missing, the build MUST fail and not fall back to glibc.
- **FR-015**: The documentation MUST say on which systems the program runs, how to build and test it, and which behaviour has changed for users.
- **FR-016**: The licence texts of all components that become part of the program file MUST be available to its users.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The same program file runs and records a command on Alpine, on the oldest and newest maintained versions of Debian and of a Red Hat-compatible distribution, and in an environment without any C library. Nothing has to be installed on any of them.
- **SC-002**: All 146 functional tests and 7 performance tests that exist today pass on a glibc system and on Alpine, in 10 out of 10 complete runs on each. None of them is left out.
- **SC-003**: The performance and memory targets of spec 001 (001/SC-002 to SC-005 and SC-009) are met on x86_64.
- **SC-004**: In 100 pairs of simultaneous runs of the previous and the new version with the same store, all 200 records are complete, and the store passes the database's own integrity check.
- **SC-005**: For all 64 signal numbers, the recorded name is the same as in the previous version.
- **SC-006**: A developer who has the documented software installed gets from a fresh copy of the project to the finished program with one command, on a glibc system and on Alpine.
- **SC-007**: The program file for x86_64 is at most 4 MB in size.

## Assumptions

**Constraints set by the requester (inputs to planning)**

- The C library that replaces glibc is musl.
- SQLite stays the database.

**Checked while writing this specification**

The unchanged source code of commit `2f65b53` was built on Alpine 3.25.1 and tested on x86_64 with musl 1.2.5, which Rust links into the program, and, for comparison, with glibc 2.39 (Ubuntu 24.04). Planning has added to these results: see [research.md](./research.md).

- **SQLite works without glibc.** The bundled source code compiles with musl unchanged, and the finished program needs no library of the system. All tests of the store and of storage failures passed at least once.
- **The program starts where today's does not.** The same file ran and recorded a command on Alpine and on Debian 11.
- **Two tests fail because of musl**, on every system:
  - `signal_names_match_the_numbers`: `SIGRTMIN` is a different number (FR-007). The tool itself records the same names as before, but the test compares them with the C library.
  - `system_errors_have_a_description`: the number is missing for unknown errors. This is a fault in the tool (FR-008).
- **Four more tests fail only on Alpine**, because they expect other versions of system programs:
  - `commands_may_start_with_a_dash` and `a_crash_is_passed_on_without_a_second_dump` run `echo` and `sh` under another name, which programs that stand for many commands do not allow.
  - `full_screen_programs_react_to_single_keys` starts `vi` with an option that Alpine's version does not have.
  - `every_failure_is_harmless_and_reported` expects `sh` in more than one folder. Depending on `PATH`, it also passed.
- **Two tests failed once each** in the first musl run on Ubuntu, while other tests were running: `a_failed_sync_during_the_run_does_not_stop_it` and `arrival_order_covers_both_streams`. They passed in 15 out of 15 repetitions alone and in 4 out of 4 under load. With glibc they did not fail at first. Planning found the cause, which has nothing to do with musl (R8).
- **All 7 performance tests pass**, in one run for each version. Most results are close to those with glibc: 1.86 ms instead of 1.90 ms for a short command, 14.4 MiB instead of 16.2 MiB of memory for 10 GB of output. Two were slower: eight parallel runs took 1.85 s instead of 1.57 s, and runs in a full store 118 ms instead of 83 ms (median).
- **The tests do not show everything.** Planning found two more faults in the tool that no test covers: it crashes if a command is killed by a signal that the C library reserves (R4), and the diagnostic of a failed assertion can be replaced by a misleading one (R6). Both also occur with glibc.
- **Old and new version can share a store.** 100 simultaneous runs of each gave 200 complete records.
- **The file is 3.1 MB** in size, compared with 2.8 MB today.
- **aarch64 was only built, not run**, and with a substitute compiler. Whether the tests pass there is open.

**Defaults chosen for this specification**

- Only the program without glibc is released and supported. The source code may still be built with glibc, but this is neither documented nor tested as a release.
- "Any Linux system" means x86_64 and aarch64 systems whose supplier still maintains them. Other architectures are out of scope.
- The list of supported distributions and automatic tests on complete systems belong to [Linux System Tests](../002-linux-system-tests/spec.md). This feature removes the technical obstacle behind the open question in its FR-009 and provides the program file that its FR-010 requires. It should therefore be finished first.
- On aarch64, the tests run on a real processor before the first release for it, as the constitution requires. Spec 007 does this on GitHub's machines, for every change (007/FR-006) and with the finished files before every release (007/FR-007). Until then, a successful build is enough for this feature.
- Prebuilt downloads and packages for distributions are out of scope. The project is not published yet.
- macOS stays out of scope, as in spec 001. Nothing in this feature may rule it out.
