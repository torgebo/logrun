# Contract: Scenarios

What each corner case does, how it proves that its condition occurred, and what it expects. The
requirements that each one checks are in the [specification](../spec.md#requirements-mandatory).

"Direct" means: the same command on the same system without the tool. In every scenario, unless the
table says otherwise:

- Output on both streams and the outcome are the same as direct.
- There is one record, and it is `complete`.
- There is no message of the tool. "Warning" means exactly one line that starts with
  `logrun: warning:`.
- The store passes the integrity check of the database.

Commands go to the test system over a connection whose failure is reported as such and never taken for
the status of a command.

The tool is copied to `/usr/local/bin` and runs as `tester`, an account without special rights. It is
called by its full path, because not every system searches this folder.

## Storage

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C01 | The store disk has 8 MiB left, and a command prints 32 MiB. The same with a quota of 8 MiB for `tester` | `df` or the quota shows no space left | Warning. The record is not `complete`. After space is made, new runs are recorded |
| C02 | Store on a disk mounted read-only. Store in a folder of the administrator | Creating a file there fails for `tester` | Warning with the reason in words, no record |
| C03 | Errors for all writes are switched on during a run that prints 10 MB with a pause of 3 seconds in the middle, in which the tool has to sync, and off after it. Without such a pause, some systems do not report the failure (known limit, [research.md](../research.md), R17) | The kernel reports write errors for the disk | Warning with the reason in words. After the disk is mounted again, the store opens, and the record is missing or not `complete` |
| C04 | The disk stops for 2 seconds during the same run as in C03. In a second run, it stops for 15 seconds | The runner has the confirmation of both pause and resume, and a thread of the tool waits for the disk | 2 seconds: `complete`. 15 seconds: all output arrives and the warning appears within 5 seconds of extra time, and the record is not `complete`. The tool ends with the right status within 2 seconds after the disk responds again (known limit, [research.md](../research.md), R9). The time in which the computer saves the data of this disk does not count, because all test systems share the computer's disk. In emulation, the first stop also lasts longer than 5 seconds, because every command there takes many. Then the same is expected as in the second run |
| C05 | Three finished runs, then `sync`, then a power failure during a fourth | The identifier of the system start has changed, and a file written just before without `sync` is gone or empty | The three records are unchanged, the fourth is missing or not `complete`, and a new run is recorded |
| C06 | Runs with a store on the system's default file system and on one in memory, 20 at once on each | The type of the file system is the expected one | 20 records on each |
| C07 | 100 runs at once, without an existing store | There was no store, and all 100 ran at the same time | 100 records, one store. In emulation, each run is complete or reported as too slow |
| C28 | Store at its size limit, then `sync`. Disk limited to 1 MB/s, one run with a pause of 2 seconds, in which the tool merges the log, and three with 8 MB each. If a run takes 30 seconds, the disk gets fast again for its end. Then full speed and two more runs | Writing 4 MiB directly takes more than 3 seconds | The output is held up for at most 5 seconds. At most one warning, that storage held the command up. The tool ends with the right status, at the latest when the save in progress is finished (known limit, [research.md](../research.md), R9), so at most 10 seconds after the disk is fast again. At the end, the store is within its limit |

## Processes, sessions and services

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C08 | The system's memory is used up, first with the command as the preferred victim, then with the tool | The kernel reports which process it killed | Command: ends by SIGKILL like direct, and is recorded so. Tool: the record is `unfinished` with the output up to one second before, and the store is usable |
| C09 | Services: one ends by itself, one with status 3, one is stopped. With `systemd`, one more is stopped with `KillMode=process`, so that only the tool gets the signal | The service manager reports the service as running first | The service manager reports the same result as direct, and no process is left |
| C10 | Remote login runs a command, and the connection is cut | The login no longer exists | The command got SIGHUP. The record is completed with this signal |
| C11 | On a console of the system, in a remote login and in a terminal multiplexer: Ctrl-C, Ctrl-Z and `fg`, change of the window size, hidden input | The command reports a terminal of the expected size | The same reaction as direct. The signal for a new size can come twice ([cli.md](../../001-command-capture/contracts/cli.md), "Fixed limits"), so each new size counts and not each signal. The hidden input is neither shown nor in the record |
| C12 | `less`, `vi` and `nano` from the supplier: open, move, quit. In `vi`, also delete a row | The program shows the expected text, which was not on the screen before | Reacts to single keys, and the terminal has the same settings afterwards |
| C13 | In each common shell of the system: loop with Ctrl-C, pipeline that ends early, exit codes 0, 1, 126, 127 and 255 | The shell reports its name | The same status in each case |
| C14 | A command ends with SIGSEGV while crash dumps are collected | The direct run creates one dump | One dump, and it belongs to the command |
| C26 | A command ends by each signal that can end a program, 1 to 64. Another starts with 32 to 34 blocked | The direct run ends by the same signal | Same status, number and name in the record. The three are still blocked in the command |
| C33 | Each of the 62 signals that a program can receive is sent to the tool alone. HUP, INT, QUIT, ABRT, TERM, TSTP, WINCH and 33 are sent from outside a PID namespace whose first process is the tool. INT and QUIT are sent to a run that has started with both ignored | In the direct run, the command receives the same signals. Seen from the namespace, the sender has the number 0 | The command receives each signal exactly once |

## Users and restricted environments

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C15 | `tester` and `second` both use the tool with `umask 000` | Another new file is readable by everyone | Each has a store. Reading that of the other is refused |
| C16 | As the administrator on behalf of `tester`, and as a system account without a home folder | The effective user and the missing folder | With a home folder: a record in the store of the right user. Without: warning, no record |
| C17 | The program to run is on a file system with `noexec` | The direct run gives status 126 | Status 126, record `not_started` |
| C18 | In the supplier's container software with its default rules: without a terminal, without `/dev/pts` and `/proc`, and in a repository with a script in place of Git | The missing folders are missing. The script leaves a trace | Without a terminal: like direct. Without `/dev/pts`: warning if a terminal is needed, and the command runs. In the repository: Git is started, but no other program |
| C19 | Limits of 3 to 12 open files, no further process, and 64 MiB of address space | The limit is reached: another program fails because of it | Like direct, or a warning and a run without a record. Never a crash |
| C20 | During a run, the clock is set forward by one hour, and in a second run back by one hour | The date before and after | The duration is the one that the clock of the developer's computer shows, to one second |
| C21 | Arguments, folder and output with bytes that are not text, with `LC_ALL` as `C`, `C.UTF-8` and unset | The bytes arrive in the direct run | The same bytes in output and record |
| C27 | `LD_PRELOAD` names a library of the system | The library is in the memory map of the command | It is not in the memory map of the tool |
| C32 | A command prints its environment, recorded with `--record-env`: as usual in a login, with entries that no shell passes on, and with bytes that are not text. Then with `--no-git` as well, in both orders. Also a run with the flag between two without it | The output contains the unusual entries, as in a direct run. A search finds a marked value in the files of the store after the run with the flag | The record holds exactly what the command printed. With both flags also `off` for Git. Without the flag, the marked value is in no file of the store, and there is no environment |

## Reading and moving stores

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C22 | All queries of the README, with the supplier's database client. Also the deletion of a run and the removal of environment variables | Its version is 3.37 or newer. A search finds the variables before their removal | The results that the README describes. After the removal, the variables are in no file of the store, and nothing else has changed |
| C23 | A store from Alpine 3.25 (on Alpine: from Debian 13) is copied here and continued, then read there again. For aarch64: from x86_64 | Architecture and system of the origin are recorded in it | Old and new records are the same on both |
| C24 | The basic scenario, C07 and 32 MiB of output on a kernel with pages of 64 KiB | `getconf PAGESIZE` gives 65536 | As with 4 KiB, with less than 64 MiB of memory |

## Git repositories

The supplier's Git is the witness. The tool gets more time than its default for the lookup, except in C31,
because how long it takes on a busy test system says nothing. C31 measures milliseconds. It therefore runs
after all other scenarios, on so few machines at once that each has its processors for itself.

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C29 | Runs in a repository that is clean, then modified, with a new file, and with a change that is only added. In a submodule with changes, in a repository of `second`, in one that names programs, in a service with restricted system calls, outside of any repository, and without Git. Once with `--no-git` | Plain Git shows the same state, refuses the repository of `second`, and starts the named programs. The service manager restricts system calls, if it can | The commit and the state are those of plain Git, or the documented reason. No named program is started. The files of the repository are unchanged, also those of Git. With `--no-git`: `off`, Git is not started, and the next run has the information again |
| C30 | A store of the first version, with 1,000 runs. Then 100 runs at once, every second one with `--record-env`, and one more that is killed at its start | The tables for Git information and environment variables are missing before, and all 100 ran at the same time | All earlier runs are unchanged, the 100 have Git information, and exactly those with the flag have an environment. In emulation, as in C07 |
| C31 | Runs in a repository whose disk is stopped, in turns with and without the lookup. The store is on another disk, and the kernel's memory of files is emptied before | Another program that reads there waits for the disk | The command starts at most 110 ms later than without the lookup. Reason: `the time limit was reached`. After the disk responds again, no process is left |

## Basic scenario

| ID | Action | Evidence | Expected |
|----|--------|----------|----------|
| C25 | Input of 1 MiB with all byte values, copied to both streams, exit code 7. A command killed by SIGTERM. A command that does not exist. The same in a folder that contains only the tool and one program without libraries | No package was added to the system. The folder has no C library | Status 7, 143 and 127, and the right records |

C25 runs first on each system. If it fails, the other scenarios still run, because their results help to
find the cause.
