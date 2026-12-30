# Feature Specification: Tests and Releases on GitHub

**Feature Branch**: `007-github-ci-releases`

**Created**: 2026-12-30

**Status**: Draft

**Input**: User description: "Add Github runners for the project for tests and for distribution. We should perform tagged releases through the release section of Github, and release a binary for each platform. Also release debug builds. Add if possible, ARM machines for testing on that target as well."

## Clarifications

### Session 2026-12-30

- Q: Is the project on GitHub public or private? → A: Public. Before it gets there, the private email address in all commits is replaced by a no-reply address of GitHub.
- Q: Who connects the project to GitHub? → A: The requester. They add the remote and push themselves. Their GitHub profile and the remote are not part of this feature.
- Q: Must the software on GitHub's machines and the packages that only tests start have fixed versions as well? → A: No, that is not possible there. Their versions are in the results instead (FR-023).
- Q: Under which licence may others use the project? → A: MIT or Apache-2.0, at the user's choice.
- Q: Which tests must pass on ARM before a release? → A: All tests that need no virtual machine, and the measurements of speed and memory use, on real ARM processors. In addition the system tests, for which emulation is enough.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Every change is tested by itself (Priority: P1)

A developer sends a change to GitHub. Without any further action, GitHub's machines build the program and run the tests on a system with glibc and on Alpine. The developer sees at the change whether everything passed, and if not, what failed and on which system.

**Why this priority**: Today the tests run only if somebody remembers to start them on their own computer. Everything else here builds on tests that run by themselves: a release can only be trusted if they have passed.

**Independent Test**: Send one correct change and several faulty ones, for example with a failing test, a compiler warning and a missing program that a test needs. Compare the results shown at each change.

**Acceptance Scenarios**:

1. **Given** a change on one of the two main branches or in a pull request, **When** it arrives on GitHub, **Then** all checks start by themselves, and their result is shown at the change.
2. **Given** a change that breaks a test on Alpine only, **When** the checks have run, **Then** the change is marked as failed, and the developer sees the system, the name of the test, and what was expected and what happened.
3. **Given** a test that needs a program which is missing on the machine, **When** the checks run, **Then** they fail and name the program. They do not pass silently.
4. **Given** a failed check, **When** the developer enters the documented commands on their own computer, **Then** they run the same test.
5. **Given** a pull request by somebody who does not belong to the project, **When** its checks run, **Then** they cannot change the project, publish anything, or read secrets of the project.

---

### User Story 2 - Get a finished program (Priority: P1)

Somebody wants to use `logrun`. They open the release section of the project on GitHub, download the file for their computer, x86_64 or ARM, and start it. They need neither Rust nor a C compiler. If they want, they can check that the file really comes from this project and has not been changed.

For this to exist, the maintainer marks a commit with a version tag. Everything else happens by itself: all checks run for this commit, and only if they pass on every platform does the release appear, complete with all files.

**Why this priority**: Today the only way to get the program is to build it. This is the second half of the request, and what users notice.

**Independent Test**: Tag a trial version. On fresh systems for x86_64 and ARM, follow only the README from the download to the first recorded run. Then tag a commit with a failing test, and check that no release appears.

**Acceptance Scenarios**:

1. **Given** a commit that passes all checks, **When** the maintainer pushes the tag for its version, **Then** a release with this version appears, with a file for each platform, checksums and a description of what has changed.
2. **Given** a tag on a commit that fails a check on one platform, **When** the checks have ended, **Then** no release is visible, not even for the other platforms, and the maintainer sees the reason.
3. **Given** a tag whose version differs from the one that the program reports, **When** it is pushed, **Then** it is rejected with a message that names both versions, before anything is built.
4. **Given** a published release, **When** a user downloads the file for their platform and unpacks it, **Then** the program can be started at once, `logrun --version` shows the version of the release, and the texts of all licences are there.
5. **Given** a downloaded file of which a single byte has been changed, **When** the user follows the documented check, **Then** the check fails.

---

### User Story 3 - Tested on real ARM processors (Priority: P2)

The ARM version has only been tried in emulation so far. From now on, a computer with an ARM processor runs the tests for every change, as another one does for x86_64. Faults that only a real ARM processor shows are noticed at the change that causes them.

**Why this priority**: The constitution demands tests on every platform of a release, and the README tells users today that faults on real ARM processors would be missed. Without this story, there can be no release for ARM.

**Independent Test**: Send a change with a test that fails only on ARM. It must be reported for ARM and pass on x86_64. Check in the results that the machine has an ARM processor and that nothing was emulated.

**Acceptance Scenarios**:

1. **Given** any change, **When** its checks run, **Then** all tests that need no virtual machine also run on a real ARM processor, and the result says so.
2. **Given** a version for release, **When** its checks run, **Then** speed and memory use are measured on a real ARM processor as well and compared with the targets of the specifications.
3. **Given** that no ARM machine is available for a long time, **When** a release is waiting, **Then** it does not appear without the ARM tests, and the maintainer sees what it is waiting for.

---

### User Story 4 - The complete system tests before each release (Priority: P2)

The system tests start 13 complete Linux systems and let disks fail and machines lose power. For the 11 of them on x86_64, they take 26 minutes on the requester's computer and need nearly all of it. In future, GitHub's machines run them before each release, with exactly the files that are published afterwards. The maintainer can also start them for any other commit.

**Why this priority**: They have found the most serious faults so far. As long as they depend on one person's computer, a release can be made without them.

**Independent Test**: Start the complete system tests on GitHub for a commit that has passed them on the requester's computer, and compare both results. Repeat with a deliberately broken version.

**Acceptance Scenarios**:

1. **Given** a version tag, **When** its checks run, **Then** the scenarios of spec 002 run on all its systems, and only the exclusions that the requester has approved are left out.
2. **Given** the published files, **When** their checksums are compared with those in the test results, **Then** they are the same.
3. **Given** a failed scenario, **When** the developer opens the results, **Then** they find the complete report of the system tests, as on their own computer.
4. **Given** a week in which something has changed, **When** it ends, **Then** the complete system tests have run at least once, even without a release.

---

### User Story 5 - A debug build of every release (Priority: P3)

A user has a problem that the developer cannot reproduce. They download the debug build of the same version and repeat their command with it. If the program stops because of a fault in itself, the message names the functions and lines of source code. A developer can also look at the running program with a debugger.

**Why this priority**: It is part of the request, but only few users need it, and only once there are releases.

**Independent Test**: Build a version with a deliberate fault, let it stop in both variants, and compare the messages.

**Acceptance Scenarios**:

1. **Given** a release, **When** a user looks at its files, **Then** there is a debug build for each platform, clearly named as such, next to the usual program.
2. **Given** a debug build, **When** it stops because of a fault in itself, **Then** the message names the function, the file and the line.
3. **Given** the same command, **When** it is run with both variants, **Then** its output, its outcome and the record are the same, and both can use the same store.

---

### Edge Cases

- **A tag is pushed again or moved** after its release has been published: the release stays as it is, and the attempt is reported as an error.
- **A tag for a trial version** such as `v0.2.0-rc.1`: the release is marked as a trial version, and is not offered as the newest one.
- **Publishing is interrupted halfway**: nobody sees an incomplete release, and the maintainer can start it again for the same tag.
- **A fault is found after the release**: files are never replaced. The release is marked as faulty in its description, and a new version is published.
- **A test fails only now and then**: it is not repeated in secret. If somebody repeats it, both results stay visible.
- **GitHub's machines are shared and vary in speed**: a check of a time limit can fail although the program is not at fault. Such a failure stops the release like any other. The measured times are in the result, so that the maintainer can tell the difference.
- **GitHub changes the software on its machines**: a program that is missing makes the checks fail with its name (User Story 1).
- **An image of a test system can no longer be downloaded** from its supplier: the run fails with the name of the image. Images that are already stored are used again.
- **The hardware support for virtual machines is missing** on the machine: the system tests stop and say so (002/FR-019). For x86_64, emulation is never used instead.
- **A run hangs**: every check has a time limit and counts as failed after it.
- **A user takes the file for the wrong processor**: the system refuses to start it. The names of the files say which processor they are for, and the README shows how to find out.
- **Two changes arrive shortly after one another**: both get their own result.
- **An older version is used after a newer one** with the same store: what then applies is in the description of each release.

## Requirements *(mandatory)*

### Functional Requirements

**Tests for each change**

- **FR-001**: For every change on the main branches and in every pull request, GitHub MUST by itself check the formatting, compiler and Clippy warnings, and run all tests that need no virtual machine, on x86_64 with glibc, on x86_64 with Alpine, and on ARM (FR-006).
- **FR-002**: The result MUST be shown at the change and name each failed check with its system. The name of the failed test, the expected and the actual result MUST be found without starting anything again.
- **FR-003**: A test that could not run MUST count as failed, unless the requester has approved leaving it out. Skipped tests MUST be visible in the result.
- **FR-004**: Failed checks MUST NOT be repeated automatically. Every check MUST have a time limit.
- **FR-005**: Every check MUST also be possible on a developer's computer with a documented command. GitHub MUST use the same commands, so that both cannot drift apart.

**ARM**

- **FR-006**: All tests that need no virtual machine MUST run on a real ARM processor for every change, without emulation. The result MUST show the kind of processor.
- **FR-007**: For a release, all tests of FR-006 MUST have passed on a real ARM processor, and speed and memory use MUST have been measured there. The system tests MUST have passed on all ARM systems of spec 002, for which emulation is enough. If the machine offers hardware support for virtual machines, it MUST be used. The result MUST say which of the two it was.

**System tests**

- **FR-008**: The complete system tests of spec 002 MUST run before every release, at least once a week if something has changed, and whenever a maintainer starts them. On x86_64 they MUST use hardware support for virtual machines.
- **FR-009**: Before a release, the system tests MUST run with exactly the files that are published. Their checksums MUST be in the results.
- **FR-010**: The reports of failed scenarios MUST be available for download for at least 30 days.
- **FR-011**: The rules of spec 002 stay in force on GitHub: its evidence, its time limits, and exclusions only with the approval of the requester.

**Releases**

- **FR-012**: A tag that consists of `v` and a version MUST start a release. Only maintainers of the project MUST be able to do this. No other action is needed.
- **FR-013**: If the tag does not match the version that the program reports, the release MUST fail before anything is built, and the message MUST name both.
- **FR-014**: A release MUST appear only after all checks have passed on every platform for exactly the tagged commit: those of FR-001 and FR-006 to FR-008, and the targets for speed and memory use of the specifications, measured on each platform. It MUST appear with all files at once, or not at all.
- **FR-015**: Each release MUST contain the program and a debug build (FR-020) for each supported platform, at present Linux on x86_64 and Linux on ARM (aarch64). The name of each file MUST contain the version, the platform and the kind of build.
- **FR-016**: Each file for download MUST contain the program, ready to start after unpacking, the licence of the project (FR-026), and the licences of all components (003/FR-016).
- **FR-017**: Users MUST be able to check with a documented command that a file is unchanged, and that it was made by this project on GitHub from the tagged commit.
- **FR-018**: The description of each release MUST say what has changed for users, whether stores of earlier versions can be used and the other way round, and on which systems it was tested. Its text on changes MUST come from a file in the project, and a release without such a text for its version MUST fail.
- **FR-019**: Published tags and files MUST NOT be changed or replaced. A version with an addition such as `-rc.1` MUST be marked as a trial version.

**Debug builds**

- **FR-020**: The debug build MUST come from the same commit as the program and contain everything that is needed to show functions, files and lines. It MUST have passed the same tests that need no virtual machine.
- **FR-021**: No published file MUST contain the means to simulate faults (`fault_injection`) or paths of a personal computer.

**Safety**

- **FR-022**: Only the last step of a release MUST have the right to publish. All other checks MUST run without rights to change the project, and without access to secrets. This applies in particular to changes by people outside the project.
- **FR-023**: Everything that gets into published files, and every building block that runs in a workflow on GitHub, MUST be fixed to an exact version that nobody can change afterwards. A new version MUST come only through a commit. The versions of the machine and of the programs that tests start MUST be in the results.
- **FR-024**: Results, reports and published files MUST NOT contain secrets or private data.

**Making the project available**

- **FR-025**: The project MUST be public on GitHub, so that everybody can see it and download releases without an account.
- **FR-026**: The project MUST be available under the MIT licence or the Apache licence 2.0, at the user's choice. Both texts MUST be in the project. The README and the information about the program package MUST name them.
- **FR-027**: Before the project gets to GitHub for the first time, all files and the complete history MUST be checked for secrets and private data. The requester decides about each finding. Nothing MUST be sent to GitHub before they have agreed.
- **FR-031**: No commit on GitHub MUST contain the private email address of its author, neither now nor later. The addresses in the existing commits MUST be replaced before the project gets to GitHub for the first time, without any other change to the commits. Where files name a commit of this project, they MUST name its new identifier. The history before that MUST be kept on the requester's computer until they delete it.

**Documentation**

- **FR-028**: The README MUST begin its installation section with the download: choosing the file, checking it, unpacking and starting it, for both platforms. Building from the source MUST stay documented.
- **FR-029**: The README MUST say on what kind of processor and in which way each architecture is tested, and replace the present warning about ARM.
- **FR-030**: There MUST be instructions for maintainers: how to make a release from start to end, what to do if a check fails, and what to do about a faulty release.

### Key Entities

- **Check**: One part of the tests on one system, with a result, a time limit and a report. Belongs to a commit.
- **Version**: A number such as `0.1.0`, the same in the program, in the tag and in the release.
- **Release**: A version with its tag, its description and all its files. Unchangeable once it has been published.
- **File for download**: Program or debug build for one platform, with licences. Has a checksum and a proof of its origin.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of the changes on the main branches and in pull requests get a result without anybody's help, 9 out of 10 of them within 20 minutes.
- **SC-002**: In a trial with at least ten deliberate faults, 100% are reported at the right place, and none leads to a release. Among them are a test that fails only on Alpine, one that fails only on ARM, a missing program, a compiler warning, a tag with the wrong version, a missing description, and a fault that only the system tests find.
- **SC-003**: Somebody who has never used the tool gets from the release section to their first recorded run in at most 2 minutes, with nothing but the README, on a fresh x86_64 system and on a fresh ARM system.
- **SC-004**: A release costs the maintainer at most 5 minutes of work after the last change, and appears at most 4 hours after the tag.
- **SC-005**: For 100% of the published files, the checksum is the one in the test results. The program for each platform starts on every system on which the README says that it is tested.
- **SC-006**: 100% of the tests that need no virtual machine pass on a real ARM processor, and speed and memory use have been measured there.
- **SC-007**: A changed file and a file from another source are recognized by the documented check in 100% of the trials.
- **SC-008**: For a deliberate fault, the debug build names the function, file and line on both platforms.
- **SC-009**: In the complete history on GitHub, the private email address is found 0 times. For 100% of the commits, the files are the same as before, apart from the identifiers of commits, and author name, date and message are unchanged.

## Assumptions

**Defaults chosen for this specification**

- "Each platform" means the platforms that the tool supports at present: Linux on x86_64 and on ARM with 64 bits. One file for each is enough, because the program needs no libraries of the system (spec 003). macOS follows in a later version of the tool, and Windows is out of scope (spec 001).
- "Debug build" means the program as developers build it for tests: not optimized, with the information for debuggers and with the additional checks of the compiler. It belongs to the same release as the program and has the same version. There are no automatic releases of versions in between.
- A release appears by itself when all checks have passed. The maintainer does not have to confirm it again, because the tag is their decision.
- The first release is version 0.1.0, which the program already reports.
- The name of the author stays visible, in the commits and in the texts of the licences. Only the email address is replaced.
- ARM releases are not marked as less tested. The README says how each architecture is tested (FR-029). Faults that need both a real ARM processor and a condition that only the system tests create, such as a power failure, could be missed.
- The complete system tests are too long for every change. They run before releases, weekly and on request, so a fault that only they find can stay unnoticed for up to a week.
- "GitHub runners" means the machines that GitHub offers. The requester's own computer is not connected to GitHub, because GitHub itself warns against this for public projects: anybody could run their own programs there through a pull request.
- Out of scope: packages for the package managers of Linux distributions, container images, crates.io, an installation script, automatic updates, and tests on further systems.

**Checked while writing this specification** (30 December 2026)

- The project has no connection to GitHub yet, no tags, and no licence of its own. `THIRD-PARTY-LICENSES.md` covers only the components of others.
- The files and the history contain no secrets and no paths of a personal computer. All 22 commits contain the name and the private email address of their author.
- Replacing the address changes the identifiers of all commits. Files mention five of them, about 25 times in total. Nobody else has a copy of the project yet, so nobody is affected.
- GitHub offers machines with Linux on x86_64 and on ARM, for public and private projects. In public projects, they have 4 processors, 16 GB of memory and 14 GB of disk space, and are free without a limit. A single check may take up to 6 hours.
- By the reports of other users, virtual machines with hardware support work on the x86_64 machines, but not on those with ARM. GitHub promises neither. Planning has to try both, and to find out how to divide the system tests among machines that have half the memory of the requester's computer.

**Dependencies**

- The constitution allows a release only if all tests have passed on every platform, and the targets for speed and memory have been measured on each of them. This feature puts that into practice and does not relax it.
- Spec 002 says how the system tests work and what they need. Its rule about emulation (002/FR-013) has been adapted to FR-007. Spec 003 says how the program is built, and which licences go with it.
- The requester creates the project on GitHub, adds the remote, chooses the settings there, and pushes the commits and tags. This feature supplies everything for that as files, with instructions, and works for any account. What only GitHub can show is checked after the first push.
- Independent of spec 005. The known limit on slow disks is part of the description of the first release if 005 has not been built by then.
