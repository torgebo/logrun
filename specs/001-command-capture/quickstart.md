# Quickstart: Checking That the Tool Works

These checks show the feature working from end to end. Details are in
[contracts/cli.md](./contracts/cli.md) and [data-model.md](./data-model.md).

## Prerequisites

- `rustup`, which installs Rust 1.101 automatically, and a C compiler for musl: the packages `gcc`
  and `musl-tools` on Debian and Ubuntu, `gcc` and `musl-dev` on Alpine
- The `sqlite3` command-line client, version 3.37 or newer
- Linux

## Setup

```sh
cargo build --release
export PATH="$PWD/target/x86_64-unknown-linux-musl/release:$PATH"
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
```

## Automated checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --features fault_injection
cargo test --release --test performance -- --ignored --test-threads=1
```

All must pass on Linux before a release. The last one measures SC-002 to SC-005 and SC-009.

## Checks by hand

### 1. Same output, same exit code (User Story 1)

```sh
logrun sh -c 'echo out; echo err >&2; exit 3' > out.txt 2> err.txt; echo "status $?"
sqlite3 "$LOGRUN_STORE_PATH" "SELECT recording, outcome, exit_code FROM runs ORDER BY run_id DESC LIMIT 1"
```

Expected: `status 3`, `out` in `out.txt`, `err` in `err.txt`, and `complete|exited|3`.

### 2. Looks the same at a terminal (User Story 1)

```sh
logrun ls --color=auto
logrun git log              # Scroll, then press q
```

Expected: colours as usual, and the pager reacts to keys.

### 3. Interrupting (User Story 2)

```sh
for i in 1 2 3; do logrun sleep 10; done    # Press Ctrl-C once
logrun yes | head -n 10
```

Expected: the whole loop stops. The second command prints ten lines and ends at once. The records
show `killed` with `SIGINT` and `SIGPIPE`.

### 4. Storage trouble (User Story 3)

```sh
LOGRUN_STORE_PATH=/nonexistent/logrun.db logrun sh -c 'echo fine; exit 4'; echo "status $?"
```

Expected: `fine`, one line starting with `logrun: warning: run not recorded`, and `status 4`.

### 5. Many runs at once (User Story 3)

```sh
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
for i in $(seq 100); do logrun echo "$i" > /dev/null & done; wait
sqlite3 "$LOGRUN_STORE_PATH" "SELECT recording, count(*) FROM runs GROUP BY recording"
```

Expected: `complete|100`.

### 6. Finding a failed run (User Story 4)

Failed runs of `make` in the last day:

```sql
SELECT run_id, datetime(started_at_us / 1000000, 'unixepoch', 'localtime') AS started,
       duration_us / 1000 AS duration_ms, outcome, exit_code, signal_name
FROM runs
WHERE command = 'make' AND started_at_us > (strftime('%s', 'now') - 86400) * 1000000
  AND (outcome <> 'exited' OR exit_code <> 0)
ORDER BY run_id DESC;
```

The stdout of run 42, byte for byte (use `stream = 2` for stderr):

```sql
SELECT CAST(group_concat(CAST(bytes AS TEXT), '') AS BLOB) AS output
FROM (SELECT bytes FROM run_output WHERE run_id = 42 AND stream = 1 ORDER BY offset_bytes);
```

Both queries work in any SQLite client. To save the output to a file with the `sqlite3` command-line
client, put `writefile('stdout.bin', ...)` around the `CAST(... AS BLOB)`.

If `stdout_gap_bytes` of that run is not 0, the middle of the output is missing.
