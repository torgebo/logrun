# Research: Pass On All Signals

All trials were made on 31 December 2026 on the requester's computer (x86_64, Linux 7.0). The prototype
is the present program with about 230 new and 100 removed lines. It is not part of the project.

## R1: Most signals through the handler, seven through a descriptor

**Decision**: The signals are divided into two groups.

| Group | Signals | Way to the main loop |
|-------|---------|----------------------|
| Handled | All others, 55 | As before: the handler writes number, reason and sender into a pipe |
| Read | ILL, TRAP, ABRT, BUS, FPE, SEGV, SYS, and those that were ignored when the tool started (R3) | They stay blocked, and the main loop reads them from a descriptor (`signalfd`) |

KILL and STOP cannot be received by any program.

**Rationale**: The first seven are what the system raises when a program makes a mistake. If the tool
makes one, it has to end at once (FR-007). With a handler, it would first have to find out whether the
signal is about itself, then restore the default action and raise the signal again. The constitution
allows a handler only to queue (Principle VI), and the state of the program is already corrupt at this
point.

If such a signal is blocked, the kernel does the right thing by itself: it ends a program that raises a
blocked one through its own mistake, exactly as without a handler. If another process sends the same
signal, it waits to be read.

**Tried**: A small program blocked all seven and then caused each of them: invalid memory access, invalid
instruction, breakpoint, division by zero, access behind the end of a file, forbidden system call, and
`abort()`. It ended by the expected signal every time, on the first and on a second thread. The prototype
with a deliberately failed check ended by ABRT with its usual message.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| A handler for all 62 that recognizes its own mistakes | Breaks Principle VI. For a forbidden system call, returning from the handler would even let the tool go on |
| All signals through the descriptor | If several signals wait, the kernel hands them over by number, not by time. This would concern all signals, whenever the tool is busy. Blocking TTOU and TTIN also changes what the terminal allows the tool to do |
| Passing on only signals that are known to be in use | The list would never be complete, and all others would still kill the tool |

The way through a descriptor has one disadvantage: if one of the seven and another signal arrive within
the same pass of the main loop, usually less than a millisecond, their order can change. In a direct run
the kernel changes the order in this case, too.

**macOS** has no `signalfd`, but its `kqueue` reports blocked and ignored signals. The two groups are
therefore a matter of the platform layer, and the main loop sees only events.

## R2: Who sent a signal

**Decision**: Only the reason that the kernel states (`si_code`) decides whether a signal comes from the
system. A process number of 0 means a sender that the tool cannot see, and counts as another process.

**Rationale**: Today, the number 0 is taken as a sign of the kernel. This is fault 1: a sender outside
the container also has the number 0. The kernel does not allow programs to pretend this reason to others.

| Situation | Reason | Process |
|-----------|--------|---------|
| Ctrl-C at a terminal | kernel | 0 |
| `kill` in the same container | process | its number |
| `podman kill`, or any sender outside | process | 0 |
| The tool writes to a closed pipe (PIPE) or beyond `ulimit -f` (XFSZ) | process | its own number |
| Timer from before the start (ALRM, VTALRM, PROF) | kernel | 0 |

**Tried**: With the tool as the first process of a PID namespace, HUP, INT, QUIT, ABRT, USR1, TERM, TSTP,
WINCH, 33 and 40 were sent from outside. Today's version passed on 2 of the 10, the prototype all. In
real containers, `podman stop` with INT, QUIT and TERM ended the command by itself in 60 of 60 trials.
Today's version was killed by force after INT and QUIT.

Tests can send a signal with the process number 0 without a container, through the system call
`rt_sigqueueinfo`. This works for normal users and on GitHub, where creating namespaces is restricted.

## R3: Signals that were ignored when the tool started

**Decision**: Their action is left alone, so that the command inherits it. In addition, the tool blocks
them and reads them from the descriptor. CHLD is the known exception: the tool has to handle it.

**Rationale**: Planning showed that these signals are lost today. In a script, `logrun server &` starts
with INT and QUIT ignored, as the shell demands. If the server then handles INT, `kill -INT` works in a
direct run, but not through the tool, because the tool itself still ignores the signal. FR-001 allows no
such gap.

A blocked signal is kept by the kernel even if it is ignored. For everything else that the tool does, for
example writing to a terminal in the background, "blocked" and "ignored" have the same effect. So nothing
else changes for the tool.

**Tried**: All 62 signals ignored before the start, and a command that receives them anyway: 62 of 62
arrived once. In an interactive shell with `stty tostop`, a run with ignored TSTP, TTIN, TTOU and CONT
behaved like the direct run and today's version, in the background, with Ctrl-Z, and with a command that
sets TSTP back to its default and is then suspended and resumed.

**Consequences**:

- After the end of the command, these signals still have no effect on the tool, as with `nohup`.
- To suspend itself, the tool has to unblock the signal for this moment.

**Alternative considered**: Installing the handler once the command has started. The tool would then
react differently to TTOU: writing to a terminal in the background would be interrupted and repeated
forever.

## R4: The signals 32 to 34

**Decision**: They belong to the handled group. The tool asks the kernel for the action that musl has
just installed for another signal, and gives the kernel the same one for these three.

**Rationale**: musl refuses to install a handler for them, because it keeps them for its own threads. The
tool uses none of the functions that need them. A handler needs a small piece of code to return, which
differs between architectures. Copying the finished action provides it without assembly code.
`src/platform/linux.rs` already calls the kernel directly to reset these signals.

They could also be read from the descriptor, but musl unblocks two of them in each new thread. One that
arrived there would kill the tool.

**Also found**: musl removes 32 to 34 from the mask of the main thread when it starts a program. If they
were ignored at the start (R3), they would be lost from then on. The tool therefore sets its mask again
right after the start of the command. This is no rare case: glibc lets some programs start with 32 and 33
ignored.

The same happens in `src/platform/terminal.rs`, which blocks TTOU while it changes the settings of the
terminal. It restores the mask with musl's `pthread_sigmask`, which leaves 32 to 34 out. With the
prototype, these three were lost after the command had called `stty` (3 of 3 trials), while 40 arrived.
The function therefore has to use `change_signal_mask`, which asks the kernel directly.

## R5: The storage thread receives no signals

**Decision**: The thread blocks all signals itself as its first step, by asking the kernel directly.

**Rationale**: A comment in `src/platform/signals.rs` says that threads started with all signals blocked
never receive one. In fact, 33 and 34 are not blocked there, because musl unblocks them. After R4, a
signal that arrived in this thread would only be queued, so nothing depends on this step. It makes the
statement true, and keeps system calls of the thread from being interrupted. Until the thread has run its
first step, the handler covers it.

## R6: What is passed on

**Decision**: While the command is running, every signal is passed on, except in the cases of this table.

| Not passed on | Reason |
|---------------|--------|
| Sent by the command itself | It need not be told. As before |
| INT, QUIT, TSTP, TTIN, TTOU from the kernel, and HUP unless the tool leads the session | They have reached the command as well. As before |
| CHLD, WINCH and CONT from the kernel | They are about the tool's own child, or have reached the command as well. As before |
| PIPE from the tool itself | The command notices the closed output when it writes. As before |
| CONT that has just continued the command, or that continues the tool | See R7 |
| WINCH that repeats the news of a window size | See R8 |

Independent of that, CHLD makes the tool look after its child, and WINCH makes it look at the window
size.

XFSZ from the tool itself is passed on, as before: it can only come from output of the command, which
would have received it in a direct run.

## R7: CONT exactly as often as today

**Decision**: Two rules.

1. While the tool suspends itself, CONT has its default action. Continuing the tool therefore creates no
   event. As today, the tool then sends CONT to the command if that is still stopped.
2. When CONT arrives, the tool first asks what happened to the command. If it is stopped, it gets CONT.
   If it has been continued since the last look, it has received its own CONT, and nothing is sent.
   Otherwise, CONT is a message and is passed on.

**Rationale**: After Ctrl-Z and `fg`, the shell sends CONT to the whole group. Passing it on would tell
the command twice, which programs such as editors answer by drawing the screen again. The second rule
covers a group that was stopped with STOP: there the tool does not suspend itself, but is stopped by the
system.

**Tried**: Ctrl-Z and `fg`, the same twice, with `bg` in between, and STOP to the group and `fg`. Each
was done four times directly, with both versions, and with one run inside another. The counts of all
variants were the same as in the direct run.

**Exception**: Bash 5.3 sends CONT to the whole group even if `fg` is typed for a job that is running
already, for example after `bg`. Bash 5.2 does not. The tool cannot tell this from a signal to itself, so
the command mostly gets it twice (21 of 24 trials, once with the previous version). This is the known
limit about signals to a whole group. The job was not suspended, so FR-006 does not cover it.

## R8: A new window size is not reported more often

**Decision**: A WINCH from another process is not passed on if the kernel has announced a new size within
the last 150 ms and the tool is in the foreground of its terminal. The limit is a named constant, three
times the interval at which the tool looks at the terminal.

**Rationale**: The kernel announces a new size to the whole foreground. This is often too early, because
the terminal of the command does not have the new size yet. The tool therefore repeats the news to the
whole group after 50 ms. If the tool runs inside another run, the outer one also repeats it, and for the
inner one this looks like a message from another process.

No request gets lost: a program that takes WINCH for a request has received one within these 150 ms. This
is an exception to FR-001, which the requester approved on 31 December 2026.

**Tried**: Signals received for each new size, 40 or 48 changes each. The highest number is one from the
kernel plus one for each run of the tool.

| Arrangement | Today | Without this rule | With this rule |
|-------------|-------|-------------------|----------------|
| One run | 2 | 2 | 2 |
| Run inside a run | 2 to 3, mean 2.77 | 2 to 4, mean 3.0 (12 changes) | 2 to 3, mean 2.70 |
| Three runs inside each other | 2 to 4, mean 3.55 | Not tried | 3 to 4, mean 3.73 |
| Run inside a run, output of the inner one to a file | 2 to 3, mean 2.90 | Not tried | 2 to 3, mean 2.88 |

**The finished program**, in the same way: one run 2 before and now. Run inside a run 2 to 3, mean 2.90
before and 2.92 now. Three runs inside each other 3 to 4, mean 3.77 and 3.62. Output of the inner run to
a file 2 to 3, mean 2.92 and 2.77.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| Never passing on WINCH from the parent process | Service managers written as scripts are the parent process, and their request would be lost |
| Remembering only the tool's own repetition | Works as well, but not if the output of the inner run goes to a file |
| Recognizing the outer tool by its program file | It also passes on real requests, which would then be lost |

## R9: Signals before the start and after the end

**Decision**:

- **Before**: The handlers are installed at the same moment as today, after Git information has been
  looked up. What arrives between that and the start of the command, about a millisecond, is passed on
  once the command runs. This already holds for the usual signals.
- **After**: HUP, INT, QUIT, TERM and now ABRT end the wait for leftover output. TSTP, TTIN and TTOU
  suspend the tool, as before. All others have no effect.
- **When the tool ends itself**: If the kernel reports a fault of the tool without ending it, the tool
  stops with a message. The only known case is a notice about faulty memory, which has to be switched on.

**Tried**: All 62 signals after the end of the command. The five ended the wait at once, with the exit
status of the command. The others changed nothing. TSTP, TTIN and TTOU had no effect either, because the
run did not belong to a shell with job control. Today, 46 of the 62 kill the tool, and the record stays
`unfinished`.

## R10: The same result as in a direct run

**Tried** with the prototype, all by sending to the tool alone:

| Question | Today | Prototype |
|----------|-------|-----------|
| A command that receives each signal: arrives exactly once | 11 of 62 | 62 of 62 |
| The same from a sender with the number 0 | Not tried | 62 of 62 |
| `sleep`: same end as in a direct run, no process left | Different for most | 62 of 62, three times |
| Ten signals at once, to a running and to a stopped tool: same signals in the same order as in a direct run | The tool dies | Yes, also the three real-time signals of the same number |

The unit tests and those of 10 test files passed with the prototype unchanged, on x86_64 Ubuntu. `style`,
`performance` and `portability` were not run, because the prototype was not written to their rules.

**Handler mask**: If several signals wait at once, the kernel starts their handlers one inside the other,
so that the last one runs first. While a handler runs, all other signals are therefore blocked.

## R11: Cost

Measured with release builds of the finished program and of the version before it, 1,500 runs of `true`
each, in turns. Other work kept the computer busy, so all times are longer than those of the prototype
(2.275 and 2.290 ms), and the first of three measurements was the quietest:

| | Before | Now |
|---|-------|-----|
| Median, three measurements | 4.391, 7.398, 6.573 ms | 4.411, 7.344, 6.663 ms |
| 90% of the runs are quicker than | 5.834, 10.824, 11.262 ms | 5.821, 11.272, 11.514 ms |
| System calls of a run with an existing store | 390 to 394 | 565 |
| Largest memory use | 2,852 KiB | 2,852 KiB |
| Size of the program file | 3,009,544 bytes | 3,009,600 bytes |

SC-006 allows 1 ms. During a run, one more descriptor is watched. No memory is allocated.

**Errors**: Setting an action and a mask cannot fail with valid values, so a failure is a fault of the
tool (an assertion). Otherwise, the test that lets every call fail in turn would need 110 more rounds.
Creating the descriptor can fail, for example without free descriptors. Then the command runs without a
record, as when a pipe cannot be created. This failure gets its own place in the fault injection.

## R12: Tests

**Decision**: A small Perl script that asks the kernel directly receives the signals and prints number,
reason and sender. Perl is already needed by the tests, and its C library would not hand over 32 to 34.
No helper program has to be built, and the tests need no `unsafe`.

System tests get the scenario C33 with a Python script in the same manner, because Python is what the
test systems have. As administrators, they can create a PID namespace without any container software.
This works on all supported systems.

The quickstart checks real containers with podman, because neither GitHub nor the test in the Alpine
container can start others reliably.
