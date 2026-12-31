# Research: Transparent Command Capture

**Date**: 2026-12-27 | **Plan**: [plan.md](./plan.md)

Measurements come from throwaway prototypes on the development machine (Linux 7.0, 8 cores, ext4,
Rust 1.101, SQLite 3.55.0). The first release supports Linux only. Nothing has been run on
macOS; [macOS checks](#macos-checks) lists what to confirm before adding it. Decisions below that
mention macOS describe that later step.

## Measured results

Prototype, before the design was settled:

| Question | Result |
|----------|--------|
| Time added to a short command (`/bin/true`, median of 200) | 1.5 ms (target: under 25 ms) |
| 1 GB to `/dev/null`, compared with `cat` | 294 ms against 220 ms: +30% to +40% (target: at most +25% or 150 ms) |
| 4 GB to `/dev/null`, compared with `cat` | 967 ms against 850 ms: +14% |
| Peak memory while forwarding 10 GB | 13.8 MiB (target: under 64 MiB) |
| 100 simultaneous first-ever runs, 5 rounds | 500 of 500 recorded, slowest 74 ms |
| Full-screen programs with the design in R2 | 11 of 11 usable, in two rounds |
| Rust heap allocations after startup | 0, with SQLite running on a second thread |

Finished tool, release build, measured with `tests/performance.rs` on 2026-12-27 (Linux 7.0, 8 cores,
encrypted NVMe SSD):

| Criterion | Target | Result |
|-----------|--------|--------|
| SC-002: 20 rounds of 100 runs at once | all recorded | 2,000 of 2,000, median round 78 ms, slowest 86 ms |
| SC-003: delay until output is visible | 50 ms | median 0.13 ms, slowest 0.3 ms (direct: 0.08 ms and 0.2 ms); first line of a run 1.4 ms, of the very first run 17 to 45 ms |
| SC-004: short command | +25 ms | 0.41 ms direct, 1.82 ms recorded: +1.4 ms (slowest run 44 ms) |
| SC-004: 1 GB to a file | +150 ms | 223 ms direct, 284 ms recorded: +61 ms |
| SC-004: 1 GB to another program | +150 ms | 294 ms with one more `cat`, 369 ms recorded: +75 ms |
| SC-005: memory for 10 GB | 64 MiB | 16.3 MiB, and 31.3 MiB with the largest last part |
| SC-009: 5 GiB recorded with a limit of 1 GiB | 1,024 MiB | at most 1,020 MiB, 11 runs kept |

The times are medians, as SC-004 asks for. Three things stand out:

- **Slowest runs**: About every fourth of several 1 GB runs in a row finds a log above 256 MiB and has
  to merge it (R7). It then took 0.4 to 4 seconds instead of 0.3, depending on how busy the disk was.
- **The very first run**: Its first output waits until the new store is safely on disk. On a slower
  disk this can take longer than the 50 ms of SC-003. It happens once per store.
- **Another program as the reader**: The tool adds one more pipe between the command and the reader,
  so it is compared with a pipeline that has one more `cat`. Compared with a pipeline without it,
  1 GB takes about 140 to 160 ms longer.

The build for aarch64 was tried in an emulator only: output, exit codes, signals and records were
correct. Speed and the full test suite on such a machine have not been checked.

## Decisions

### R1. SQLite through `libsqlite3-sys`, not `rusqlite` or DuckDB

- **Decision**: SQLite, built into the binary with the `bundled` feature of `libsqlite3-sys` 0.41.0.
  `libc` 0.2.192 is the only other direct dependency.
- **Rationale**: Each run is its own process writing to a shared store. SQLite handles that, while
  DuckDB's file format allows [one writing process at a time][duck]. Using the C interface directly
  keeps SQLite's memory outside Rust's allocator, so a check on Rust's allocator covers exactly the
  project's own code (Principle III).
- **Alternatives**: `rusqlite` is more convenient but allocates on the Rust heap, which would blur
  that check. DuckDB can still query the SQLite file for analysis.

### R2. One terminal per stream, with modes and keys passed through

- **Decision**: For each stream of the tool that is a terminal, the command gets its own
  pseudo-terminal with output processing turned off. The command keeps the real terminal as stdin
  and as its controlling terminal. The tool then does three things:
  1. copies the window size, and signals the command once a new size has not changed for 50 ms. The
     kernel's own signal comes too early, because the command's terminal does not have the new size
     yet. Signalling at once collided with the handling of that first signal: `less` missed 15 of 72
     changes on a busy machine, and 0 of 144 with the pause;
  2. copies terminal modes that the command sets on its pseudo-terminal to the real terminal;
  3. passes keystrokes to the stderr terminal while a program holds that one in raw mode. The
     program gets 20 ms to take each key from stdin first: `more` waits for a key there before it
     reads it from stderr, and hung in 13 of 48 trials without this delay (0 of 200 with it). Keys go
     to the stdout terminal in the same way, but only if a program of the tool's own group has opened
     that terminal a second time just for reading. The `less` of BusyBox does so, as the system tests
     on Alpine showed. Without this condition, editors would lose keys: they set raw mode on stdout
     too, but read from stdin, and may be busy for more than 20 ms.
- **Rationale**: Separate terminals alone are not enough. Without step 2, `curses` programs, `nano`
  and `htop` ignore keys. Without step 3, `less`, `more`, `man` and `git log` hang, because pagers
  [read the keyboard from the terminal behind stderr][less].
- **Alternatives**: One shared pseudo-terminal, as `script` uses, merges stdout and stderr. Plain
  pipes were ruled out by the clarification of FR-009.
- **Known limit**: A program that sets raw mode on the stderr terminal but reads keys from stdin, and
  takes longer than 20 ms to do so, competes with step 3 for keystrokes.
- **Known limit** (approved by the requester on 28 December 2026): The tool may not see which files the
  program of a different user has open. The `less` of BusyBox then gets no keys, for example with
  `logrun doas less FILE`.

### R3. One main loop, one storage thread

- **Decision**: The main loop waits on signals, both sources, both sinks and storage notices. It
  uses `poll` on Linux and `select` on macOS. The storage thread owns the database connection and
  receives data through an 8 MiB queue. A second queue with a single entry carries the request to
  stop, so that it gets through even when the first is full.
- **Without work, both sleep.** Everything that concerns the storage thread wakes it. It used to look
  for work once a second as well, and that did harm in a system whose memory was used up: each time,
  its code had to be read from the disk again, which kept the kernel from ending the program that
  took the memory. In emulated systems, this lasted more than 5 minutes in 5 of 8 cases. Without the
  regular look, the longest of 8 took 145 seconds. At a terminal, the main loop still looks for
  changes every 50 ms (R2).
- **Rationale**: On macOS, [`poll` does not support devices][poll], which includes terminals.
  `select` cannot watch descriptors of 1024 and above, so in that case the tool runs the command
  without recording (R9).
- **Alternatives**: One thread per stream, as `logrun.md` suggests, spreads run state over several
  threads and conflicts with Principle VI.

### R4. Never block while writing output

- **Decision**: Write only when the sink is ready. If the sink is a pipe, write up to its capacity
  when it is empty and one atomic block (`PIPE_BUF`) otherwise.
- **Rationale**: A blocked write would stop signals and the other stream. This costs about 5%
  compared with a blocking copy. Always writing single blocks costs about 22%.
- **Alternatives**: `O_NONBLOCK` on stdout would also affect other programs that share it.
  `RWF_NOWAIT` was fastest but exists only on Linux.

### R5. Start the command with `posix_spawn` and an unmodified environment

- **Decision**: Look up the program ourselves, start it with `posix_spawn`, and skip Rust's normal
  start-up code with `#![no_main]`. If the system reports an unknown executable format, run the file
  with `/bin/sh`, as `execvp` does.
- **Rationale**: Rust's start-up code ignores SIGPIPE, and `std::process::Command` resets signal
  settings in the child, so the command could see different settings than in a direct run. The probe
  confirmed that `#![no_main]` keeps the inherited setting.
- **Rules**: Signals ignored on entry stay ignored. All descriptors of the tool close on exec,
  inherited ones stay open, and a stream that was closed on entry stays closed.

### R6. Signals

- **Decision** (extended by [spec 008](../008-pass-on-signals/research.md), which has the reasons):
  All 62 signals that a program can receive are received in one of two ways. For most of them, a
  handler only writes the signal and its sender to a pipe. Signals that report a fault of a program
  (ILL, TRAP, ABRT, BUS, FPE, SEGV, SYS), and those that were ignored on entry, stay blocked and are
  read from a `signalfd`. CHLD always has a handler. The main loop decides:
  - INT, QUIT, TSTP, TTIN and TTOU sent by the kernel come from the terminal and have already
    reached the command, so they are not passed on. The same goes for HUP, unless the tool leads the
    session: then the kernel tells only the tool that the terminal is gone. Only the reason that the
    kernel gives tells the sender. A sender with the number 0 is a process outside the container.
  - CHLD, CONT and WINCH from the kernel, PIPE and WINCH from the tool itself, and everything from
    the command are not passed on either. Nor is a CONT that has already continued the command, or a
    WINCH within 150 ms after the kernel has announced a new window size.
  - Everything else is passed on: signals from other processes, and kernel timers (ALRM) that were
    set before the tool replaced its caller.
  - When the command stops, the tool finishes its current transaction, forwards what is left and
    stops itself. It passes on CONT when resumed.
  - Once the command has exited, HUP, INT, QUIT, TERM or ABRT ends the wait for leftover output,
    unless it was ignored on entry. The tool still ends the way the command ended.
  - To end by the same signal, the tool turns off core dumps for itself, restores the default action
    and raises the signal.
  - A fault of the tool itself ends it at once and is not passed on.
- **Rationale**: Only the main loop signals and reaps the command, so a signal can never reach a
  recycled process ID. This makes the `waitid` workaround in `logrun.md` unnecessary.
- **Known limit**: If another process signals the whole process group, the command receives the
  signal directly and again from the tool. The two cases cannot be told apart.

### R7. Database settings

- **Decision**: Write-ahead logging, `synchronous=NORMAL`, 16 KiB pages, incremental auto-vacuum and
  an 8 MiB hard memory limit. On macOS also `checkpoint_fullfsync`. Automatic checkpoints are off.
  The log is merged once it exceeds 4 MiB:
  - during a run while no output is waiting, but only after the run has lasted 10 ms for each MiB of
    the log, so that a pause is likely to be long enough;
  - at the end of a run if the log is no larger than 8 MiB, or larger than 256 MiB.
- **Rationale**: SQLite documents that this mode [can lose recent transactions in a power failure
  but does not corrupt the file][wal], which is what the spec asks for. Moving checkpoints out of
  the busy phase raised write speed from about 390 to 1,900 MiB/s.
  Merging waits for the disk twice. For the 65 MiB of a long output that took between 0.1 and 2
  seconds on the development machine, depending on how busy the disk was, so the end of a run must
  not wait for it (SC-004).
- **Alternatives**: 4 KiB pages reached 1,230 MiB/s; 32 and 64 KiB pages gained little more. Merging
  at the end of every run, as first planned, made runs with 1 GB of output 0.1 to 0.8 seconds longer
  (median, over three measurements).

### R8. Creating the store

- **Decision**: Build the store under a temporary name with mode 0600, sync it, `link` it to its
  final name, then sync the directory. If the name already exists, another run was first: use theirs.
- **Rationale**: Other runs can never see a half-built store. This passed the 100-run test.

### R9. When something fails

- **Decision**:
  - If capture cannot be set up at all (no descriptors, terminal or thread), warn and replace the
    tool with the command, unrecorded. The storage thread opens the store only once the command has
    been started. Before that, the store could take the last descriptors: with 11 or 12 allowed files,
    the command was then not run at all, as the system tests showed.
  - If storage fails or uses up its 5 seconds, stop recording and keep forwarding. The main loop
    sends a stop request through its queue. The storage thread checks for it inside SQLite's busy and
    progress callbacks, so it also ends a call that is still running.
  - The storage thread then makes at most 10 attempts to mark the run incomplete, the first at once
    and the others after pauses that double from 1 second (about 8.5 minutes in total). The main
    loop never waits for this. If no attempt succeeds, the record stays `unfinished`.
  - Print the warning after the command's last output, so that it does not land inside it.
- **Rationale**: The command's result comes first (FR-021, FR-022).

### R10. Telling dead runs from running ones

- **Decision**: Each run holds a lock on one byte of a separate lock file, at the position of its
  run ID. The lock is taken inside the transaction that creates the record, before it is committed,
  so no other run can ever see a new record without its lock. An unfinished run whose byte is not
  locked has died and may be deleted (FR-026).
- **Rationale**: The system releases the lock however the tool dies. A stored process ID could be
  reused by another program.

### R11. Keeping the store within its limit

- **Decision**: After a run is recorded, delete the oldest finished runs, one per transaction, until
  all output fits into the limit minus two reserves: 1/8 of the limit, at most 256 MiB, for the log,
  and as much, at most 160 MiB, for the next run. Space of deleted runs is used again. Only if the
  file is still too large, for example after a very long run or a change of the setting, shrink it in
  steps of 1 MiB. If file and log together exceed the limit, merge the log.
- **Rationale**: Deleting takes a few milliseconds, because SQLite only notes which pages are free.
  Shrinking moves pages and waits for the disk. With the reserves, a store at its limit needs that
  only rarely: a run of 64 MiB takes 84 ms (median) there, instead of 875 ms when the file was cut
  back after each run. With the default limit, the reserves are 4% of the store.
- **Steps when shrinking**: Shrinking 64 MiB in one step grew the log to 68 MB. In steps it stayed
  below 6 MB, and no step took longer than 15 ms, so other runs are not held up.

### R12. Bounded number of segments per run

- **Decision**: Output that arrives on one stream within 10 ms is stored as one segment. After 8,192
  segments, output is collected into segments of 64 KiB. The segment being filled is still saved at
  every commit and replaced as it grows, so FR-015 also holds for slow programs.
- **Rationale**: A program that prints single characters for days would otherwise create millions of
  rows. Only the precision of arrival times suffers.

## macOS checks

These have to pass on a Mac before work on macOS support starts:

1. **No output lost at exit.** macOS can [discard unread terminal output][ptyloss] when the last
   writer closes. Plan: keep our own copy of the terminal open until the command has exited and its
   output is drained. Background processes that write later may still lose their last bytes.
2. `select` works on pseudo-terminals and pipes, and reports a closed reader.
3. Terminal modes set by the command can be read from the tool's side.
4. Signals from the keyboard arrive with sender process ID 0.
5. The full-screen program test passes with the versions Apple ships.

If check 1 or 3 fails, R2 has to be revised for macOS.

## Speed target

SC-004 first allowed 25% extra time for 1 GB, which the prototype missed. The requester has since
changed it to 25% or 150 milliseconds, whichever is greater. The prototype meets that: in all
variants tried, it added 71 to 95 ms for 1 GB. For 4 GB it added 14%.

[duck]: https://duckdb.org/docs/1.4/connect/concurrency
[less]: https://sources.debian.org/src/less/668-1/ttyin.c
[poll]: https://groups.google.com/g/darwin-dev/c/p-LkvsEtRHI
[wal]: https://www.sqlite.org/compile.html
[ptyloss]: https://developer.apple.com/forums/thread/663632
