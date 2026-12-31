# Research: Slow and Failing Disks

All measurements were made on 29 December 2026 on the requester's computer (x86_64, 8 processors, SSD,
Linux 7.0), those with slow or failing disks in the virtual machines of spec 002. The computer was busy
with other programs during most of them. That hardly matters for a disk that is limited to 1 MB per
second, but measurements of milliseconds were only used from quiet moments. The prototype is a changed
copy of the tool and not part of the project.

## R1: What keeps the tool waiting

**Finding**: Three different things, of which only the first was known.

1. **The merge.** Saved output first goes into SQLite's write-ahead log. Merging it into the database
   file waits for the disk twice, for all of the data at once. The kernel does not interrupt that, and a
   process ends only when all of its threads have ended
   ([002/R9](../002-linux-system-tests/research.md)).
2. **Ordinary writing.** While a large sync is running, even a small write into the log can get stuck,
   and on ext4 also reading, because both change a time stamp. The kernel's call stacks show it:
   `do_get_write_access` below `pwrite64` and `pread64`. The run that is stuck may hold the write lock of
   the store. Then all other runs wait as well.
3. **The memory of the process.** If the storage part waits for the disk because of a page in memory, the
   main thread can get stuck too, although it never touches the disk. Then even the output is held up. In
   prototypes, this lasted for nearly a minute. The tool of today shares its memory in the same way. It
   did not happen there in 11 attempts with two runs at once, but nothing rules it out.

**Finding**: A merge that has finished can start again from the beginning. SQLite notes how far it has
got only in the file for shared memory, and forgets that when the last program has closed the store. The
next run then finds a log of 80 MB and merges all of it again. The merge only counts once the log has
been emptied.

**Finding**: A large log also makes fast runs slower. After the store has been closed by everybody, the
next run reads the whole log. With 26 MB, that took 3,226 reads and, on a busy computer, about 8 ms.

## R2: Comparison of the solutions

Each run printed little, 8 MB, or 1 MB with a pause, one after the other, on a disk with 1 MB per second
and a store at its limit of 84 MiB. "Late" is an end more than 6 seconds after that of a direct run (5
seconds allowed, 1 second of tolerance).

| Variant | Runs | Late | Worst | Without a complete record |
|---------|------|------|-------|---------------------------|
| Tool of today | 22 | 13 | 20.9 s | 7 |
| A. Merge in a process of its own, one large sync | 72 | 3 | 11.8 s | 19 |
| B. As A, but the log is not emptied | 45 | 3 | 57.0 s | 2 |
| C. As B, storage in a process that shares the memory | 49 | 2 | 58.3 s | 4 |
| D. Merge in a process of its own, in small steps | 44 | 2 | 6.8 s | 3 |
| E. As D, storage in a process with its own memory | 44 | 0 | 5.1 s | 6 |
| **F. As E, and the log is emptied after the merge** | 90 | 0 | 5.1 s | 9 |
| **G. As F, and a log is merged from 4 MiB on, whatever its size** | 94 | 0 | 5.0 s | 6 |
| G with 100 KB per second | 38 | 0 | 5.0 s | 7 |

The systems were Debian 12 and 13, Ubuntu 22.04 and 26.04, AlmaLinux 8 and 10, Alpine 3.25 and Fedora 45,
but not all of them for each variant. Every run without a complete record had a warning.

**Decision**: G.

**Rationale**: Only a process with its own memory keeps the promise in all cases, because whatever gets
stuck there does not belong to the tool. The merge has to be separate from that, because it would
otherwise hold up the saving of the same run. The small steps keep the kernel from blocking everyone else
for long.

**What remains**: On ext4 and btrfs, some runs are not recorded, with a warning (all 13 of G were on
ext4). The disk is then busy with more than it can write in 5 seconds. On XFS, all 28 runs were recorded
even with 100 KB per second.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| Only a separate merge (A, B, D) | A much smaller change, but the tool still ended late in 2 or 3 of 44 to 72 runs |
| A thread that the tool does not wait for | Does not exist on Linux: a process ends when its last thread has ended |
| A process that shares the memory (C) | The queue could have stayed as it is, but see R1, point 3 |
| Merging in small parts within SQLite | SQLite only merges everything that is there. It notes progress only at the end |
| Never merging on a slow disk | The log would grow without limit, and each start would read all of it |
| Another database | The problem lies in the kernel. Any program that syncs its data has it |

## R3: Storage in a process of its own

**Decision**: The tool copies itself (`fork`) where it starts the storage thread today. At this moment it
has a single thread, as `fork` requires. The queue lies in memory that both processes share. Its lock and
its wake-up call come from the C library with the option for several processes
(`PTHREAD_PROCESS_SHARED`).

**Rationale**: `recorder.rs`, `store.rs` and the messages of the queue stay nearly unchanged. In the
prototype, all 88 tests on output, Git, signals, terminals and shared stores passed at once, and 131 of
138 others. The remaining 7 are explained in R8.

**Rules that follow from it**:

- The process closes everything except its connection to the tool, takes `/dev/null` as standard streams,
  `/` as working directory, and a session of its own. All signals stay blocked, as in the thread today.
  It calls `block_all` of spec 008 for that itself, because musl unblocks 33 and 34 in a new thread or
  program, and it must receive none of the 62 signals that the tool passes on. So nobody waits for it, and
  Ctrl-C does not reach it (FR-003).
- **If the tool dies**, the process has to end by itself. The prototype did not do that, and 59 processes
  were left after the tests. It now checks at least once a second whether its parent is still the tool. A
  signal at the death of the parent does not fit, because after an orderly end the process is supposed to
  go on.
- **If the process dies**, for example because memory is short, the tool must not wait for a lock that
  nobody releases. The lock is therefore a robust one, which reports the death of its holder, and every
  wait has a limit. The tool learns of the death through SIGCHLD. It is a storage failure with one
  warning. If an assertion has failed in the process, the tool stops with a diagnostic, as 001/FR-025
  demands.
- **If the output cannot be captured**, the tool replaces itself with the command. The parent keeps its
  number then, so the tool has to tell the storage process to stop before that.
- **After the tool has ended**, the process finishes the save in progress and marks the record once if
  necessary. The further attempts over 8.5 minutes, which today end with the tool, are only made while
  the tool is running. Between two attempts, no transaction may be open. In the prototype, such a
  transaction kept the next run from recording.
- Memory: the limit on allocations after the start has to be switched on in both processes.

**Alternatives considered**: Starting the program again instead of `fork` would cost about 1 ms for each
run. A pipe instead of shared memory would copy all output twice more and would lose the 8 MiB queue,
which bridges short delays.

## R4: The merging process

**Decision**: If the log is larger than 4 MiB after a run or in a pause of its output, the storage
process starts the program again under the name `logrun-merge`, with the path of the store. That process

1. takes the lock on byte 0 of the lock file, and ends if somebody else has it. Runs use the bytes from 1
   on, so earlier versions do not notice;
2. merges, and in doing so hands the data to the disk in steps;
3. repeats that until at most 64 pages (1 MiB) are left, which other runs have added in the meantime;
4. empties the log. Only for this it takes the write lock, for a moment, because hardly anything is left
   to write.

**Steps**: SQLite lets a program replace the functions of an open file. The process replaces two for the
database file, `write` and `sync`. After each step, it waits until the data is on the disk, with
`sync_file_range`. A step is between 64 KiB and 8 MiB long. It gets shorter if it takes more than 200 ms,
and longer below 50 ms. According to its manual page, `sync_file_range` alone does not make data safe.
The sync that SQLite asks for therefore still takes place, and the steps only leave little for it to do.

**Measured**: On a disk with 3 MB per second, 66 MB were in place after 23 seconds, nearly the speed of
the disk. While a run was recorded every 5 seconds, a complete merge began again about every 25 seconds.
With emptying the log, 32 MB were in place after 10 seconds, and the work did not come back in the
following minute.

**Why a new start and not `fork`**: SQLite keeps a list of its open files and locks in memory. A copy of
a process with an open store would take these locks for its own. The program file is started through
`/proc/self/exe`. If that fails, the storage process merges by itself after the record is complete. The
tool does not wait for that beyond its limit.

**Limit**: After 1 hour the process ends at the next step. In this time, a disk with 100 KB per second
writes 360 MB, more than the log may hold.

**Alternatives considered**: Opening the database file with `O_DSYNC` makes every single page wait, which
is slow on a hard disk. Limiting the merge to a part of the log needs an extension of SQLite
(`sqlite3_snapshot`).

## R5: Finding out that a disk has failed

**Finding**: Some kernels accept writes to a file system that has stopped working, and report the error
only at the next sync. Without a sync, the tool cannot know. On 5 of 11 systems, a small run then ended
without a warning, and on 2 of them the record was lost.

**Decision**: After the record is complete, the storage process syncs the log once, through the
connection that it has had since the start of the run. If that fails, the warning is the same as today:
`record N is incomplete: the disk failed to save data`. The tool waits for the answer for at most a tenth
of the duration of the run, and at most 1 second. Runs shorter than 100 ms are not checked. If there is
no answer in time, the tool ends without a warning.

**Measured**: On the five systems that say nothing today, and on Fedora, 26 of 26 runs showed the
warning, small runs as well as 10 MB with pauses of 0.2 seconds.

**Cost**: A sync takes 1.4 ms more for a short run on an SSD, and 0.4 seconds after 1 GB of output. That
is why it has a limit of its own and very short runs do without it. This changes the decision of spec 001
not to sync for each run (001/plan.md, resource estimates). A limit of 1 second instead of a shorter one
keeps a busy computer from hiding a failure.

**Only one at a time**: The check takes the same lock as the merge. If the lock is taken, the process
waits for it within the limit. So 100 runs on a slow disk do not leave 100 processes behind that all wait
for a sync.

**Alternatives considered**: `sync_file_range` without waiting only tells what the kernel knows already.
A sync before the end of each run without a limit is what the tool cannot afford on a slow disk.

## R6: Limits for outstanding data and for the store

**Decision**:

- The log is merged from 4 MiB on. The upper limit of 8 MiB for merging at the end of a run, and the rule
  that a run must have lasted 10 ms per MiB, are dropped. Both only served to keep the tool from waiting.
- If the log has more than 256 MiB, saving stops until the merge has caught up. The time counts as
  waiting for storage. After 5 seconds the run is given up with the usual warning (FR-007).
- Deleting old runs stays in the storage process. As before, the tool waits for it within its 5 seconds,
  so that on a fast disk the store is within its limit when the prompt comes back. If file and log are
  too large together, this includes waiting for the merge. If the time runs out, there is no warning,
  because the record is complete, and the work goes on without the tool.

## R7: Cost on a fast disk

Measured in turns with the tool of today, on a quiet computer:

| | Direct | Today | New, without the check | New, with the check |
|---|--------|-------|------------------------|---------------------|
| `true`, median of 400 | 0.56 ms | 2.51 ms | 2.46 ms | 3.93 ms |
| `true`, 90% are faster than | 0.68 ms | 2.89 ms | 2.89 ms | 4.36 ms |
| 1 GB of output, fastest of 12 | 0.23 s | 0.39 s | 0.37 s | 0.42 s (of 7) |
| 1 GB of output, median | 0.24 s | 0.53 s | 0.39 s | 0.77 s (of 7) |

The column with the check comes from an earlier series, in which the tool of today had a median of 0.40
s.

With the rules of R5, `true` is not checked, and after 1 GB the tool waits for at most 40 ms.

## R8: The existing tests on the prototype

219 of 226 tests passed. The style tests do not count here. The other 7:

| Test | Reason | Consequence |
|------|--------|-------------|
| `logs_are_merged_at_the_end_if_small_or_very_large` | The rule is dropped (R6) | The test changes with the rule |
| `the_log_is_merged_when_idle`, `old_runs_make_room_for_new_ones` | The merge is no longer finished when the tool ends | Wait for the merge as in R6 |
| `a_failed_sync_marks_the_record`, `a_failed_sync_during_the_run_does_not_stop_it` | The failure is set off in the merge, which is another process now | The check of R5 reports it. Injected faults need a place there |
| `lasting_failures_are_described` | A process left behind held a transaction open | Rule in R3 |
| `few_open_files_do_not_stop_the_command` | The storage process was not told that the tool had replaced itself | Rule in R3 |

## R9: Hanging disks

**Finding**: The solution covers them as well. In scenario C04, the disk was away for 15 seconds. On
Debian 12 and AlmaLinux 8, the tool ended after 3.4 seconds, a direct run after 3.3, with a complete
record and without a warning. On Fedora 45, it ended after 8.3 seconds with a warning, 5 seconds later
than a direct run. Until now, it ended only when the disk was back.

**Consequence**: The known limit of 27 December 2026 can be removed. C04 has to be changed, because it
expects it. A process of the tool stays until the disk answers. Nobody waits for it, but it cannot be
ended either, not even with SIGKILL.

## R10: What has not been tried

- Emulated aarch64 systems, and a real slow disk. A memory card, for example, also has a limit for the
  number of writes and not only for the amount.
- The death of the storage process, and forced ends of the merge at different moments. SQLite is made for
  the latter, but it is tested here for the first time together with replaced functions.
- Memory of both processes together (001/SC-005: under 64 MiB).
- macOS. It has `fork`, shared memory and locks between processes, but no robust locks and no
  `sync_file_range`. There, steps would need complete syncs. Nothing here rules macOS out.

## Sources

- SQLite: [write-ahead logging](https://sqlite.org/wal.html), [functions of a
  file](https://sqlite.org/c3ref/io_methods.html), [how to corrupt a
  database](https://sqlite.org/howtocorrupt.html), section on `fork`
- Linux manual pages: [sync_file_range(2)](https://man7.org/linux/man-pages/man2/sync_file_range.2.html),
  [fork(2)](https://man7.org/linux/man-pages/man2/fork.2.html),
  [pthread_mutexattr_setrobust(3)](https://man7.org/linux/man-pages/man3/pthread_mutexattr_setrobust.3.html)
