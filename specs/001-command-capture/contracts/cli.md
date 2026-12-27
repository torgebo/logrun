# Contract: Command Line

The name `logrun` and the `LOGRUN_` prefix are defined in one place in the code.

## Usage

```text
logrun [--] <command> [argument...]
logrun --help
logrun --version
```

- Only the first argument can be an option of the tool. Any other first argument starting with `-`
  is an error; use `--` to run a command whose name starts with `-`.
- Everything from the command name onward goes to the command unchanged.
- The command must be a program. Shell built-ins, functions and aliases need a shell, for example
  `logrun sh -c 'ulimit -n'`.

## Settings

Settings are environment variables holding a whole decimal number, except for the path. The command
inherits them, so a nested `logrun` uses the same settings.

| Variable | Default | Allowed | Meaning |
|----------|---------|---------|---------|
| `LOGRUN_STORE_PATH` | see below | absolute path | Database file. |
| `LOGRUN_STORE_SIZE_MIB_MAX` | 10240 | 0, or at least 2 × (first + last part) + 64 | Size limit of the store, including its write-ahead log. 0 turns it off. |
| `LOGRUN_HEAD_SIZE_MIB_MAX` | 64 | 0 to 1024 | First part kept of each stream. |
| `LOGRUN_TAIL_SIZE_MIB_MAX` | 1 | 0 to 16 | Last part kept of each stream. |
| `LOGRUN_STORAGE_WAIT_MS_MAX` | 5000 | 10 to 60000 | Total time one run may wait for storage. |
| `LOGRUN_OUTPUT_WAIT_MS_MAX` | not set: no limit | 0 to 86400000 | Time to keep forwarding after the command exits while others hold its output open. |

Default store:

- Linux: `$XDG_DATA_HOME/logrun/logrun.db`, or `~/.local/share/logrun/logrun.db`
- macOS (later release): `~/Library/Application Support/logrun/logrun.db`

New directories get mode 0700 and new files 0600.

## Exit status

| Status | Meaning |
|--------|---------|
| the command's own | The command ran. If a signal killed it, the tool ends by the same signal. |
| 125 | Wrong usage or an invalid setting. Nothing was started or recorded. |
| 126 | The command was found but could not be executed. Recorded. |
| 127 | The command was not found. Recorded. |

A command can also return 125, 126 or 127 itself. The record shows which it was: `exited` or
`not_started`.

If others still hold the command's output open after it has exited, HUP, INT, QUIT or TERM ends that
wait. The exit status stays that of the command.

## Messages

- The tool writes nothing to stdout, except for `--help` and `--version`.
- Messages go to stderr, one line each, starting with `logrun: `.
- Storage problems give one warning per run, after the command's last output:
  - `logrun: warning: run not recorded: <reason>`
  - `logrun: warning: record <run_id> is incomplete: <reason>`
- If capture cannot be set up, the first of these is printed before the command starts.

## Fixed limits

| Limit | Value | When reached |
|-------|-------|--------------|
| Data waiting for storage | 8 MiB or 4,096 pieces of output | The command waits, within `LOGRUN_STORAGE_WAIT_MS_MAX`. |
| Database memory | 8 MiB | Treated as a storage failure. |
| Segment | 64 KiB | A new segment starts. |
| Segments with exact timing | 8,192 per run | Later output is collected into 64 KiB segments, so times are coarser. It is saved just as often. |
| Unsaved output | 1 MiB or 250 ms | A commit starts. |
| Unsaved last part | 1 second | Its changed blocks are saved. |
| Check for changed terminal modes | Every 50 ms, only at a terminal | Changes are copied to the real terminal. |
| Attempts to mark a run incomplete | 10, with pauses doubling from 1 second | The record stays `unfinished`. |
| Write-ahead log | 4 MiB when idle, 256 MiB when busy | It is merged into the database file. |

## Known limits

- With `2>&1`, the order between stdout and stderr can differ slightly from a direct run.
- A signal sent to the whole process group by another process can reach the command twice.
- A program that sets raw mode on the stderr terminal but reads keys from stdin can lose keystrokes.
- Output written straight to `/dev/tty` is not captured.
- If the tool is killed or stopped with SIGKILL or SIGSTOP, it cannot pass that on.
- Durations do not include time while the computer sleeps.
