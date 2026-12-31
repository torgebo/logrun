# Feature Specification: Pass On All Signals

**Feature Branch**: `008-pass-on-signals`

**Created**: 2026-12-31

**Status**: Draft

**Input**: User description: "Fix all three faults in logrun as suggested", after a check whether `logrun` handles signals properly between their sender and the command

## Background

A signal is a short message from one program to another, for example "end now" or "read your settings again". Whoever starts a command through the tool sends such messages to the tool, which has to pass them on. Spec 001 demands this for the usual signals (001/FR-006), and its design says that all others are passed on too.

On 31 December 2026, nearly every signal was sent to a command directly and through the tool. The usual ones arrive, and Ctrl-C reaches the command exactly once. Three faults were found:

| Fault | What happens today | Example |
|-------|--------------------|---------|
| 1. Signals from outside a container | INT, QUIT and TSTP are taken for key presses, which the command would have received by itself. They are dropped | A container that is to be stopped with QUIT does not react, and is killed by force when the time is up |
| 2. Signals that the tool does not expect | The tool ends, the command goes on without it, and the record stays `unfinished`. This concerns ABRT, XCPU, IO, PWR, the real-time signals and others | A service manager stops a service that hangs with ABRT. It sees the end of the tool, but the service is still running |
| 3. Signals that the tool ignores | WINCH, PIPE, URG and CHLD from other programs are dropped. So is CONT if the command is not suspended | A web server that finishes its open requests after WINCH goes on as if nothing had happened |

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Containers stop as they should (Priority: P1)

Someone builds a container image whose first program is the tool, so that each start of the service is recorded. They stop the container. The service receives the signal that the image asks for, finishes its work and ends. The record is complete.

**Why this priority**: Some widely used images ask for INT or QUIT. With the tool, such a service is always killed by force, which can cost data. This contradicts spec 001 (001/FR-006), and nothing in the documentation warns of it.

**Independent Test**: Start a container with the tool as its first program and a command that reports each signal. Send HUP, INT, QUIT, TERM, USR1 and TSTP from outside, and compare with a container without the tool.

**Acceptance Scenarios**:

1. **Given** a container whose first program is the tool, **When** INT or QUIT is sent to it from outside, **Then** the command receives the signal exactly once.
2. **Given** the same container and a command that ends after such a signal, **When** the container is stopped, **Then** it ends without being killed by force, with the exit status of the command, and the record is complete.
3. **Given** a command at a terminal, inside or outside a container, **When** the user presses Ctrl-C, Ctrl-\ or Ctrl-Z, **Then** the command receives the signal exactly once, as before.

---

### User Story 2 - The tool does not leave the command behind (Priority: P1)

A service manager, a script or a person sends a signal to the tool that is meant to end the command, or to tell it something. Whatever signal it is, the command receives it. If it ends the command, the tool ends in the same way. The caller never believes that a run is over while the command goes on.

**Why this priority**: A command that goes on unnoticed can hold a port, write to files or be started a second time. The record is of no use either.

**Independent Test**: Send every signal that can be passed on to the tool, once with a command that reports signals and once with one that does not expect them. Compare what arrives, how the caller sees the end, and which processes are left with a direct run.

**Acceptance Scenarios**:

1. **Given** a command that does not expect the signal, **When** ABRT, XCPU, PWR or a real-time signal is sent to the tool, **Then** the command is killed by it, the tool ends by the same signal, no process is left, and the record names the signal.
2. **Given** a command that handles the signal, **When** the same is sent, **Then** the command receives it exactly once, and both go on.
3. **Given** a fault in the tool itself, such as a failed check of its own state, **When** the system or the tool raises ABRT, SEGV or a similar signal because of that, **Then** the tool ends at once with its diagnostic, as before, and does not pass the signal on.

---

### User Story 3 - Signals with a special meaning arrive (Priority: P2)

An administrator uses a signal that most programs ignore, but to which their service has given a meaning, such as WINCH for a graceful end. It works through the tool as well.

**Why this priority**: Nothing is left behind and nothing ends by mistake, but the request is lost without a message. Fewer programs are concerned than in the other two stories.

**Independent Test**: Send WINCH, PIPE, URG, CHLD and CONT to the tool and compare what the command receives with a direct run. Then suspend and resume a run and change the size of the terminal, and count the signals.

**Acceptance Scenarios**:

1. **Given** a command that handles WINCH, URG, CHLD or PIPE, **When** another program sends one of them to the tool, **Then** the command receives it exactly once.
2. **Given** a running command that handles CONT, **When** another program sends CONT to the tool alone, **Then** the command receives it exactly once.
3. **Given** a run suspended with Ctrl-Z, **When** the user resumes it, **Then** the command goes on, and receives CONT as often as it did before this change.
4. **Given** a command at a terminal, **When** the size of the window changes, **Then** the command learns of the new size as before, and is not told about it more often.
5. **Given** a reader of the output that has gone away, **When** the tool writes to it, **Then** the command learns of it as before, and not by an additional signal.

---

### Edge Cases

- **KILL and STOP**: no program can receive these, so the tool cannot pass them on. This remains a known limit.
- **Signal to the whole process group**, for example with `kill %1` or `timeout`: the command receives it by itself and again from the tool. This also holds for the signals that are passed on from now on. See FR-011.
- **Signal before the command has been started**, for example while Git information is looked up: it ends the tool as before, and the command is not started. Signals that programs ignore by default still have no effect then.
- **Signal after the end of the command**, while the tool waits for a background process that keeps the output open: HUP, INT, QUIT and TERM end that wait, as before. ABRT now does the same, and the tool ends the way the command ended. All other signals have no effect, because there is nobody left to receive them.
- **Signals that were ignored or blocked when the tool started**: the command starts with the same settings as in a direct run. The known exception for CHLD remains. If the command then handles such a signal, it receives it, as in a direct run. Until now, a signal that was ignored at the start was lost, for example INT and QUIT if a script starts the tool with `&`.
- **Many different signals within a short time**: all of them arrive. If they are sent at the same moment, the system decides about their order, as in a direct run. If the same signal is sent several times, the command can receive it less often, as in a direct run. The system counts only real-time signals.
- **Signal that the command sends to the tool**, for example to all programs of its group: it is not sent back to the command.
- **WINCH from another program just after a change of the window size**: within 150 milliseconds, it counts as a repetition of the same news and is not passed on. The tool cannot tell it from the repetition by another run of the tool around it. The command has received one WINCH in this time, so a request is not lost.
- **Signal from a timer that was set before the tool was started**: it is passed on, whichever kind of timer it is.
- **Tool that exceeds a limit on computing time**: the system then sends XCPU to the tool, and the command receives it. The limit applies to each program by itself, so this is rare. Without passing it on, the tool would end and leave the command behind.
- **Signals that the C library keeps for itself (32 to 34)**: they are passed on as well.
- **Command that has already ended or may not be signalled**, for example because it runs as another user: nothing happens and there is no message, as before.
- **Signal with additional data**, as some programs send with real-time signals: the command receives the signal, but not the data, and sees the tool as the sender. See FR-012.
- **Tool inside another run of the tool**: each passes the signal on, and the command receives it once.
- **Crash dump**: if a signal that writes one ends the command, only the command leaves it, not the tool (001/FR-004).

## Requirements *(mandatory)*

### Functional Requirements

**Passing on**

- **FR-001**: While the command is running, the tool MUST pass on to it every signal that another process sends to the tool, except KILL and STOP. This extends 001/FR-006 from the usual signals to all of them. There are two exceptions: a signal that the command itself has sent, and a WINCH that arrives within 150 milliseconds after the system has announced a new window size to the tool in the foreground of its terminal. The command has received a WINCH within this time already, and FR-006 demands that it is not told more often.
- **FR-002**: This MUST also hold if the sender is outside the container, that is, if the tool cannot see which process it was.
- **FR-003**: A signal that is sent once to the tool alone MUST reach the command exactly once, apart from the two exceptions of FR-001.
- **FR-004**: Signals from the keyboard and from a closed terminal MUST reach the command exactly once, as before.
- **FR-005**: While the command is running, no signal from another process except KILL and STOP may end or suspend the tool, unless it has ended or suspended the command.
- **FR-006**: If the tool goes on after being suspended together with the command, the command MUST NOT receive CONT more often than before this change. A new window size MUST NOT be reported more often than before: once by the system, and once more by each run of the tool that shows the output. A closed output MUST NOT cause an additional signal.

**The tool itself**

- **FR-007**: A signal that the system or the tool raises because of a fault in the tool MUST end the tool at once, with the same diagnostic and outcome as before. It MUST NOT be passed on.
- **FR-008**: Before the start of the command, signals MUST have the same effect as before. After its end, ABRT MUST end the wait for leftover output, like HUP, INT, QUIT and TERM. Other signals that another process sends MUST NOT end the tool then.
- **FR-009**: The tool MUST start the command with the same ignored and blocked signals as before. A signal that was ignored at the start MUST reach a command that handles it later. After the end of the command, such a signal still has no effect on the tool.
- **FR-010**: Without any signal, output, outcome and record of a run MUST NOT change. Its duration MUST stay within SC-006, and its memory use within the existing limit of 64 MiB (001/SC-005).

**Documentation**

- **FR-011**: The known limit about signals to a whole process group MUST name its effect: a second signal can interrupt a command that is cleaning up. It MUST name common causes (`kill %1` and `timeout`) and a way to avoid it, for example `timeout --foreground`.
- **FR-012**: The following MUST be added to the known limits: additional data of a signal and its original sender are not passed on. In an interactive shell, a command that moves to a session of its own, such as `setsid`, keeps the tool waiting, and Ctrl-C does not reach it. A command that signals its process group by its own ID does not find it, because the tool leads the group.
- **FR-013**: The description of signals in spec 001 and its documents MUST be brought into line with this specification, and the list of changes MUST name the three faults.

**Tests**

- **FR-014**: The automatic tests MUST send every signal that can be passed on, and MUST fail without the correction. The system tests of spec 002 MUST cover on every supported system at least one signal of each fault, including a sender outside the container. The rules of spec 002 apply to them.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Of all 62 signals that can be passed on, each reaches a command that expects it exactly once if it is sent to the tool alone, in 100% of 10 trials per signal. This also holds if all signals were ignored when the tool started, and after the command has changed the settings of its terminal. The exception for WINCH in FR-001 does not apply here, because the window size stays the same.
- **SC-002**: For the same signals and a command that does not expect them, the caller sees the same as in a direct run (an end, a suspension or nothing) in 100% of the cases, and no process is left one second after the end of the tool. If the command was killed, the record names the right signal.
- **SC-003**: A container that is stopped with INT, QUIT or TERM, and whose command ends by itself after that, is killed by force in 0 of 20 trials.
- **SC-004**: Ctrl-C, Ctrl-\ and Ctrl-Z each reach the command exactly once in 100% of 20 trials, and a run can be suspended and resumed as before.
- **SC-005**: The comparison suite of spec 001 (001/SC-001) and all existing tests of signals pass without being weakened.
- **SC-006**: A short command takes at most 1 millisecond longer (median) than with the previous version.
- **SC-007**: The complete system tests pass on x86_64 with the new scenarios.

## Assumptions

**Defaults chosen for this specification**

- "All three faults … as suggested" means the three faults of the table above. The suggestion also named the remaining differences for the documentation, so FR-011 and FR-012 belong to this feature.
- ILL, TRAP, BUS, FPE, SEGV and SYS usually report a crash. As suggested, they end the tool if they come from a fault of its own, and are passed on only if another process sends them.
- ABRT ends the wait after the end of the command because its sender wants the program to end. Until now, it killed the tool at that moment and left the record `unfinished`.
- There is no setting for this feature. A signal that somebody wants to keep from the command need not be sent to the tool.

**Out of scope**

- Preventing the second signal when a whole process group is signalled. The tool cannot tell reliably whether the command has received the signal itself, and a wrong guess would lose it.
- Passing on additional data or the original sender, and the two differences of commands that move to another session or signal their own group.
- Ending the command when the tool is killed with KILL.

**Checked while writing this specification**

- 33 signals were sent once each, directly and through the tool: 1 to 31 except KILL and STOP, and the real-time signals 34, 35, 50 and 63. Signals 32 and 33 were tried separately. They, too, kill the tool while the command goes on.
- In containers, INT, QUIT and TSTP from outside were lost, and HUP, TERM and USR1 arrived. The same INT arrived when it was sent from inside.
- While planning, two more cases of the faults were found. A signal that was ignored when the tool started is lost, even if the command handles it. HUP from outside a container is lost as well if the tool does not lead its session.
- A new window size is reported twice today: once by the system, often too early, and once more by the tool. In a run inside another run, it was reported 2 to 3 times.
- With `timeout -s INT`, the second signal interrupted the cleanup of a small program in 2 of 5 runs, and in none of 5 without the tool. With `timeout --foreground -s INT`, this happened in none of 12 runs.
- The existing tests cover how the tool ends when a signal ends the command, but send only the usual signals to the tool itself, and none from outside a container.

**Dependencies**

- Specs 001 to 004 and 006 are the starting point. The feature does not change the store.
- The feature is independent of spec 005, which is planned but not built. Its helper processes must not receive the signals of the run (005/FR-003), and this also has to hold for the additional signals. Whichever is built second has to be tested together with the first.
