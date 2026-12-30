# Quickstart: Checking Slow and Failing Disks

These checks show the feature working from end to end. Details are in
[storage-processes.md](./contracts/storage-processes.md) and [data-model.md](./data-model.md).

## Setup

Prerequisites as in the [README](../../README.md#develop). Slow, hanging and failing disks need the
virtual machines of spec 002, which `tests/system/run` starts.

```sh
cargo build --release
export PATH="$PWD/target/x86_64-unknown-linux-musl/release:$PATH"
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
```

## Checks by hand

### 1. Nothing stays behind on a fast disk (User Story 1)

```sh
logrun sh -c 'head -c 9000000 /dev/zero'  > /dev/null
sleep 1; pgrep -a logrun; ls -l "$LOGRUN_STORE_PATH-wal"
```

Expected: `pgrep` prints nothing, and the log has at most 4 MiB.

### 2. The storage process ends with a killed tool (Edge Cases)

```sh
logrun sleep 60 & sleep 0.5; kill -9 $!; sleep 2; pgrep -a logrun
sqlite3 "$LOGRUN_STORE_PATH" 'SELECT recording FROM runs ORDER BY run_id DESC LIMIT 1'
```

Expected: `pgrep` prints nothing, and the record is `unfinished`.

### 3. The output goes on without the storage process (Edge Cases)

```sh
logrun sh -c 'echo one; sleep 2; echo two; exit 3' & sleep 0.5
kill -9 $(pgrep -P $! -x logrun); wait $!; echo "status $?"
```

Expected: `one`, `two`, one warning `… the process that saves has ended`, and `status 3`.

## Automatic checks

| Command | Checks |
|---------|--------|
| `cargo test --features fault_injection` | Failed syncs, dead processes, limits, the merge in steps, earlier versions with the same store |
| `cargo test --release --test performance -- --ignored --test-threads=1` | Cost on a fast disk (SC-005, 001/SC-002 to SC-005) |
| `tests/system/run --scenario C03` | A failing disk, with little and with much output (SC-006) |
| `tests/system/run --scenario C04` | A disk that does not answer for 2 and for 15 seconds |
| `tests/system/run --scenario C05` | Power failure, also during a merge (SC-007) |
| `tests/system/run --scenario C28` | A slow disk: end of each run, records, catching up, processes left (SC-001 to SC-004) |

Expected on all systems, in C28: no run ends more than 6 seconds after a direct one, the output is the
same, and 10 seconds after the disk has caught up, no process of the tool is left.
