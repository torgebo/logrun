# Research: Transparent Command Capture

**Date**: 2026-12-27 | **Plan**: [plan.md](./plan.md)

Measurements come from throwaway prototypes on the development machine (Linux 7.0, 8 cores, ext4,
Rust 1.101, SQLite 3.55.0). The first release supports Linux only. Nothing has been run on
macOS; [macOS checks](#macos-checks) lists what to confirm before adding it. Decisions below that
mention macOS describe that later step.

## Measured results

| Question | Result |
|----------|--------|
| Time added to a short command (`/bin/true`, median of 200) | 1.5 ms (target: under 25 ms) |
| 1 GB to `/dev/null`, compared with `cat` | 294 ms against 220 ms: +30% to +40% (target: at most +25% or 150 ms) |
| 4 GB to `/dev/null`, compared with `cat` | 967 ms against 850 ms: +14% |
| Peak memory while forwarding 10 GB | 13.8 MiB (target: under 64 MiB) |
| 100 simultaneous first-ever runs, 5 rounds | 500 of 500 recorded, slowest 74 ms |
| Full-screen programs with the design in R2 | 11 of 11 usable, in two rounds |
| Rust heap allocations after startup | 0, with SQLite running on a second thread |

The 1 GB case is within the 150 ms that SC-004 allows. Saving the first 64 MiB costs roughly 75 ms however long the output is,
and `head -c 1000000000 /dev/zero` prints 4.5 GB per second, so the whole command lasts only 220 ms.
See [Speed target](#speed-target).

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
  1. copies the window size, and signals the command after a change;
  2. copies terminal modes that the command sets on its pseudo-terminal to the real terminal;
  3. passes keystrokes to the stderr terminal while a program holds that one in raw mode.
- **Rationale**: Separate terminals alone are not enough. Without step 2, `curses` programs, `nano`
  and `htop` ignore keys. Without step 3, `less`, `more`, `man` and `git log` hang, because pagers
  [read the keyboard from the terminal behind stderr][less].
- **Alternatives**: One shared pseudo-terminal, as `script` uses, merges stdout and stderr. Plain
  pipes were ruled out by the clarification of FR-009.
- **Known limit**: A program that sets raw mode on the stderr terminal but reads keys from stdin
  competes with step 3 for keystrokes. This is expected for `dialog` when its stdout is captured,
  and has not been tested.

### R3. One main loop, one storage thread

- **Decision**: The main loop waits on signals, both sources, both sinks and storage notices. It
  uses `poll` on Linux and `select` on macOS. The storage thread owns the database connection and
  receives data through an 8 MiB queue. A second queue with a single entry carries the request to
  stop, so that it gets through even when the first is full.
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

- **Decision**: Handlers only write the signal and its sender to a pipe. The main loop decides:
  - INT, QUIT and HUP sent by the terminal have already reached the command, so they are not passed
    on. Those sent by another process are.
  - TERM, USR1, USR2 and ALRM are always passed on.
  - When the command stops, the tool finishes its current transaction, forwards what is left and
    stops itself. It passes on CONT when resumed.
  - Once the command has exited, HUP, INT, QUIT or TERM ends the wait for leftover output. The tool
    still ends the way the command ended.
  - To end by the same signal, the tool turns off core dumps for itself, restores the default action
    and raises the signal.
- **Rationale**: Only the main loop signals and reaps the command, so a signal can never reach a
  recycled process ID. This makes the `waitid` workaround in `logrun.md` unnecessary.
- **Known limit**: If another process signals the whole process group, the command receives the
  signal directly and again from the tool. The two cases cannot be told apart.

### R7. Database settings

- **Decision**: Write-ahead logging, `synchronous=NORMAL`, 16 KiB pages, incremental auto-vacuum and
  an 8 MiB hard memory limit. On macOS also `checkpoint_fullfsync`. Automatic checkpoints are off:
  the storage thread runs one when it is idle and the log exceeds 4 MiB, or at once above 256 MiB.
- **Rationale**: SQLite documents that this mode [can lose recent transactions in a power failure
  but does not corrupt the file][wal], which is what the spec asks for. Moving checkpoints out of
  the busy phase raised write speed from about 390 to 1,900 MiB/s.
- **Alternatives**: 4 KiB pages reached 1,230 MiB/s; 32 and 64 KiB pages gained little more.

### R8. Creating the store

- **Decision**: Build the store under a temporary name with mode 0600, sync it, `link` it to its
  final name, then sync the directory. If the name already exists, another run was first: use theirs.
- **Rationale**: Other runs can never see a half-built store. This passed the 100-run test.

### R9. When something fails

- **Decision**:
  - If capture cannot be set up at all (no descriptors, terminal or thread), warn and replace the
    tool with the command, unrecorded.
  - If storage fails or uses up its 5 seconds, stop recording and keep forwarding. The main loop
    sends a stop request through its queue. The storage thread checks for it inside SQLite's busy and
    progress callbacks, so it also ends a call that is still running.
  - The storage thread then makes at most 10 attempts to mark the run incomplete, with pauses that
    double from 1 second (about 17 minutes in total). The main loop never waits for this. If no
    attempt succeeds, the record stays `unfinished`.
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

- **Decision**: After a run is recorded, merge the write-ahead log and cut it back to 4 MiB. Then
  compare the size of the database file plus its log with the limit. If it is over, delete the
  oldest finished runs, one per transaction, and shrink the file in steps of 1 MiB.
- **Rationale**: Shrinking 64 MiB in one step grew the log to 68 MB. In steps it stayed below 6 MB,
  and no step took longer than 15 ms, so other runs are not held up.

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
