# Contract: Signals

How `logrun` treats signals that are sent to it. The command line and the store do not change. The texts
for the known limits below become part of [cli.md](../../001-command-capture/contracts/cli.md) of spec
001 and of the README, which must be the same.

## While the command is running

| Signal | Sender | Command receives it |
|--------|--------|---------------------|
| Any except KILL and STOP | Another process, inside or outside the container, to `logrun` alone | Once, from `logrun` |
| The same | Another process, to the whole process group | Twice: directly and from `logrun` (known limit) |
| The same | The command itself | Not from `logrun` |
| WINCH | Another process, within 150 ms after the system has announced a new window size | Not from `logrun`, see [Limits](#limits) |
| INT, QUIT, TSTP | Keyboard | Once, from the system |
| HUP | Terminal that is closed | Once: from the system, or from `logrun` if that leads the session |
| CONT | Shell, with `fg` or `bg` after both were suspended | Once |
| CONT | Shell that also sends it with `fg` if the job is running already, such as Bash 5.3 | Twice: the shell sends it to the whole process group (known limit) |
| WINCH | Changed window size | Once from the system, and once more from each `logrun` that shows the output |
| ALRM, VTALRM, PROF | Timer from before the start of `logrun` | Once, from `logrun` |
| KILL, STOP | Any | Not at all. No program can receive them (known limit) |

- The command decides what the signal does. If it ends the command, `logrun` ends by the same signal, and
  the record names it. If it stops the command, `logrun` stops as well.
- A signal that was ignored or blocked when `logrun` started is so for the command, too. If the command
  changes that, it receives the signal. The exception is CHLD (known limit).
- Signals that were sent several times can arrive less often. Only real-time signals are counted.
- If the command has just ended, or runs as a user that may not be signalled, nothing happens.

## Before and after the command

| Moment | Signal | Effect |
|--------|--------|--------|
| Before the start, while Git information is looked up | Any | As in a direct run before the program has set up anything. The command is not started if the signal ends `logrun` |
| After the end, while `logrun` waits for leftover output | HUP, INT, QUIT, TERM, ABRT | Ends the wait. `logrun` ends the way the command ended. A second signal also stops waiting for a reader that has stopped reading |
| | TSTP, TTIN, TTOU | `logrun` is suspended |
| | All others, and those that were ignored when `logrun` started | None |

## Faults of `logrun` itself

If `logrun` makes a mistake of its own, for example an invalid memory access, it ends at once by the
signal for that. A failed check of its own state ends it by ABRT, with the message `internal error: …`.
The command does not receive this signal and goes on, and the record stays `unfinished`.

## Limits

One new row for the table of limits:

| What | Limit | When it is reached |
|------|-------|--------------------|
| Time in which a WINCH from another process counts as a repetition of the news about a window size | 150 ms after the system's own, only in the foreground of a terminal | It is passed on as a signal of its own. |

## Known limits

Replaces "A signal sent to the whole process group by another process can reach the command twice.":

```text
- A signal sent to the whole process group by another process reaches the command twice: directly
  and through the tool. The second one can interrupt a command that is already cleaning up.
  `timeout` and, in an interactive shell, `kill %1` do this. Use `timeout --foreground`, or send the
  signal to the tool alone with `kill PID`.
```

New:

```text
- The command sees the tool as the sender of a signal that was passed on. Data that a program has
  attached to a signal is not passed on.
- In an interactive shell, `logrun` waits for a command that moves to a session of its own, such as
  `setsid`, and Ctrl-C does not reach that command.
- A command that signals its process group by its own process ID, as in `kill -TERM -$$`, finds no
  such group, because the tool leads it. `kill -TERM 0` works.
```

## Changes for users of earlier builds

For `CHANGELOG.md`, in the section on the first version, under "If you have built `logrun` yourself
before":

```text
- All signals are now passed on to the command. Earlier builds lost INT, QUIT and TSTP from outside
  a container, ended without the command after ABRT, PWR, real-time signals and others, and dropped
  WINCH, PIPE, URG, CHLD and CONT.
```
