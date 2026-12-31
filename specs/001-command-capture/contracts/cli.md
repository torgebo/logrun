# Contract: Command Line

The name `logrun` and the `LOGRUN_` prefix are defined in one place in the code.

## Usage

```text
logrun [--no-git] [--record-env] [--] <command> [argument...]
logrun --help
logrun --version
```

- Options of the tool come before the command name, in any order. Any other argument there that starts
  with `-` is an error; use `--` to run a command whose name starts with `-`.
- Everything from the command name onward goes to the command unchanged.
- `--no-git` leaves out the Git information for this run only. The record says `off`. For a whole
  session, and for commands that use `logrun` themselves, there is `LOGRUN_GIT_WAIT_MS_MAX=0`.
- `--record-env` stores all environment variables that the command receives, as they are, including
  passwords and tokens. It is for this run only, and there is no setting for it. The form is
  described in [spec 006](../../006-record-environment/contracts/environment.md).
- `--help` and `--version` also work after these two flags. Giving a flag several times has the same
  effect as giving it once.
- The command must be a program. Shell built-ins, functions and aliases need a shell, for example
  `logrun sh -c 'ulimit -n'`.

## Settings

Settings are environment variables holding a whole decimal number, except for the path. The
command inherits them, so a nested `logrun` uses the same settings.

| Variable | Default | Allowed | Meaning |
|----------|---------|---------|---------|
| `LOGRUN_STORE_PATH` | see below | absolute path | Database file. |
| `LOGRUN_STORE_SIZE_MIB_MAX` | 10240 | 0, or at least 2 × (first + last part) + 64 | Size limit of the store, including its write-ahead log. 0 turns it off. |
| `LOGRUN_HEAD_SIZE_MIB_MAX` | 64 | 0 to 1024 | First part kept of each stream. |
| `LOGRUN_TAIL_SIZE_MIB_MAX` | 1 | 0 to 16 | Last part kept of each stream. |
| `LOGRUN_STORAGE_WAIT_MS_MAX` | 5000 | 10 to 60000 | Total time one run may wait for storage. |
| `LOGRUN_OUTPUT_WAIT_MS_MAX` | not set: no limit | 0 to 86400000 | Time to keep forwarding after the command exits while others hold its output open. |
| `LOGRUN_GIT_WAIT_MS_MAX` | 100 | 0 to 10000 | Time to look up the Git information before the command starts. 0 turns it off, like `--no-git` for a single run. |

Default store:

- Linux: `$XDG_DATA_HOME/logrun/logrun.db`, or `~/.local/share/logrun/logrun.db`
- macOS (later release): `~/Library/Application Support/logrun/logrun.db`

New directories get mode 0700 and new files 0600. Besides the database file, the store consists of
files with the same name and the endings `-wal`, `-shm` and `-lock`.

## Exit status

| Status | Meaning |
|--------|---------|
| the command's own | The command ran. If a signal killed it, the tool ends by the same signal. |
| 125 | Wrong usage or an invalid setting. Nothing was started or recorded. |
| 126 | The command was found but could not be executed. Recorded. |
| 127 | The command was not found. Recorded. |

A command can also return 125, 126 or 127 itself. The record shows which it was: `exited` or
`not_started`.

If others still hold the command's output open after it has exited, HUP, INT, QUIT or TERM ends
that wait. The exit status stays that of the command.

## Messages

- The tool writes nothing to stdout, except for `--help` and `--version`.
- Messages go to stderr, one line each, starting with `logrun: `.
- Storage problems give one warning per run, after the command's last output:
  - `logrun: warning: run not recorded: <reason>`
  - `logrun: warning: record <run_id> is incomplete: <reason>`
- If capture cannot be set up, the first of these is printed before the command starts.
- Other messages:
  - `logrun: <command>: <reason>` if the command could not be started
  - `logrun: cannot write to stdout: <reason>`, and the same for stderr, if output could not be
    forwarded for another reason than a closed reader
  - `logrun: internal error: <reason>` if the tool finds a fault in its own logic. It then stops
    at once with SIGABRT, and the store stays usable. A debug build also lists the called functions
    below this line (007/FR-020).

## Fixed limits

| Limit | Value | When reached |
|-------|-------|--------------|
| Data waiting for storage | 8 MiB or 4,096 pieces of output | The command waits, within `LOGRUN_STORAGE_WAIT_MS_MAX`. |
| Piece of output that is stored as one segment | 64 KiB, or what arrives within 10 ms | A new segment starts. |
| Segments with exact timing | 8,192 per run | Later output is collected into 64 KiB segments, so times are coarser. It is saved just as often. |
| Unsaved output | 1 MiB, 2,048 pieces or 250 ms | It is committed. |
| Unsaved last part | 500 ms | Its changed blocks are saved. |
| Database memory | 8 MiB, of which 2 MiB cache. While environment variables are stored, their size in addition | Treated as a storage failure. |
| Environment variables of a run | 8 MiB, or 1,000,000 variables | JSON that is longer is replaced by the plain bytes. If those are longer too, the run is not recorded, with a warning. Linux accepts at most 6 MiB. |
| Waiting for another program's lock | 60 seconds | Treated as a storage failure. If the command has to wait too, `LOGRUN_STORAGE_WAIT_MS_MAX` ends it earlier. |
| Attempts to mark a run incomplete | 10, with pauses doubling from 1 second (8.5 minutes in total) | The record stays `unfinished`. |
| Write-ahead log | 4 MiB | It is merged into the database file: during a pause, once the run has lasted 10 ms per MiB of the log, or at the end of a run if the log is up to 8 MiB. |
| Write-ahead log that never met a pause | 256 MiB | It is merged at the end of the run, which can take seconds on a busy disk. |
| Room set aside within the store's size limit | 1/8 of it for the log, at most 256 MiB, and 1/8 for new output, at most 160 MiB | The oldest finished runs are deleted. |
| Runs deleted, or skipped because they are in progress, after one run | 10,000 each | The next run continues. |
| Output still accepted when the wait for background processes ends | 1 MiB per stream | The rest is neither forwarded nor recorded. |
| Check for changed terminal modes and window size | Every 50 ms, only at a terminal | Changes are copied. The command is told about a new size once it has not changed for that long. |
| Time in which a WINCH from another process counts as a repetition of the news about a window size | 150 ms after the system's own, only in the foreground of a terminal | It is passed on as a signal of its own. |
| Keys passed to a program that reads them from its stderr terminal | 1 KiB at a time, after 20 ms | The rest follows. The program gets the first chance to read them from stdin. |
| Write to a terminal that cannot be opened a second time | 256 bytes | The rest follows once the terminal is ready. |
| Message on stderr | 1 KiB, waiting at most 1 second | It is cut, or dropped if stderr stays blocked. |
| Functions after a fault in the tool, only in debug builds | 64 KiB, waiting at most 1 second | They are cut, or dropped if stderr stays blocked. |
| Interrupted or briefly failing system call | 100 attempts | Treated as a failure of that call. |
| Submodules, including those inside others | 1,000, with paths of up to 256 KiB in total | Git information: `modified` is unknown, unless a change has been found before. |
| Changed files with a filter that are examined one by one | 100 | As above. |
| Different filters | 100 | As above. |
| Memory for Git | 1 GiB | Git fails, and the record says so. |

Limits without a visible effect: 64 signals and 8 reads per stream before the main loop looks for
other events, 8 unread answers of the storage thread, a stack of 1 MiB for that thread, a pause of
at most 60 seconds before it looks for work again, and steps of 1 MiB when the database file is made
smaller. While Git information is looked up: 5 ms for the end of a lookup that has reached its time
limit, 2,048 folders that are searched for a repository, 65,536 files that are closed one by one if
the kernel cannot close all at once, and 16 KiB for an entry in an answer of Git.

## Known limits

- With `2>&1` or at a terminal, the order between stdout and stderr can differ slightly from a
  direct run.
- A signal sent to the whole process group by another process reaches the command twice: directly
  and through the tool. The second one can interrupt a command that is already cleaning up.
  `timeout` and, in an interactive shell, `kill %1` do this. Use `timeout --foreground`, or send the
  signal to the tool alone with `kill PID`.
- The command sees the tool as the sender of a signal that was passed on. Data that a program has
  attached to a signal is not passed on.
- In an interactive shell, `logrun` waits for a command that moves to a session of its own, such as
  `setsid`, and Ctrl-C does not reach that command.
- A command that signals its process group by its own process ID, as in `kill -TERM -$$`, finds no
  such group, because the tool leads it. `kill -TERM 0` works.
- If SIGCHLD is ignored when the tool starts, the command finds it at its default setting instead.
- If a background process keeps the command's output open, the tool waits for it, as a pipe would.
  Set `LOGRUN_OUTPUT_WAIT_MS_MAX` or send a signal to end that. A second signal also stops waiting
  for a reader that has stopped reading.
- Keys typed before a full-screen program ends can go to that program instead of the next one.
- The `less` of BusyBox does not react to keys if it runs as a different user than the tool, for
  example with `logrun doas less FILE`.
- A program that turns off the output processing of its terminal does not turn it off in the real
  terminal, which still moves to the start of the line at each line feed.
- Output written straight to `/dev/tty` is not captured.
- If the tool is killed or stopped with SIGKILL or SIGSTOP, it cannot pass that on. After SIGKILL
  the record stays `unfinished`.
- If the disk hangs for a moment, output goes on until 8 MiB are waiting to be saved. If the tool is
  killed with SIGKILL just then, more than the last second of output is missing from the record.
- If the disk of the store hangs, or is so slow that saving takes longer than the 5 seconds for
  storage, the tool ends only when the save in progress is finished. The output, the warning and the
  exit status are right, and the output is held up for at most 5 seconds.
- If the disk of the store fails during a run, there may be no warning, and the record can be lost.
  Some systems report such a failure only when `logrun` waits until its data is on the disk. As a
  rule, it does that only after more than 4 MiB of output, in a pause or, up to 8 MiB, at the end.
- A record also stays `unfinished` if storage failed and could not be reached again before the end
  of the tool.
- The first output of the very first run waits until the new store is safely on disk, which took up
  to 45 ms on an SSD.
- When several commands in a row print a lot without a pause in between, the end of one of them
  can take a few seconds longer, because the log has to be merged.
- If the disk is so slow that a run uses up its 5 seconds for storage while it cleans up, the store
  can be larger than its limit until a later run has the time to finish that.
- Copying `logrun.db` while its `-wal` file exists loses the newest records. Copy both, or use the
  `.backup` command of `sqlite3`.
- With about 100,000 files or more in a Git repository, or shortly after the computer has been
  started, the 100 ms for Git information may not be enough. The commit is recorded all the same.
- The command starts at the latest 10 ms after the time limit for Git information. On a very busy
  computer it can be later, because `logrun` itself then has to wait for a processor.
- With a Git older than 2.18, or a `git` that is a shell script and needs other programs, `modified`
  and `untracked` are unknown.
- Many short runs in a large repository take noticeably longer, for example if a build calls
  `logrun` for every file. `LOGRUN_GIT_WAIT_MS_MAX=0` or `logrun --no-git` helps.
- If a repository changes at the very moment when `logrun` looks at it, the record shows the state
  shortly before or after that.
- Durations do not include time while the computer sleeps.
