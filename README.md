# logrun

`logrun` runs a command and records its output, exit code and timing in a local SQLite database.
The command behaves as if `logrun` were not there: same output on stdout and stderr, same exit
code or signal, colours and pagers at a terminal, Ctrl-C and Ctrl-Z.

```sh
logrun make test
```

It is a single file that runs on every Linux system on x86_64 or aarch64 whose supplier still
maintains it: with glibc, with musl such as Alpine, or without any C library. Nothing else has to be
installed. macOS is planned for a later release.

> **Secrets:** Arguments and output are stored as they are, including passwords and tokens in
> them. Environment variables are stored only if you ask for it with `--record-env`. Then all of
> them are, and they often contain passwords and tokens too. Standard input is never recorded. Only
> your user can read the store. You can [remove environments](#remove-environment-variables) again.

## Install

You need `rustup` and a C compiler for musl:

| System | Packages |
|--------|----------|
| Debian, Ubuntu | `rustup gcc musl-tools` |
| Alpine | `rustup gcc musl-dev` |

On Alpine, the package `rustup` contains only the installer. Run it once:

```sh
rustup-init
. "$HOME/.cargo/env"
```

Then build the program. The right version of Rust is installed automatically.

```sh
cargo install --path .
```

This puts `logrun` into Cargo's folder for programs. `cargo build --release` creates the same file
in `target/x86_64-unknown-linux-musl/release/`. You can copy it to other systems. If you pass it
on, [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) has to go with it.

- **On an ARM computer**, first run `export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl`. The
  folder is then `target/aarch64-unknown-linux-musl/release/`.
- **If the C compiler is missing**, the build stops with `failed to find tool
  "x86_64-linux-musl-gcc"`.
- **If you have built an earlier version in this folder**, run `cargo clean` once. Otherwise an old
  program that needs glibc stays in `target/release/`.

### Tested systems

`logrun` is tested in virtual machines with these systems, including power failures, broken disks
and lost connections (see [System tests](#system-tests)):

| System | Kernel | Architecture |
|--------|--------|--------------|
| Debian 12 | 6.1 | x86_64 |
| Debian 13 | 6.12 | x86_64 |
| Ubuntu 22.04 | 5.15 | x86_64 |
| Ubuntu 26.04 | 7.0 | x86_64 |
| AlmaLinux 8 | 4.18 | x86_64 |
| AlmaLinux 10 | 6.12 | x86_64, aarch64 |
| Alpine 3.22 | 6.12 | x86_64 |
| Alpine 3.25 | 7.3 | x86_64, aarch64 |
| Fedora 45 | 7.2 | x86_64 |
| openSUSE Leap 16.1 | 6.12 | x86_64 |
| NixOS 26.11 | 6.18 | x86_64 |

Other systems should work as well, but nobody has tried them in the same way.

The systems on aarch64 were emulated on an x86_64 computer, and AlmaLinux 10 there also with memory
pages of 64 KiB. This shows whether `logrun` works correctly, but not how fast it is. Faults that
only appear on a real ARM processor would be missed as well.

To look at records you need a SQLite client, for example `sqlite3` version 3.37 or newer.

## Use

```text
logrun [--no-git] [--record-env] [--] <command> [argument...]
logrun --help
logrun --version
```

Options of `logrun` come before the command, in any order. Everything from the command name onward
goes to the command. Use `--` if its name starts with a dash.

With `--no-git`, `logrun` does not look at the Git repository, and the record says `off`. This is
for one run only, and not for commands that use `logrun` themselves. For those, or for a whole
session, set `LOGRUN_GIT_WAIT_MS_MAX=0`.

With `--record-env`, the record also contains all environment variables that the command received.
**They are stored as they are, including passwords and tokens.** This is for one run only as well.
There is no setting for it, but an alias can always add it: `alias logrun='logrun --record-env'`.

The command must be a program. Shell built-ins, functions, aliases and pipelines need a shell:

```sh
logrun sh -c 'cd build && make | tee make.log'
```

### Exit status

| Status | Meaning |
|--------|---------|
| the command's own | The command ran. If a signal killed it, `logrun` ends by the same signal. |
| 125 | Wrong usage or an invalid setting. Nothing was started or recorded. |
| 126 | The command was found but could not be executed. |
| 127 | The command was not found. |

If the store cannot be used, the command still runs. You then see one line on stderr that starts
with `logrun: warning:`.

## Look up runs

The records are in `~/.local/share/logrun/logrun.db`, or in `$XDG_DATA_HOME/logrun/logrun.db` if
that variable is set:

```sh
sqlite3 ~/.local/share/logrun/logrun.db
```

**Failed runs** of `make` in the last day:

```sql
SELECT run_id, datetime(started_at_us / 1000000, 'unixepoch', 'localtime') AS started,
       duration_us / 1000 AS duration_ms, outcome, exit_code, signal_name
FROM runs
WHERE command = 'make' AND started_at_us > (strftime('%s', 'now') - 86400) * 1000000
  AND (outcome <> 'exited' OR exit_code <> 0)
ORDER BY run_id DESC;
```

**The stdout** of run 42 (use `stream = 2` for stderr):

```sql
SELECT CAST(group_concat(CAST(bytes AS TEXT), '') AS BLOB) AS output
FROM (SELECT bytes FROM run_output WHERE run_id = 42 AND stream = 1 ORDER BY offset_bytes);
```

To save it to a file with `sqlite3`, put `writefile('stdout.bin', ...)` around the `CAST(... AS
BLOB)`.

**The arguments** of run 42:

```sql
SELECT position, value FROM run_arguments WHERE run_id = 42 ORDER BY position;
```

**All runs of a commit** (the beginning of its identifier is enough):

```sql
SELECT run_id, datetime(started_at_us / 1000000, 'unixepoch', 'localtime') AS started,
       command, modified, untracked, outcome, exit_code
FROM runs JOIN run_git USING (run_id)
WHERE commit_id GLOB '4a4afad*'
ORDER BY run_id;
```

**Runs of `make` on unchanged code**, to see since when it has been failing:

```sql
SELECT run_id, commit_id, outcome, exit_code
FROM runs JOIN run_git USING (run_id)
WHERE command = 'make' AND modified = 0 AND untracked = 0
ORDER BY run_id;
```

To find runs in a "dirty" repository, in which anything differed from the commit, use
`WHERE modified = 1 OR untracked = 1`.

The next three are about runs with `--record-env`.

**An environment variable** of run 42. Without the last condition, you see all of them. No line
means that the variable was not set, or that no environment was recorded:

```sql
SELECT key, value
FROM run_environment, json_each(variables)
WHERE run_id = 42 AND key = 'CC';
```

**What differs** between the environments of runs 41 and 42:

```sql
SELECT key, max(CASE run_id WHEN 41 THEN value END) AS run_41,
       max(CASE run_id WHEN 42 THEN value END) AS run_42
FROM run_environment, json_each(variables)
WHERE run_id IN (41, 42)
GROUP BY key
HAVING run_41 IS NOT run_42;
```

A variable that was not set is NULL. `sqlite3` shows NULL and an empty value in the same way, unless
you enter `.nullvalue NULL` first.

**Runs in which `CC` was `clang`**:

```sql
SELECT run_id, command, outcome, exit_code
FROM runs JOIN run_environment USING (run_id)
WHERE iif(typeof(variables) = 'text', json_extract(variables, '$."CC"'), NULL) = 'clang'
ORDER BY run_id;
```

If you see "malformed JSON", the environment contains bytes that are not text, or it is unusually
large. Then it is stored in another form. To read it, enter
`SELECT writefile('environment', variables) FROM run_environment WHERE run_id = 42;`, and after that
`tr '\0' '\n' <environment` in the shell. Delete this file afterwards, because it can contain
secrets too. The third query skips such runs.

Some programs start others with unusual environments. If a name occurs twice, the first query shows
both, the second compares only the larger value, and the third uses the first one. An entry without
an equals sign looks like a variable that was not set in the second and third query.

### What a record says

| Column of `runs` | Meaning |
|------------------|---------|
| `command`, `program_path`, `working_directory` | The name you typed, the program that ran, and where. |
| `started_at_us`, `duration_us` | Start in microseconds since 1970 (UTC), and how long the command ran. |
| `outcome` | `exited` with `exit_code`, `killed` with `signal_number` and `signal_name`, or `not_started` with `start_error`. |
| `recording` | `complete`: everything is stored. `cut`: the output was too long, and its middle is missing. `incomplete`: storage failed or was too slow. `unfinished`: still running, or `logrun` was killed. |
| `stdout_size_bytes`, `stdout_gap_bytes` | Everything the command wrote, and how much of it is missing in the middle. The same for stderr. |

`run_output` holds the output in pieces of up to 64 KiB. `arrival_order` shows the order across
both streams, which is exact within a stream and approximate between the two. The full layout is
in [store.sql](specs/001-command-capture/contracts/store.sql).

`run_git` holds the state of the Git repository around the working directory, as it was just before
the command started:

| Column of `run_git` | Meaning |
|---------------------|---------|
| `lookup` | `complete`: everything is known. `incomplete`: `problem` says why something is unknown. `no_repository`: there is none. `off`: you turned it off. |
| `commit_id` | The commit that was checked out. NULL if unknown, or if there was none yet. |
| `modified` | 1 if tracked files differed from the commit, 0 if not, NULL if unknown. |
| `untracked` | 1 if there were new files that Git does not ignore, 0 if not, NULL if unknown. |

Runs without a row were recorded by a version without Git information. `logrun` prints no messages
about it. These are the reasons in `problem`:

| `problem` | Meaning |
|-----------|---------|
| `git is not installed` | No absolute folder in `PATH` contains `git`. |
| `the time limit was reached` | `LOGRUN_GIT_WAIT_MS_MAX` was not enough. The commit may still be known. |
| `the repository belongs to another user` | Git refuses to use it, see `safe.directory` in its manual. |
| `there are no working files here` | A bare repository, or a folder inside `.git`. |
| `an external program is needed` | A filter such as Git LFS would have to run, there are too many filters or files with one, or content is missing that is only on a server. |
| `there are too many submodules` | See [Limits](#limits). |
| `git does not recognize the repository` | There is a `.git`, but Git finds no repository. |
| `git failed` | Any other error, for example a damaged index. `git status` shows more. |
| `the system does not allow it` | The lookup could not be set up, for example because there is no `/dev/null`. |
| `the lookup ended unexpectedly` | A fault in `logrun`. |

`run_environment` has a row for each run with `--record-env`. Its column `variables` holds all
environment variables that the command received at its start, in their order. As a rule, this is a
JSON object like `{"SHELL":"/bin/bash","CC":"clang"}`. If the variables contain bytes that are not
UTF-8 text, or if the object would have more than 8 MiB, it is a BLOB with entries like `CC=clang`,
each followed by a zero byte. Runs without a row were started without the flag, or recorded by a
version that did not have it.

### Delete runs

Old runs are deleted automatically (see [Limits](#limits)). To delete run 42 yourself:

```sql
BEGIN;
DELETE FROM run_output WHERE run_id = 42;
DELETE FROM run_arguments WHERE run_id = 42;
DELETE FROM run_git WHERE run_id = 42;
DELETE FROM run_environment WHERE run_id = 42;
DELETE FROM runs WHERE run_id = 42;
COMMIT;
```

New runs use the space again. To make the file smaller, run `PRAGMA incremental_vacuum;`. Deleted
output can remain in the file until something else is written there. To get rid of everything,
delete the folder of the store while no `logrun` is running.

### Remove environment variables

From run 42, or from all runs if you leave out the condition. Everything else in the records stays:

```sql
DELETE FROM run_environment WHERE run_id = 42;
```

What was deleted can remain in the files until something else is written there. To make sure that
nothing is left, for example before you pass the store on, run this while no `logrun` is running:

```sql
VACUUM;
PRAGMA wal_checkpoint(TRUNCATE);
```

The answer has to be `0|0|0`. This writes the whole store again and needs up to twice its size as
free space.

## Settings

Settings are environment variables. The command inherits them.

| Variable | Default | Allowed | Meaning |
|----------|---------|---------|---------|
| `LOGRUN_STORE_PATH` | see above | absolute path | Database file. |
| `LOGRUN_STORE_SIZE_MIB_MAX` | 10240 | 0, or at least 2 × (first + last part) + 64 | Size limit of the store, including its write-ahead log. 0 turns it off. |
| `LOGRUN_HEAD_SIZE_MIB_MAX` | 64 | 0 to 1024 | First part kept of each stream. |
| `LOGRUN_TAIL_SIZE_MIB_MAX` | 1 | 0 to 16 | Last part kept of each stream. |
| `LOGRUN_STORAGE_WAIT_MS_MAX` | 5000 | 10 to 60000 | Total time one run may wait for storage. |
| `LOGRUN_OUTPUT_WAIT_MS_MAX` | not set: no limit | 0 to 86400000 | Time to keep forwarding after the command exits while others hold its output open. |
| `LOGRUN_GIT_WAIT_MS_MAX` | 100 | 0 to 10000 | Time to look up the Git information before the command starts. 0 turns it off, like `--no-git` for a single run. |

## Limits

- Of each stream, the first 64 MiB and the last 1 MiB are stored. Everything is forwarded.
- The store takes at most 10 GiB. The oldest finished runs are deleted to make room.
- A run waits at most 5 seconds in total for storage. After that, its output is no longer
  recorded.

These three can be changed with the settings above. The following are fixed:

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
| Keys passed to a program that reads them from its stderr terminal | 1 KiB at a time, after 20 ms | The rest follows. The program gets the first chance to read them from stdin. |
| Write to a terminal that cannot be opened a second time | 256 bytes | The rest follows once the terminal is ready. |
| Message on stderr | 1 KiB, waiting at most 1 second | It is cut, or dropped if stderr stays blocked. |
| Interrupted or briefly failing system call | 100 attempts | Treated as a failure of that call. |
| Submodules, including those inside others | 1,000, with paths of up to 256 KiB in total | Git information: `modified` is unknown, unless a change has been found before. |
| Changed files with a filter that are examined one by one | 100 | As above. |
| Different filters | 100 | As above. |
| Memory for Git | 1 GiB | Git fails, and the record says so. |

### Known limits

- With `2>&1` or at a terminal, the order between stdout and stderr can differ slightly from a
  direct run.
- A signal sent to the whole process group by another process can reach the command twice.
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

## Changes

The first version that can record environment variables:

- It does so only for runs with the new flag `--record-env`.
- Stores of earlier versions get the table `run_environment` on first use. No record is changed.
- Earlier versions can use the same store, even at the same time. They do not know the flag, and
  their records contain no environment variables. If they delete a run, its variables are deleted as
  well.

The first version that records Git information:

- It looks up the state of the Git repository before each command, which takes a few milliseconds in
  a repository and at most 100 (`LOGRUN_GIT_WAIT_MS_MAX`).
- Stores of earlier versions get the table `run_git` on first use. No record is changed.
- Earlier versions can use the same store, even at the same time. Their records contain no Git
  information.

The first version that contains musl instead of using glibc:

- It starts on every Linux system, also on those with an older glibc and on Alpine.
- Some system errors are worded differently, for example `I/O error` instead of `Input/output
  error`. This affects messages and the column `start_error`. Queries should use `outcome` and
  `exit_code`.
- `LD_PRELOAD` and similar variables have no effect on `logrun` itself. The command still inherits
  them.
- If a command is killed by signal 32, 33 or 34, `logrun` ends by the same signal. Before, 32 and 33
  made it crash.
- Stores of earlier versions can be used as they are, even while an earlier version is running.

## Develop

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --features fault_injection
cargo test --release --test portability
cargo test --release --test performance -- --ignored --test-threads=1 --nocapture
```

The last one takes about a minute and up to 3 GB of disk space, and needs the computer for itself.
The feature `fault_injection` lets tests make system and database calls fail. It must not be part of
a release build.

The tests start many programs, to check that these work through `logrun` as they do without it:

| System | Packages |
|--------|----------|
| Debian, Ubuntu | `bash git htop less man-db nano netbase perl procps python3 util-linux vim` |
| Alpine | `bash coreutils coreutils-doc git htop less man-db nano perl procps python3 util-linux vim` |

If one is missing, the tests that need it fail with `not run: the program 'htop' is not installed`.
They have then checked nothing.

Before a release, the tests also have to pass on Alpine. A container is enough, with `podman`:

```sh
podman build -t logrun-alpine tests/alpine
podman run --rm --userns=keep-id --shm-size=4g -v "$PWD:$PWD" -w "$PWD" \
  -e CARGO_TARGET_DIR="$PWD/target/alpine" logrun-alpine \
  sh -c 'cargo test --features fault_injection; exit $?'
```

With `docker`, use `--user "$(id -u):$(id -g)"` instead of `--userns=keep-id`. The reasons for the
options are in the [Containerfile](tests/alpine/Containerfile).

The design is described in [specs/001-command-capture](specs/001-command-capture/plan.md), for the
independence from glibc in [specs/003-drop-glibc](specs/003-drop-glibc/plan.md), for Git
information in [specs/004-git-commit-history](specs/004-git-commit-history/plan.md), and for
environment variables in [specs/006-record-environment](specs/006-record-environment/plan.md). The
rules for the code are in the [constitution](.specify/memory/constitution.md).

### System tests

These tests start complete Linux systems in virtual machines and check there what a container cannot
show: other kernels, service managers and security rules, real disk errors and power failures.

They need an x86_64 or ARM computer with Linux, hardware support for virtual machines, 16 GB of free
memory and 30 GB of free disk space. Set it up once:

1. Install [Nix](https://nixos.org/download/). It provides all other programs in fixed versions.
2. Allow your account to use virtual machines: `sudo usermod -aG kvm "$USER"`, then log in again.
3. Run `tests/system/run --prepare`. This downloads about 7 GB and shows the progress. If you
   interrupt it, it continues later where it stopped.

```sh
tests/system/run                                      # everything, about 25 minutes
tests/system/run --system debian-12 --scenario C04    # one scenario on one system
tests/system/run --system debian-12 --scenario C04 --open   # look around in that system
tests/system/run --arch aarch64                       # the ARM systems. Emulated: about an hour
tests/system/run --list                               # all systems and scenarios
tests/system/run --self-test                          # check the tests themselves
tests/system/check_detection                          # do the tests notice faults?
```

`--program PATH` tests a finished program file instead of building one, for example before you pass
it on. If a scenario fails, the report shows what was expected, what happened, and a folder with all
commands, the messages of the system and the store. `tests/system/run --help` lists all options.

What each scenario checks is listed in [COVERAGE.md](tests/system/COVERAGE.md), and the design is
described in [specs/002-linux-system-tests](specs/002-linux-system-tests/plan.md).

The tests write only to `target/system-tests/` and to the store of Nix. To delete everything:

```sh
rm -r target/system-tests
nix-collect-garbage
```
