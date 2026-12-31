# Feature Specification: Transparent Command Capture

**Feature Branch**: `001-command-capture`

**Created**: 2026-12-26

**Status**: Draft

**Input**: User description: "We want to build a tool for capturing the stdout, stderr, exit code while forwarding to stdout, stderr and returning the same code, transparently. The results should be stored in SQLite (alternatively DuckDB if I deem it a better fit). We want a tool written in Rust supporting Linux and MacOs and implemented based on the TigerStyle principles. See the two documents in research for previous analysis and findings of related questions."

## Clarifications

### Session 2026-12-26

- Q: When a command is run through the tool at a terminal, should the command also see a terminal? → A: Yes, matching the user's setup: each stream looks like a terminal to the command only when the tool's own matching stream is one.
- Q: When storage cannot keep up with the output, should the tool slow the command down or leave gaps in the recording? → A: Slow the command down, but wait for storage at most 5 seconds in total per run (adjustable). After that, stop recording, mark the run incomplete and continue at full speed.
- Q: When a command prints more than the tool is set to save, which part should be kept? → A: The first 64 MiB plus the last 1 MiB of each stream, with the size of the gap recorded.
- Q: Should the tool delete old recordings automatically once they take up too much disk space? → A: Yes. Once the store passes 10 GiB (adjustable, can be turned off), the oldest finished runs are deleted first.

### Session 2026-12-27

- Q: When a command prints a huge amount of output very quickly, how much longer may it take with the tool than without it? → A: At most 25% or 150 milliseconds longer, whichever is greater.
- Q: How will the tool be tested on macOS before it is released? → A: The first release supports Linux only. macOS is added and tested in a later release.
- Q: What should the command be called? → A: `logrun`.
- Q: Should output be held back when storage hangs, so that never more than one second of it is lost if the tool is killed? → A: No. Output goes on until 8 MiB are waiting to be saved, and the promise of one second applies while storage keeps up.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Record a command without changing it (Priority: P1)

A developer puts the tool in front of a command they already run. They see the same output at the same time, and any script around the command gets the same exit code. Afterwards there is a stored record of what ran, what it printed on each stream, and how it ended.

**Why this priority**: This is the whole purpose of the tool. Without faithful forwarding nobody can leave it in place, and without the record there is no reason to use it.

**Independent Test**: Run a set of commands with and without the tool. Compare the bytes on each stream and the exit code, then check that the store holds one matching record per run.

**Acceptance Scenarios**:

1. **Given** a command that writes different text to stdout and stderr and exits with code 3, **When** it is run through the tool, **Then** each stream receives exactly the same bytes as without the tool, the tool exits with code 3, and one record holds both outputs separately with exit code 3.
2. **Given** a command that prints a line every second for ten seconds, **When** it is run through the tool, **Then** each line appears as it is printed and not all together at the end.
3. **Given** a command whose output contains zero bytes and invalid text encoding, **When** it is run through the tool, **Then** the forwarded and stored output are both byte-for-byte identical to the original.
4. **Given** a command whose own arguments look like options (for example `--help`), **When** it is run through the tool, **Then** the command receives them unchanged and the tool does not act on them.
5. **Given** a command that reads from stdin, **When** input is piped to the tool, **Then** the command receives all of it unchanged.
6. **Given** a command that prints in colour only at a terminal, **When** it is run through the tool at a terminal, **Then** the colours appear as in a direct run.
7. **Given** the same command with stdout redirected to a file and stderr still at the terminal, **When** it is run through the tool, **Then** it sees a non-terminal on stdout and a terminal on stderr, as in a direct run.

---

### User Story 2 - Interrupted and killed commands behave as usual (Priority: P2)

A developer or a supervising process interrupts, suspends or terminates a command that runs through the tool. The command reacts as it would on its own, the caller sees the same outcome, and the record shows how the run ended.

**Why this priority**: Exit codes alone do not make the tool transparent. Script loops, job control and service managers all depend on signals, and a wrapper that gets them wrong causes confusing failures.

**Independent Test**: Send each supported signal to the tool, press Ctrl-C and Ctrl-Z at a terminal, and close the reader of a pipeline early. Compare what the caller sees with a direct run.

**Acceptance Scenarios**:

1. **Given** a script loop that runs a command through the tool, **When** the user presses Ctrl-C, **Then** the command receives the interrupt exactly once and the loop stops as it would without the tool.
2. **Given** a running command, **When** another process sends a termination request to the tool, **Then** the command receives it, and the caller sees the outcome the command would have produced itself.
3. **Given** a command that is killed by a signal, **When** the tool ends, **Then** the caller sees that the tool was killed by the same signal, and the record names that signal.
4. **Given** an endless command whose output is piped to a reader that stops after ten lines, **When** the reader closes, **Then** the command ends as it would without the tool, and the run is recorded.
5. **Given** a running command at a terminal, **When** the user suspends and later resumes it, **Then** both the command and the tool pause and continue, and the record is still completed.

---

### User Story 3 - Storage trouble never breaks the command (Priority: P2)

A developer uses the tool in scripts and parallel builds. If the store is missing, locked, damaged or out of space, the command still runs and returns its own result. When many runs happen at once, every one of them is recorded.

**Why this priority**: People only leave a wrapper in place if it can never turn a working command into a failing one.

**Independent Test**: Run commands while the store is unwritable, full, locked or corrupted and check the results. Then start many runs at once and count the records.

**Acceptance Scenarios**:

1. **Given** a store that cannot be opened, **When** a command is run through the tool, **Then** the command runs normally, its own exit code is returned, and one warning on stderr says that the run was not recorded.
2. **Given** a disk that fills up during a run, **When** the command continues, **Then** forwarding continues, the command's own result is returned, and the user is warned that the record is incomplete.
3. **Given** 100 runs started at the same moment on one machine, **When** all have finished, **Then** the store holds 100 complete records.
4. **Given** a store that stays locked by another program, **When** a command is run through the tool, **Then** the run takes at most 5 seconds longer than usual, the command's own result is returned, and the user is warned that the run was not fully recorded.
5. **Given** a run in progress, **When** the tool itself is forcibly killed, **Then** the store is still usable, and the run appears as unfinished with the output captured so far.

---

### User Story 4 - Look up what happened (Priority: P3)

A developer wants to know why something failed yesterday. They open the store with a standard database client, find the run by command, time or outcome, and read its original output.

**Why this priority**: This is the payoff of recording. It ranks last because existing database clients already make it possible once the records are well structured and documented.

**Independent Test**: Record a mix of successful and failed runs. Using only the documentation and a standard client, list the failed runs of one command and extract the output of one of them.

**Acceptance Scenarios**:

1. **Given** a store with many runs, **When** the user asks for all failed runs of one program in the last day, **Then** a single documented query returns them with start time, duration and outcome.
2. **Given** one chosen run, **When** the user extracts its stdout, **Then** the result is byte-for-byte what the command wrote, apart from any recorded gap.
3. **Given** a run whose output was too long to keep in full, **When** the user views its record, **Then** it shows the beginning and the end of the output, says that the middle is missing, and gives the size of the gap and of the full output.

### Edge Cases

- **Command not found, or found but not executable**: the tool exits with 127 or 126, as shells do, and records the failed attempt.
- **No command given, or an invalid setting**: the tool explains the mistake on stderr and exits with 125 without starting anything. No run is recorded.
- **Output cannot be captured at all (for example, no free file descriptors)**: the tool warns and runs the command directly, without a record.
- **Command prints nothing**: the record exists, with both outputs empty.
- **Command prints colours or progress bars at a terminal**: the record holds the same control codes that the terminal received.
- **Full-screen programs (editors, pagers)**: these are tested separately from the comparison suite, with at least one editor and one pager on each supported platform. Any limits found are documented.
- **Command leaves a background process holding its output open**: the tool keeps forwarding until that output closes, as a shell pipeline would. The user can set a maximum wait after the command itself exits.
- **Output is too long to keep in full**: forwarding continues unchanged. The record keeps the first part and a short last part of each stream, the full size, and the size of the gap between them.
- **Both streams go to the same place (`2>&1`)**: order within each stream is exact. The order between stdout and stderr can differ slightly from a direct run. This is a documented limit of capturing the streams separately.
- **Tool is forcibly killed**: it cannot pass that on, so the command may keep running until it next writes output. The record stays unfinished.
- **Tool wraps a command that itself uses the tool**: each level creates its own record.
- **Several first-ever runs at the same moment**: the store is created once and all of the runs are recorded.
- **Store passes its size limit**: the oldest finished runs are deleted without a message, as documented. Many large runs at once can take the store over the limit until they finish.
- **Store was written by a newer version of the tool**: the tool leaves it untouched, warns, and runs the command without recording.
- **System clock changes during a run**: the recorded duration is still correct.

## Requirements *(mandatory)*

### Functional Requirements

**Running and forwarding**

- **FR-001**: The tool MUST run the given command with exactly the arguments supplied. It MUST NOT interpret anything from the command name onward.
- **FR-002**: The tool MUST find the command as a shell would, and the command MUST see the same name, working directory, environment and standard input as in a direct run.
- **FR-003**: The tool MUST forward each output stream to its own matching stream, unaltered and in order, as the output arrives.
- **FR-004**: The tool MUST end the way the command ended: with the same exit code or, if a signal killed the command, by that same signal. The tool MUST NOT leave a crash dump of its own when doing so.
- **FR-005**: The tool MUST exit with 127 if the command is not found, 126 if it cannot be executed, and 125 if the tool was invoked or configured incorrectly.
- **FR-006**: The tool MUST pass on to the command every catchable signal that another process sends to the tool. [Spec 008](../008-pass-on-signals/spec.md) says this in detail, with the exceptions. Signals generated by the keyboard MUST reach the command exactly once. Suspend and resume from the terminal MUST work as in a direct run.
- **FR-007**: When the reader of a forwarded stream goes away, the command MUST be affected as it would be in a direct run.
- **FR-008**: The tool MUST by default keep forwarding until all output is closed, even after the command exits. Users MUST be able to limit that wait.
- **FR-009**: For each output stream, the command MUST see a terminal exactly when the tool's own matching stream is a terminal. That terminal MUST have the same size as the user's and follow size changes. Both streams MUST still be recorded separately and unaltered.
- **FR-010**: The tool MUST NOT write messages of its own to stdout, except when the user asks for its help or version. It MUST write to stderr only when there is a problem to report, and each message MUST identify the tool as the sender.
- **FR-011**: Users MUST be able to change the tool's settings without altering the command or its arguments. Invalid settings MUST be rejected before the command starts.

**Recording**

- **FR-012**: The tool MUST create one record per run, including runs where the command could not be started. The only exceptions are storage failures (FR-021, FR-022), runs whose output cannot be captured at all, and runs that a signal ends before the command has been started, for example while the tool looks up Git information (spec 004).
- **FR-013**: Each record MUST contain the command name as given to the tool, the full path of the program that ran, every argument, the working directory, start time, duration, and outcome (exit code, or signal name and number, or reason for not starting).
- **FR-014**: Each record MUST contain the bytes of stdout and stderr, kept apart and unaltered, with the order and time at which they arrived. Documentation MUST state that the order between the two streams is approximate.
- **FR-015**: Unless storage fails (FR-021, FR-022), the record MUST exist by the time the command's first output is forwarded, and it MUST be updated during the run. If the tool is killed while storage keeps up, at most the last second of forwarded output may be missing from what FR-016 requires it to keep. If storage hangs at that moment, up to 8 MiB of forwarded output may be missing.
- **FR-016**: For each stream the tool MUST store its first part (64 MiB) and, if the stream is longer, also its last part (1 MiB). Both sizes are adjustable. It MUST keep forwarding everything, record the full size of the stream and the size of any gap, and mark a stream with a gap as cut. By default, a stream of up to 65 MiB therefore has no gap and counts as complete.
- **FR-017**: Each record MUST show whether the run is unfinished, complete, cut because its output was too long, or incomplete because of a storage problem. An incomplete record MUST NOT appear complete.

**Storage**

- **FR-018**: The tool MUST write its records to one local store per user, in the customary per-user data location of the platform. It MUST create the store on first use and let the user choose another location.
- **FR-019**: A store created by the tool MUST be readable and writable only by the user who owns it.
- **FR-020**: Any number of runs up to at least 100 MUST be able to record into the same store at the same time without losing records.
- **FR-021**: A storage failure MUST NOT change the forwarded output or outcome of the command. The tool MUST report such a failure once per run on stderr.
- **FR-022**: When storage is slow or locked, the tool MUST slow the command down rather than drop output from the record. All waiting for storage, from start to exit, MUST add at most 5 seconds in total per run (adjustable). Once that is used up, the tool MUST stop recording the run, make a limited number of attempts to mark it incomplete (if none succeeds, the record stays unfinished), warn as in FR-021, and keep forwarding at full speed.
- **FR-023**: The store MUST be readable with standard database clients, its layout MUST be documented, and it MUST carry a layout version. The tool MUST NOT modify a store whose version it does not know.
- **FR-026**: The tool MUST limit the space the store takes on disk, including all files that belong to it (default 10 GiB, adjustable, can be turned off). When the limit is passed, the tool MUST delete whole runs, oldest first, until the store fits again. It MUST NOT delete a run that is still in progress, but an unfinished run whose tool has died counts as finished here. Time spent deleting counts towards the limit in FR-022.

**Limits and faults**

- **FR-024**: The tool's memory use MUST have a fixed upper bound that does not depend on how much output the command produces or how long it runs. Every limit MUST be documented with its value and what happens when it is reached.
- **FR-025**: Expected operating problems (storage, interrupted operations, closed streams) MUST be handled as specified above. If the tool detects a fault in its own logic, it MUST stop at once with a diagnostic instead of continuing with a doubtful record. Apart from the tool being forcibly killed, this is the only case after the command has started where the outcome may differ from the command's own.

### Key Entities

- **Run**: one use of the tool. Holds the command name as given, program path, working directory, start time, duration, outcome and completeness state.
- **Argument**: one argument of a run, with its position. Stored exactly, even if it is not valid text.
- **Output segment**: a piece of output from a run. Holds the stream it came from, its position in that stream, its place in the arrival order, arrival time and exact bytes.
- **Store**: the user's collection of runs. Has a location, an owner, a size limit and a layout version.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In a comparison suite of at least 30 scenarios covering exit codes, signals, pipelines, terminal output, binary output and stdin, 100% give the same bytes per stream and the same outcome with and without the tool, on every platform the release supports (Linux in the first release).
- **SC-002**: When 100 runs start at the same moment, the store ends up with exactly 100 complete records, in 20 out of 20 repetitions.
- **SC-003**: While storage keeps up, output appears to the user within 50 milliseconds of the command writing it.
- **SC-004**: The tool adds less than 25 milliseconds (median) to a short command, and a command that prints 1 GB takes at most 25% or 150 milliseconds longer, whichever is greater, than when its output passes through a plain pipe.
- **SC-005**: Memory use stays below 64 MiB while a command prints 10 GB.
- **SC-006**: With the store unwritable, full, locked or corrupted, 100% of test runs return the command's own output and outcome, show a single warning, and take at most 5 seconds longer than usual.
- **SC-007**: After the tool is forcibly killed while storage keeps up, the store opens normally and holds all output forwarded more than one second before the kill (apart from any gap allowed by FR-016), in 50 out of 50 trials.
- **SC-008**: A developer who has not used the tool before can find a given failed run and read its output in under 2 minutes, using only the documentation and a standard database client.
- **SC-009**: With the store limit set to 1 GiB, after 5 GiB of finished runs has been recorded the store takes at most 1 GiB on disk, and only the oldest runs are missing.

## Assumptions

**Constraints set by the requester (inputs to planning)**

- The tool is written in Rust and follows TigerStyle. The first release supports Linux. macOS follows in a later release, and nothing in the design may rule it out. FR-016, FR-022 and FR-024 to FR-026 express the parts of TigerStyle that users can observe: explicit limits, bounded memory, and stopping on internal faults. The coding rules belong in the project constitution and the plan.
- Records are stored in SQLite. DuckDB remains an alternative if the requester decides it fits better. SQLite is assumed because each run is a separate process writing to a shared store (FR-020), while DuckDB's own file format accepts one writing process at a time unless a server is added. DuckDB can also query SQLite files directly, so analysis with it stays possible.

**Defaults chosen for this specification**

- The users are developers and operators who are comfortable with a command line and a database client.
- The feature covers capturing and storing. These are out of scope: commands for browsing or searching records, forwarding summaries to the system log, remote or shared storage, and Windows support. macOS support is out of scope for the first release only.
- Standard input is not recorded, and environment variables are recorded only on request ([spec 006](../006-record-environment/spec.md)), because they often contain secrets. Arguments and output can contain secrets too and are stored as they are, which is why the store is private to its owner.
- Settings are given through environment variables, as the earlier analysis in `research/logrun.md` proposes.
- The store is on a local disk. Network file systems are not supported.
- Records survive a crash of the tool. A power failure may lose the most recent runs but must not damage older ones.
- SC-004 and SC-005 were checked with a prototype on Linux during planning. All performance figures still have to be measured with the finished tool on each supported platform.
- The command is called `logrun`. Its settings and the default location of its store use the same name.
