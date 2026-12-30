# Quickstart: Checking the Environment in Records

These checks show the feature working from end to end. Details are in
[environment.md](./contracts/environment.md), [command-line.md](./contracts/command-line.md) and
[data-model.md](./data-model.md).

## Setup

Prerequisites as in the [README](../../README.md#develop), including `sqlite3` and `python3`.

```sh
cargo build --release
export PATH="$PWD/target/x86_64-unknown-linux-musl/release:$PATH"
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
ask() { sqlite3 "$LOGRUN_STORE_PATH" "$1"; }
```

## Checks by hand

### 1. The environment of a run (User Story 1)

```sh
CC=clang logrun --record-env true
ask "SELECT value FROM run_environment, json_each(variables) WHERE run_id = 1 AND key = 'CC'"
env -i LOGRUN_STORE_PATH="$LOGRUN_STORE_PATH" "$(command -v logrun)" --record-env true
ask "SELECT variables FROM run_environment WHERE run_id = 2"
logrun --record-env no-such-program; ask "SELECT count(*) FROM run_environment WHERE run_id = 3"
```

Expected: `clang`, then a JSON object that contains only `LOGRUN_STORE_PATH`, and finally `1` after the
message that the command was not found.

### 2. Bytes that are not text (User Story 1)

```sh
BYTES="$(printf 'a\377')" logrun --record-env cat /proc/self/environ >seen
ask "SELECT typeof(variables), writefile('stored', variables) FROM run_environment WHERE run_id = 4"
cmp seen stored && echo same; rm seen stored
```

Expected: `blob` with the size, then `same`.

### 3. Nothing without the flag, and removal (User Story 2)

```sh
found() { cat "$LOGRUN_STORE_PATH"* | grep -aoF "$1" | wc -l; }
SECRET=marker-4711 logrun true; found marker-4711
SECRET=marker-4711 logrun --record-env true; found marker-4711
ask "DELETE FROM run_environment"; ask "VACUUM; PRAGMA wal_checkpoint(TRUNCATE)"; found marker-4711
ask "SELECT count(*) FROM runs"
```

Expected: `0`, then at least `1`, then `0|0|0` and `0`. All 6 runs are still there.

### 4. Both flags, mistakes and help (User Story 3)

```sh
logrun --no-git --record-env echo --record-env
ask "SELECT lookup FROM run_git WHERE run_id = 7; SELECT count(*) FROM run_environment WHERE run_id = 7"
logrun --record-env --version; logrun --record-env=PATH true; echo $?
logrun --help | head -20
```

Expected: `--record-env`, `off` and `1`. Then the version, a message about the unknown option
`--record-env=PATH`, and `125`. The help text mentions passwords and tokens.

### 5. Old and new versions share a store (User Story 4)

Build the previous version (`8a5d1da`) as described in
[check 4 of spec 004](../004-git-commit-history/quickstart.md), and let both versions record in turns:

```sh
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
$previous echo 1; logrun --record-env echo 2; $previous echo 3; logrun echo 4
ask "SELECT run_id, recording, variables IS NOT NULL FROM runs LEFT JOIN run_environment USING (run_id)"
```

Expected: no warning, four `complete` runs, and only the second one with an environment. The same with the
version from before the Git information (`d1079e4`).

### 6. What was different? (User Story 5)

```sh
CC=gcc OLD=1 logrun --record-env true; CC=clang NEW=1 logrun --record-env true
```

Then follow only the README: list the differences between these two runs, and all runs with `CC=clang`.

Expected: `CC`, `NEW` and `OLD`, and otherwise at most variables that your shell changes itself. Then the
second of the two runs.

## Automatic checks

```sh
cargo test --features fault_injection             # All tests, also those of the earlier specs
cargo test --release --test performance -- --ignored --test-threads=1 --nocapture
tests/system/run --scenario C22 --scenario C30 --scenario C32   # The scenarios for this feature
tests/system/run                                  # Everything on x86_64 (SC-009)
```

Expected: no failure. The only exclusions are those that the requester has approved.
