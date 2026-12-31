# Feature Specification: Linux System Tests

**Feature Branch**: `002-linux-system-tests`

**Created**: 2026-12-27

**Status**: Draft

**Input**: User description: "Add nix tests for differenet linux operating systems and (if possible) architectures. Focus on integration tests on corner cases that follow the spec."

**Updated**: 2026-12-27, after [Linux Support Without glibc](../003-drop-glibc/spec.md) was finished. User description: "Update/rerun spec 002 for current state and muslc implementation. Nix is now installed."

In this document, "the tool" is `logrun`, "spec 001" is [Transparent Command Capture](../001-command-capture/spec.md) together with its contracts, and "spec 003" is [Linux Support Without glibc](../003-drop-glibc/spec.md). Their requirements are written as 001/FR-004 and 003/FR-001. glibc and musl are two versions of the C library, which most Linux programs need in order to start. The tool contains musl, so the same program file is meant to run on every Linux system of one architecture.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - See whether the tool works on every supported Linux system (Priority: P1)

A developer changes the tool and wants to know whether it still works on the Linux systems its users have. They enter one command. It starts each system as a complete machine of its own, runs the tool there, and shows for each system which scenarios passed.

**Why this priority**: The documentation promises that one program file runs on every maintained Linux system. So far it has only been tried on one computer: on its own system and in containers with three other distributions. A container uses the kernel of the computer it runs on, so the tool has never met an older kernel, or another system's service manager, security rules or disk. The other stories need the test systems that this one provides, and it is already useful with only the basic scenario (C25).

**Independent Test**: Run the command with only the basic scenario. Check that every system reports a result, then repeat with a deliberately broken tool and check that it is reported as failed.

**Acceptance Scenarios**:

1. **Given** a fresh copy of the project, **When** the developer enters the documented command, **Then** all supported systems are tested and a summary shows the result of each scenario on each system.
2. **Given** a tool that returns a wrong exit code, **When** the tests run, **Then** the command fails and names the scenario, the system, the violated requirement, and the expected and actual result.
3. **Given** a failure on one system, **When** the developer selects only that scenario and system, **Then** only that one runs, and the developer can also open the same system and try commands by hand.
4. **Given** a system that cannot be started, **When** the tests run, **Then** its scenarios are reported as not run with the reason, and the command as a whole fails.
5. **Given** a program file that the developer wants to pass on, **When** they name it in the command, **Then** exactly this file is tested on all systems, and the result identifies it.
6. **Given** a computer on which the tests may not use the hardware support for virtual machines, **When** the developer enters the command, **Then** it stops at once and says what is missing and how to set it up.

---

### User Story 2 - Real storage trouble and power failures (Priority: P1)

The tool promises that storage trouble never breaks a command. The developer wants to see this hold when a disk is really full, reports errors, hangs or loses power, and not only when the tool simulates such failures inside itself.

**Why this priority**: This promise decides whether people leave the tool in place. A real disk behaves differently from a simulated failure, and spec 001's statement about power failures has never been tested. The work on spec 003 has also shown that a busy disk can change what the tool does, and some existing tests now keep their store in memory to avoid that.

**Independent Test**: On one system, run commands through the tool while its disk is brought into each of these states. Compare output and outcome with a direct run and inspect the store afterwards.

**Acceptance Scenarios**:

1. **Given** a store on a disk with little space left, **When** a command prints more than fits, **Then** all of its output and its own outcome reach the caller, one warning appears, and the record is not shown as complete.
2. **Given** a disk that starts to report write errors during a run, **When** the command goes on, **Then** the same holds as for the full disk.
3. **Given** a disk that stops responding during a run and recovers later, **When** the command ends, **Then** the output was held up for at most the allowed waiting time, the record is either complete or marked as incomplete, and the tool ended at the latest when the disk responded again.
4. **Given** a store with finished runs and one run in progress, **When** the machine loses power and starts again, **Then** the store opens normally, the runs that were safely stored before are unchanged, the interrupted run is not shown as complete, and new runs are recorded.
5. **Given** a very slow disk and a store that has reached its size limit, **When** more runs are recorded and the disk is fast again later, **Then** no output was held up for more than the allowed waiting time, each run ended at the latest when the disk had finished the save in progress, and the store fits its limit again after later runs.

---

### User Story 3 - Sessions, services, users and restricted environments (Priority: P2)

People use the tool in places other than a developer's terminal: in services, remote logins, containers, and accounts with few rights. The developer wants to know that signals, terminals and permissions behave there as spec 001 says.

**Why this priority**: Systems differ most in these areas, for example in their service managers, shells and security rules. It ranks below storage because most of the behaviour has already been tested on Ubuntu and on Alpine.

**Independent Test**: On one system, run the tool as a service, in a remote login that breaks off, as two different users, and in a container without terminals. Compare each with a direct run.

**Acceptance Scenarios**:

1. **Given** a command that runs through the tool as a system service, **When** the service is stopped, **Then** the command ends as it would without the tool, the service manager sees the same outcome, and no process is left behind.
2. **Given** a command in a remote login, **When** the connection breaks off, **Then** the command receives the hang-up as in a direct run, and the record is completed.
3. **Given** two users on one machine, **When** both use the tool, **Then** each has a store of their own and neither can read the other's.
4. **Given** an environment in which output cannot be captured, **When** a command is run through the tool, **Then** the tool warns once and the command runs normally.
5. **Given** a run in progress, **When** the system clock is set back by one hour, **Then** the recorded duration is still correct.
6. **Given** a system with glibc and one with musl, **When** a command is killed by the same signal on both, **Then** the caller sees that signal, and both records contain the same signal number and name.

---

### User Story 4 - Other processor architectures (Priority: P3)

The documentation promises that the tool runs on ARM computers (aarch64) too. The developer wants to test this without owning one, and to run the same tests on a real ARM computer when one is available.

**Why this priority**: The request asks for this "if possible". It is possible by emulation, but slow, and emulation cannot confirm speed or timing. Until now, only a few single commands have been tried in an emulator, never a complete system.

**Independent Test**: On an x86_64 computer, run the scenarios for one emulated ARM system and check that the result names the architecture and says that it was emulated.

**Acceptance Scenarios**:

1. **Given** an x86_64 computer, **When** the developer asks for the ARM tests, **Then** the scenarios run on an emulated ARM system and the results are marked as emulated.
2. **Given** an ARM computer, **When** the developer enters the same command as on x86_64, **Then** the scenarios run there without emulation.
3. **Given** a store written on one architecture, **When** it is copied to the other, **Then** its records read the same there, and new runs can be added.

### Edge Cases

- **Failure did not occur**: if a scenario needs, for example, a full disk and the disk did not fill up, the scenario fails. It must not pass without having tested anything.
- **Old kernel lacks a function that the tool uses**: the tool must handle that as spec 001 says or do without the function. It must not fail where a direct run works. FR-018 applies.
- **Disk never responds again**: the operating system may not let a program end while one of its writes is stuck. The tool then ends only when the disk responds again. On a very slow disk, it ends only when the save in progress is finished. The requester has accepted both as one known limit on 27 December 2026. The scenario checks that the output, the warning and the outcome are still right.
- **Disk fails, but the system does not tell the tool**: some systems report the failure only when a program waits for its data to reach the disk. The tool then ends without a warning. The requester has accepted this as a known limit on 29 December 2026, until spec 005 corrects it. The scenario uses a run in which the tool waits for the disk.
- **Service manager signals the tool and the command at the same time**: the command may receive the stop request twice, once directly and once from the tool. This is a documented known limit. The scenario checks that the service ends as in a direct run.
- **System has no suitable database client**: the documented queries need a client that some systems do not ship (version 3.37 or newer). This is a listed exclusion for that system, not a silent pass.
- **Computer without hardware support for virtual machines, or without permission to use it**: the tests say so at the start. Without this check they would run in emulation, many times slower, and appear to hang.
- **Too little free disk space or memory on the developer's computer**: the tests say so at the start and do not fill the disk.
- **Scenario hangs**: it is ended at its time limit and reported as failed, and the other scenarios go on.
- **Developer's computer is busy**: scenarios wait for events and not for fixed times wherever spec 001 gives no time limit.
- **Supplier withdraws a system image**: the tests name the missing image. Images that were already downloaded keep working.
- **Supplier stops maintaining a version**: the tests keep running with it until a developer changes the list of systems.

## Requirements *(mandatory)*

### Functional Requirements

**Running the tests**

- **FR-001**: One documented command MUST run all scenarios on all supported systems for the architecture of the computer. Developers MUST be able to select single systems, scenarios and architectures.
- **FR-002**: Each scenario MUST start from a fresh system, so that neither earlier scenarios nor their order can affect it.
- **FR-003**: The tests MUST NOT need administrator rights on the developer's computer once the required software is installed and set up. The documentation MUST describe this one-time setup. The tests MUST NOT change anything there except their own build and download folders. In particular, they MUST NOT touch the developer's own store.
- **FR-004**: All system images and programs used by the tests MUST have fixed versions and be verified after download. The scenarios themselves MUST run without internet access.
- **FR-019**: Before the first scenario, the tests MUST check that they can use the hardware support for virtual machines and that there is enough free memory and disk space. If not, they MUST stop, name what is missing and say how to provide it. They MUST NOT switch to emulation unless the developer has asked for another architecture.
- **FR-022**: During downloads, the command MUST show a progress bar with the name, the finished part, the total size and the speed. An interrupted download MUST continue where it stopped.
- **FR-005**: The result MUST show each scenario on each system as passed, failed or not run, with a reason for the last two. The command MUST succeed only if every selected scenario passed or is a listed exclusion (FR-016).
- **FR-006**: A failure report MUST contain the system, the scenario, the violated requirement, the expected and actual result, and the messages of the system. Developers MUST be able to open the same system and enter commands there.
- **FR-007**: Each scenario MUST have a time limit, after which it counts as failed.
- **FR-008**: The existing tests MUST keep working without the additional software that the system tests need.

**Program file, systems and architectures**

- **FR-009**: On x86_64, the tests MUST cover the oldest and the newest maintained version of the first four distributions in the table below, and the newest version of the others. "Maintained" means that the supplier publishes security updates for everyone free of charge. In December 2026 these are 11 systems.
- **FR-010**: On all systems of one architecture, the tests MUST use the same program file. It MUST be made from the same source, component versions and settings as the documented release build, without any means to simulate failures. It MUST run on a standard installation of each system without further packages.
- **FR-020**: Developers MUST be able to test a program file that they have already built. Each result MUST identify the tested file by its version and checksum, so that the file they pass on is known to be the one that was tested.
- **FR-011**: The security rules that a system enables by default MUST stay enabled during the tests.
- **FR-012**: The tests MUST cover aarch64 on at least two of the supported systems: one with musl, and one with glibc that offers memory pages of 64 KiB (C24). They MUST run by emulation on an x86_64 computer and without emulation on an ARM computer.
- **FR-013**: Emulated results MUST be marked as such. Speed and time limits of spec 001 MUST NOT be judged in emulation. Before a release for aarch64, all tests that need no virtual machine have to pass on a real ARM processor, and speed and memory use have to be measured there. For the scenarios of this specification, an emulated run is then enough ([spec 007](../007-github-ci-releases/spec.md), FR-007).
- **FR-021**: The documentation of the tool MUST name the systems and versions on which it is tested.

| Distribution | Oldest maintained | Newest | What it adds |
|--------------|-------------------|--------|--------------|
| Debian | 12 | 13 | Basis of many other distributions |
| Ubuntu (versions with long-term support) | 22.04 | 26.04 | Its own security rules and collection of crash dumps |
| AlmaLinux, for all Red Hat-compatible systems | 8 | 10 | The oldest kernel (4.18), strict security rules, another file system |
| Alpine | 3.22 | 3.25 | musl as the C library, small versions of the basic commands, another service manager |
| Fedora | not tested | 45 | The newest kernel and programs |
| openSUSE Leap | not tested | 16.1 | Btrfs as the file system |
| NixOS | not tested | 26.11 | Programs and libraries are not in the usual folders |

**Scenarios**

- **FR-014**: The tests MUST contain a scenario for each corner case in the table below. On x86_64 each one MUST run on every supported system, unless the table says otherwise.
- **FR-015**: The expected result of each scenario MUST come from spec 001 or spec 003. Where these say "as in a direct run", the scenario MUST run the command directly on the same system and compare. The documented known limits of the tool belong to the expected result, and a scenario that meets one MUST check that the tool stays within it.
- **FR-016**: An overview MUST show which scenarios check which requirement of spec 001 and which of the requirements for the program and its behaviour in spec 003 (003/FR-001 to FR-009). It MUST list, with reasons, requirements without a scenario and scenarios excluded on a system or architecture.
- **FR-017**: Failures MUST be real: the disk is full, the machine loses power, the process is killed by the system. Each scenario MUST confirm that its condition occurred and fail otherwise.
- **FR-018**: If a scenario shows that the tool does not follow spec 001 or spec 003, the tool MUST be corrected. If that is not possible or not sensible, the requester decides whether to change the specification or document a known limit. A scenario MUST NOT be weakened to make it pass.

**Corner cases**

| ID | Corner case | Checks |
|----|-------------|--------|
| C01 | Disk fills up during a run, or the user's disk quota is used up | 001/FR-017, FR-021 |
| C02 | Store on a read-only file system, or in a folder the user may not write to | 001/FR-021, 003/FR-008 |
| C03 | Disk reports errors in the middle of a run | 001/FR-017, FR-021, 003/FR-008 |
| C04 | Disk stops responding, for less and for more than the allowed waiting time | 001/FR-017, FR-022 |
| C05 | Machine loses power with one run in progress and others finished | 001/FR-017, assumption on power failures, 003/FR-003 |
| C06 | Store on each file system that a supported system uses by default, and in memory | 001/FR-018, FR-020 |
| C07 | 100 first-ever runs at the same moment on a fresh system | 001/FR-020, SC-002 |
| C08 | Memory runs out, and the system kills first the command and, in a second run, the tool | 001/FR-004, FR-015 |
| C09 | Tool runs in a service that ends by itself, fails, or is stopped | 001/FR-003, FR-004, FR-006 |
| C10 | Remote login breaks off during a run | 001/FR-006, FR-012 |
| C11 | Interrupt, suspend, resume, window size and hidden input on the system's own console, in a remote login and in a terminal multiplexer | 001/FR-006, FR-009, 008/FR-004, FR-006 |
| C12 | Pager and editors in the versions the system supplies | 001/FR-009, edge case on full-screen programs |
| C13 | Loops, pipelines and exit codes in the common shells the system supplies, including its default shell | 001/FR-002, FR-004, FR-005, FR-007 |
| C14 | Command crashes while the system collects crash dumps: exactly one dump, from the command | 001/FR-004 |
| C15 | Two users, with file permissions set to be open by default | 001/FR-018, FR-019 |
| C16 | Tool runs with another user's rights, or in an account without a home folder | 001/FR-018, FR-021 |
| C17 | Program on a file system that does not allow execution | 001/FR-005, FR-012 |
| C18 | Container or isolated environment without terminals or without process information, with the security rules that the system's container software sets by default | 001/FR-009, edge case on output that cannot be captured |
| C19 | Low limits for open files, processes and memory | 001/FR-024, FR-025, edge case on output that cannot be captured |
| C20 | System clock is set forwards and backwards during a run | 001/FR-013, edge case on clock changes |
| C21 | Arguments, folders and output that are not valid text, under different language settings | 001/FR-001, FR-013, FR-014 |
| C22 | Documented queries with the database client the system supplies, also those for environment variables and their removal | 001/FR-023, SC-008, 004/FR-012, 006/FR-011, FR-019 |
| C23 | Store written on one system or architecture, then read and continued on another | 001/FR-023 |
| C24 | Memory pages of 64 KiB instead of 4 KiB (aarch64 only, where a system offers them) | 001/FR-024 |
| C25 | Basic scenario: input, both output streams, exit code, signal and record, on a standard installation and in an environment that contains nothing but the tool and one program | 001/FR-002 to FR-004, FR-012, FR-013, 003/FR-001, FR-002 |
| C26 | Command killed by each signal that can end a program, including 32 to 34, which C libraries reserve, and command started with these three blocked | 001/FR-004, FR-013, 003/FR-006, FR-007 |
| C27 | Command that uses the system's own C library, with a loader variable such as `LD_PRELOAD` set: it affects the command as in a direct run, and not the tool | 001/FR-002, 003/FR-001, FR-006 |
| C28 | Very slow disk while the store is at its size limit | 001/FR-022, FR-026, known limit on slow disks |
| C29 | Working directory in a Git repository in each of its usual states, in a submodule, and in the repository of another user, with the supplier's Git and without it, with `--no-git`, and in a service with restricted system calls | 004/FR-001 to FR-003, FR-005, FR-007, FR-009, FR-010, FR-015 to FR-017 |
| C30 | Store of the first version, before Git information and environment variables could be recorded, used by 100 runs at once, one of which is killed. Every second one records its environment | 001/FR-020, 004/FR-013, 006/FR-017 |
| C31 | Working directory in a repository on a disk that stops responding | 004/FR-008 |
| C32 | Environment variables recorded with `--record-env`: as usual, with unusual entries, with bytes that are not text, and together with `--no-git`. Then without the flag | 006/FR-001, FR-002, FR-005, FR-007, FR-008, FR-012, FR-013, FR-021 |
| C33 | Every signal sent to the tool alone, signals from outside the container, and signals that were ignored when the tool started | 008/FR-001 to FR-003, FR-005, FR-009, FR-014 |

### Key Entities

- **Test system**: one Linux distribution in one version on one architecture, either emulated or not. Has a fixed image and a list of its default settings that matter here (kernel, C library, file system, shell, service manager, security rules).
- **Program file**: the tool as users get it, one file per architecture. Identified by version and checksum.
- **Scenario**: one corner case with its preparation, its action, the requirement it checks and the expected result.
- **Result**: the outcome of one scenario on one test system with one program file: passed, failed or not run, with the reason and collected messages.
- **Coverage overview**: links requirements of spec 001 and spec 003 to scenarios and lists the exclusions with their reasons.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On x86_64, all corner cases pass on every supported system, apart from exclusions that the requester has approved.
- **SC-002**: Ten complete runs in a row on x86_64 give the same results.
- **SC-003**: Five deliberately broken versions of the tool (changed output, wrong exit code, signal not passed on, missing record, cut-off record shown as complete) are all detected, and so are four more: two for Git information (programs of the repository started, unknown state recorded as unchanged), one for environment variables (recorded without the flag) and one for signals (sender outside the container taken for the terminal).
- **SC-004**: Once all images have been downloaded, a complete x86_64 run takes at most 60 minutes on a computer with 8 processor cores, the basic scenario on all systems at most 5 minutes, and one scenario on one system at most 3 minutes.
- **SC-005**: On an emulated aarch64 system, all scenarios that do not depend on timing pass, within 2 hours.
- **SC-006**: Every functional requirement of spec 001, and each of 003/FR-001 to FR-009, is either checked by at least one scenario or listed with a reason why not.
- **SC-007**: A developer who has the required software installed and set up gets from a fresh copy of the project to the first result with one command, using only the documentation.
- **SC-008**: After a complete run, the developer's own store and settings are unchanged, and no test process is still running.
- **SC-009**: If the tests cannot use the hardware support for virtual machines, the developer sees the reason and the remedy within 10 seconds.

## Assumptions

**Constraints set by the requester (inputs to planning)**

- The tests are defined and run with Nix.
- The focus is on integration tests of corner cases. Unit tests and the existing tests of single functions stay as they are.
- The program under test is the one from spec 003, which contains musl. Programs that use glibc are not tested.

**Checked while updating this specification**

On the developer's computer (x86_64, 8 processor cores, 30 GB of memory, Ubuntu 24.04), at commit `28d4499`:

- **The program file that FR-010 needs exists.** It has 2.9 MB and needs no library. It ran in containers with Alpine 3.25, Debian 12 and 13, and AlmaLinux 8 and 10. All 164 functional and 7 performance tests passed in 10 of 10 runs, on Ubuntu 24.04 and in a container with Alpine 3.25.
- **All of this used the same kernel, version 7.0.** AlmaLinux 8 has version 4.18. Planning has since shown that the tool works there ([research.md](./research.md#trial)).
- **Nix 2.36.1 is installed and works, but its builds cannot use the hardware support for virtual machines.** Nix reports the support as available, and the device `/dev/kvm` is there. The accounts under which Nix builds have no permission to use it, while the developer's own account does. Without a one-time change by an administrator, or another way to start the tests, they would run in slow emulation (FR-019). Planning has chosen the second: the tests run with the developer's rights ([research.md](./research.md), R1).
- **Nix is set to do one task at a time.** SC-004 needs several test systems at once.
- **Enough space**: 122 GB of disk space are free, and about 26 GB of memory.
- **aarch64**: output, exit code and two signals were right when single commands ran in an emulator. The documented build creates the aarch64 file only on an ARM computer. On x86_64, it has been built only in a container, for that check.
- **Versions in the table of FR-009** come from the published maintenance dates. Free maintenance of Debian 11 ended in August 2026.

**Defaults chosen for this specification**

- The first version of this specification left open which systems to support. Spec 003 has removed the technical obstacle, and the documentation now promises every maintained Linux system. The oldest and the newest versions are tested because versions in between rarely differ from both. Fedora, openSUSE and NixOS are tested in one version each, because each of their versions is maintained for two years at most.
- Distributions without fixed versions, such as Arch Linux, are not tested, because of FR-004. Fedora stands for systems with very new programs.
- Test systems are complete virtual machines, because older kernels, power failures, full disks, service managers and clock changes need a whole system. Containers are used only as an environment inside such a machine (C18).
- The list of systems is changed deliberately and not automatically, for example when Ubuntu 22.04 is no longer maintained from mid-2027.
- The architectures are x86_64 and aarch64, as promised in the documentation. Others are out of scope.
- The aarch64 file for the emulated tests may be built on x86_64, with the same versions of Rust, musl and SQLite as on an ARM computer.
- Using a store together with the version of the tool that needed glibc (003/FR-009) gets no scenario. That version was never published and does not start on several of the systems, and spec 003 has checked this with 202 runs. The overview lists it with this reason.
- 001/FR-008, FR-010, FR-011 and FR-016 (waiting for background output, the tool's own messages, settings, and cutting long output) have no corner case of their own, because they hardly depend on the system and the existing tests cover them. Planning adds them to a scenario or lists them in the overview with this reason.
- The tests are started by a developer on their own computer. The project has no shared repository yet, so running them automatically on a server is out of scope, but nothing may rule it out.
- The developer's computer runs Linux with hardware support for virtual machines, and has 16 GB of free memory and 30 GB of free disk space.
- The performance targets of spec 001 (SC-003 to SC-005, SC-009) stay with the existing performance tests. A virtual machine would distort the measurements.
- Corrections to the tool that follow from FR-018 are part of this feature.
- The times in SC-004 and SC-005 and the disk space above are targets that have not been measured and are to be checked during planning. The 60 minutes come from an estimate: 27 corner cases on 11 systems are 297 single tests. With 8 at a time and one minute each, that takes about 37 minutes. Measurements during planning suggest 15 to 37 minutes.
- macOS is out of scope, as in the first release of the tool.
