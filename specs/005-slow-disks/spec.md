# Feature Specification: Slow and Failing Disks

**Feature Branch**: `005-slow-disks`

**Created**: 2026-12-29

**Status**: Draft

**Input**: User description: "plan the slow disk fix separately", in answer to the finding of the system tests that the tool ends late on a very slow disk, and starts the same work again with every run

## Background

Spec 001 allows the tool 5 seconds of waiting for storage per run (001/FR-022). The system tests of spec 002 have shown three cases in which it does not do what spec 001 promises. Output and outcome of the command were right in all of them.

| Case | What happens today | Status |
|------|--------------------|--------|
| The disk of the store is very slow | The output is on time, but the tool ends only when the disk has finished the save in progress. With 1 MB per second, that took up to 70 seconds | Known limit, accepted on 27 December 2026 |
| Outstanding data on such a disk | Moving saved output to its final place takes longer than the run. The next run starts it again from the beginning. Three such runs in a row all ended late and had an incomplete record | Found on 29 December 2026, not documented for users yet |
| The disk fails during a run | On 5 of the 11 test systems, the tool can end without a warning. On 2 of them, the record was then lost | Known limit, accepted on 29 December 2026 |

The first two are the subject of the request. The third has the same origin, namely how and when the tool waits for the disk, and any solution for the first two changes it as well. It is therefore User Story 3, which can be left out or moved without affecting the others.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The prompt comes back in time (Priority: P1)

A developer keeps the store on a slow disk, for example a memory card, a worn-out hard disk, or the virtual disk of a small cloud server that is limited to a certain speed. They run a command through the tool. When the command has ended, the prompt comes back within the time that the tool may wait for storage, however long the disk still needs.

**Why this priority**: The tool promises never to hold a command up for more than 5 seconds. A script that waits for a minute, or a service manager that gives up on it, is worse than a missing record.

**Independent Test**: Limit the disk of the store to 1 MB per second, with 80 MB of outstanding data and a store at its size limit. Run commands with and without pauses in their output, and compare output, outcome and time with a direct run.

**Acceptance Scenarios**:

1. **Given** a very slow disk and a lot of outstanding data, **When** a command is run that pauses in its output, **Then** the tool ends at most 5 seconds later than in a direct run, with the same output and outcome.
2. **Given** the same disk and a store at its size limit, **When** several commands with much output follow each other, **Then** this holds for each of them, although the tool has to delete old runs.
3. **Given** the same disk, **When** the output of a command is saved in time, **Then** its record is complete and there is no warning, even if the disk has not finished other work.
4. **Given** the same disk, **When** the output of a command cannot be saved in time, **Then** there is one warning, and the record does not appear complete.
5. **Given** a tool that has ended while the disk was still busy, **When** the caller waits for the end of the tool or of its output, for example in a pipe, a script or a service, **Then** nothing keeps the caller waiting.

---

### User Story 2 - The store catches up (Priority: P1)

The same developer goes on working. The data that a run has left behind is brought to its final place once, and not started again with every run. After some time, runs are recorded as on any other disk.

**Why this priority**: Without this, one large output can make every later run with a pause end late and incomplete, until the disk happens to be faster. The disk is also kept busy with the same work all the time.

**Independent Test**: Limit the disk as above and note how much data is outstanding. Run short commands from time to time and measure when nothing is outstanding any more, and how much was written to the disk.

**Acceptance Scenarios**:

1. **Given** outstanding data that one run could not finish, **When** further runs follow, **Then** the work goes on where it was, or is still going on, and does not start again.
2. **Given** the same, **When** no further run follows, **Then** the store can still be opened, and all complete records can be read.
3. **Given** many runs at the same time or one after the other, **When** data is outstanding, **Then** at most one of them works on it, and the others do not wait for it.
4. **Given** that this work is ended by force, or that the computer loses power, **When** the next run starts, **Then** the store opens normally, no complete record that was safely stored is damaged, and the work is taken up again.

---

### User Story 3 - Every failure to save is reported (Priority: P2)

A disk fails while a command is running. The developer sees one warning, whatever system they use and however much the command has printed, so they know that the record cannot be relied on.

**Why this priority**: Spec 001 demands this (001/FR-021), and it does not hold today. A failing disk is rare, and the result of the command is right, so it comes after the other two.

**Independent Test**: On each test system, let the disk of the store report errors in the middle of a run, once with little output and once with 10 MB without a long pause. Compare the warnings with the state of the records after a restart.

**Acceptance Scenarios**:

1. **Given** a disk that begins to fail during a run, **When** the system knows of the failure by the end of the run, **Then** the tool shows exactly one warning.
2. **Given** a disk that fails only after the end of a run, **When** the next run starts, **Then** the tool reports it there if the store cannot be used any more.
3. **Given** a disk that is merely slow, **When** a run ends, **Then** checking for failures does not make the tool wait longer than User Story 1 allows, and there is no false warning.

---

### Edge Cases

- **Disk that does not answer at all**: the requester has accepted this as a known limit. Planning has shown that the solution for slow disks covers it as well, so FR-001 applies here too and the known limit is removed.
- **Disk that is slow only for a moment**: nothing changes. A delay below 5 seconds costs only time.
- **Fast disk**: runs take as long as before, and nothing is left behind when a command ends.
- **Disk that never catches up**, because the commands print more than it can write: outstanding data has a limit. When it is reached, further output is not recorded, with a warning, and the store stays within its size limit apart from that data.
- **Service manager, container or remote login that ends all processes with the session**: this can end work on outstanding data at any moment. It counts as a forced end (User Story 2, scenario 4).
- **System that is shut down while data is outstanding**: the tool does not delay the shutdown noticeably.
- **Store is deleted, moved, or its disk removed while data is outstanding**: the work ends. It does not create the store again.
- **Disk becomes full or fails while data is outstanding**: no run is there to report it. The next run reports it if the store cannot be used.
- **Two versions of the tool with the same store**: both keep working. The older one keeps its limits.
- **Very short run without output on a slow disk**: ends as in a direct run, apart from the usual few milliseconds, unless creating its record has to wait for the disk. Then the 5 seconds apply.
- **Setting for the waiting time other than 5 seconds**: the end of the tool follows the setting.
- **Tool is killed by force while its storage work goes on**: that work ends by itself within a few seconds, or as soon as the disk lets it. The record stays unfinished, as before.
- **Output cannot be captured, so the tool runs the command unrecorded**: nothing of the storage work is left behind.
- **Part of the tool that saves is ended by force, for example because memory is short**: the output goes on, and there is one warning.
- **Slow disk whose file system makes other programs wait during a large save**: runs may not be recorded then, with a warning, although they print little. The tool cannot prevent that, only make it rarer.

## Requirements *(mandatory)*

### Functional Requirements

**End of the tool**

- **FR-001**: All waiting for storage, including the end of the tool itself, MUST add at most the allowed time to a run (001/FR-022, 5 seconds by default), however slow the disk is. This MUST also hold while the tool deletes old runs or works on outstanding data.
- **FR-002**: Work on outstanding data and on the size of the store MUST NOT make the record of a run incomplete. Only output that could not be saved in time does.
- **FR-003**: If work on the store goes on after the end of the tool, it MUST NOT be noticeable for the caller: it holds no terminal, input or output of the run open, does not receive its signals, does not use its working directory, and never writes messages.
- **FR-004**: Such work MUST have a fixed limit for its duration, apart from the time in which the operating system does not let a process end, and for its memory. At most one process per store MAY work on outstanding data. What is left of a single run MUST end as soon as the disk has finished the save in progress. It MUST NOT keep other runs from using the store in the meantime by more than that save. The documentation MUST name these processes, so that users recognize them.

**Catching up**

- **FR-005**: Work on outstanding data that a run cannot finish MUST be finished later without starting again, as long as neither the computer nor the user ends it by force.
- **FR-006**: While this work goes on, the tool MUST NOT make other runs wait for it, apart from a short moment at its end. If the operating system holds them up because the disk is busy, FR-001 applies.
- **FR-007**: The amount of outstanding data MUST have a documented limit. When it is reached and the disk cannot catch up within the allowed waiting time, the tool MUST stop recording that run, with a warning (001/FR-022).
- **FR-008**: The store MUST stay usable, and complete records that were safely stored MUST stay unchanged, if this work is interrupted at any moment.
- **FR-009**: Once the disk has caught up, the store MUST fit its size limit again after later runs (001/FR-026).

**Failures**

- **FR-010**: If the operating system knows by the end of a run that data of this run could not be saved, the tool MUST report it once on stderr, on every supported system (001/FR-021). This MUST NOT depend on the amount of output or on pauses. Runs shorter than 0.1 seconds are excepted, because looking would take a noticeable part of their time. For them, User Story 3, scenario 2 applies.
- **FR-011**: Looking for such failures MUST NOT hold a run up beyond FR-001, and MUST NOT lead to a warning if the disk is only slow.

**Compatibility**

- **FR-012**: The layout of the store MUST NOT change, and earlier versions MUST be able to use the same store at the same time.
- **FR-013**: Speed, memory and output delay MUST stay within the limits of spec 001 (001/SC-002 to SC-005).
- **FR-014**: The known limit on slow disks MUST be removed from the documentation, or reworded to what remains. The scenarios of spec 002 that allow for it (C04, C28) MUST check the new behaviour on all test systems, and a scenario for failures (C03) MUST also cover little output.

### Key Entities

- **Outstanding data**: saved output of finished or running runs that belongs to the store and can be read there, but has not been brought to its final place yet. After a power failure, the newest part of it can be missing (assumption of spec 001).
- **Work on outstanding data**: bringing it to its final place, which needs the disk to confirm it. It is the only work that has to wait for the disk itself.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On a disk with 1 MB per second, with 80 MB outstanding and a store at its size limit, 100% of at least 50 runs per test system end at most 5 seconds later than a direct run, with 1 second of tolerance for the measurement. The same holds with 100 KB per second on at least one system.
- **SC-002**: In these runs, output and outcome are the same as in a direct run in 100% of the cases, and every complete record holds exactly the output of its run.
- **SC-003**: 80 MB of outstanding data have reached their final place after at most 1.5 times the time that the disk needs to write them twice, while a short command is run every 5 seconds.
- **SC-004**: After 100 runs on the slow disk, at most one process works on outstanding data. 10 seconds after the disk has caught up, no process of the tool is left. The same holds 10 seconds after 50 tools have been killed by force on a fast disk.
- **SC-005**: On a fast disk, a short command takes at most 1 millisecond longer (median) than with the previous version, and all measurements of spec 001 are still met.
- **SC-006**: If the disk fails in the middle of a run, 100% of the runs show exactly one warning on all test systems, with little output as well as with 10 MB without a longer pause, for runs of at least 3 seconds. On a disk that is only slow, no warning speaks of a failure.
- **SC-007**: After 50 forced ends of the work on outstanding data at different moments, and after a power failure, the store opens normally each time, and all complete records that were safely stored are unchanged.

## Assumptions

- "Very slow" means that the disk makes progress. The tests use 1 MB per second and 100 KB per second. For comparison, spec 002 has measured 9 to 75 seconds instead of 5 at speeds between 1 and 20 MB per second.
- It is acceptable that a process of the tool goes on for a while after the prompt has come back, but only if there is work left that the disk could not finish in time. The operating system does not let a program end while one of its parts waits for the disk, so without this, the tool cannot both end in time and finish the work (002/R9). Spec 002 names this as the main risk of a solution.
- Records may still be lost in a power failure as spec 001 allows. This feature does not make each run wait until its record is safely on disk.
- A failure that the operating system does not know of by the end of a run cannot be reported by that run. A dying disk can take many seconds before it reports an error. The tool only waits briefly for the answer.
- Network file systems stay out of scope, as in spec 001.
- This feature is planned separately from feature 004 and its ten complete runs. It starts from the state after them.
