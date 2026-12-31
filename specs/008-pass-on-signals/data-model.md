# Data Model: Pass On All Signals

The store does not change. This describes what the tool knows about signals while it runs. What users see
is in [contracts/signals.md](./contracts/signals.md).

## Signal event

What the main loop receives for each signal, in both ways ([research.md](./research.md), R1).

| Field | Values | Rule |
|-------|--------|------|
| `number` | 1 to 64, except 9 and 19 | The kernel's number, also for 32 to 34 |
| `sender` | `System` | The kernel says so. The process number is not used |
| | `Process(number)` | Any other sender. 0 stands for one that the tool cannot see |

## Groups of signals

Each of the 62 signals belongs to exactly one group, from the start of the tool to its end.

| Group | Members | Action | Blocked |
|-------|---------|--------|---------|
| Handled | All that are in no other group, and CHLD in any case | Handler of the tool | No |
| Read, faults | ILL, TRAP, ABRT, BUS, FPE, SEGV, SYS | As at the start of the tool | Yes |
| Read, ignored | Those that were ignored when the tool started, except CHLD | Ignored | Yes |

Remembered from the start: which signals were blocked, for the command, and which were ignored, for the
time after its end.

## State of a run

| State | Set when | Reset when | Used for |
|-------|----------|------------|----------|
| Command is stopped | The system reports it | It is continued or ends | As before |
| Command was continued | The system reports it | The next pass of the main loop begins to take signals | CONT that has already arrived (R7) |
| Time of the last window size news | The kernel sends WINCH | Never, it only gets old | WINCH that only repeats it (R8). Valid for 150 ms |

## What happens to an event

```text
event ─┬─ fault of the tool itself (faults group, from the system or the tool) ─→ stop with a message
       ├─ CHLD, CONT: ask what happened to the command
       ├─ WINCH: look at the window size
       │
       ├─ command is running ─┬─ it has the signal already (table in R6) ─→ nothing
       │                      └─ otherwise ─→ send it
       │
       └─ command has ended ──┬─ ignored when the tool started ─→ nothing
                              ├─ HUP, INT, QUIT, TERM, ABRT ─→ end the wait for leftover output
                              ├─ TSTP, TTIN, TTOU ─→ suspend the tool
                              └─ all others ─→ nothing
```

## Course of a run

1. The tool reads its arguments and settings and looks up Git information. Signals have the effect that
   they had when the tool started.
2. It notes the mask and the ignored signals, creates the pipe and the descriptor, installs the handlers,
   and blocks the signals of the two read groups.
3. It starts the storage thread, which blocks all signals for itself, and the command with the noted
   mask. Then it sets its own mask again (R4).
4. The main loop waits for pipe and descriptor among its other events, and takes at most 64 signals in
   one pass.
5. If the command is suspended, the tool gives the same signal and CONT their default action, unblocks
   both, and suspends itself. When it is continued, it puts everything back.
6. To end by the signal of the command, it resets and unblocks that signal, as before.

If the command has to take the place of the tool, because its output cannot be captured, all actions and
the mask are put back first, as before.
