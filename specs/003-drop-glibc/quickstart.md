# Quickstart: Checking That the Tool Works Without glibc

These checks show the feature working from end to end. Details are in
[contracts/build-and-test.md](./contracts/build-and-test.md). All commands start in the project's
folder on an x86_64 computer.

## Prerequisites

- The software listed under [Building](./contracts/build-and-test.md#building) and
  [Required programs](./contracts/build-and-test.md#required-programs)
- `podman` for checks 2, 3 and 7, and about 3 GB of disk space for its images
- `sqlite3`, version 3.38 or newer

## Setup

```sh
cargo build --release
export NEW="$PWD/target/x86_64-unknown-linux-musl/release"
```

## 1. Tests on a glibc system (User Story 2)

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --features fault_injection
cargo test --release --test portability
cargo test --release --test performance -- --ignored --test-threads=1 --nocapture
```

Expected: everything passes. The last command takes a minute and up to 3 GB of disk space, and needs
the computer for itself.

## 2. The same file on other systems (User Story 1)

```sh
for system in alpine:3.25 debian:12-slim debian:13 almalinux:8 almalinux:10; do
  echo "== $system"
  podman run --rm -v "$NEW:/new:ro" -e LOGRUN_STORE_PATH=/tmp/store/logrun.db \
    "docker.io/library/$system" \
    sh -c '/new/logrun sh -c "echo out; echo err >&2; exit 7"; echo "status $?"; ls /tmp/store'
done
```

Expected on each: `out`, `err`, `status 7` and the files of the store, without any warning.

A system that contains nothing but the tool:

```sh
empty="$(mktemp -d)"; mkdir "$empty/tmp"; cp "$NEW/logrun" "$empty/"
podman run --rm -e LOGRUN_STORE_PATH=/tmp/store/logrun.db --rootfs "$empty" \
  /logrun /logrun --version
sqlite3 "$empty/tmp/store/logrun.db" 'SELECT recording, outcome, exit_code FROM runs'
```

Expected: the version, then `complete|exited|0`.

## 3. Tests on Alpine

```sh
podman build -t logrun-alpine tests/alpine
alpine() {
  podman run --rm --userns=keep-id --shm-size=4g -v "$PWD:$PWD" -w "$PWD" \
    -e CARGO_TARGET_DIR="$PWD/target/alpine" logrun-alpine sh -c "$1; exit \$?"
}
alpine 'cargo test --features fault_injection'
alpine 'cargo test --release --test portability'
alpine 'cargo test --release --test performance -- --ignored --test-threads=1 --nocapture'
```

Expected: the same as in check 1. With `docker`, replace `--userns=keep-id` by
`--user "$(id -u):$(id -g)"`.

For SC-002, repeat the functional and the performance tests ten times on each system. That takes about
half an hour.

## 4. Ending by any signal (User Story 3)

```sh
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
"$NEW/logrun" perl -e 'kill 34, $$; sleep 1'; echo "status $?"
sqlite3 "$LOGRUN_STORE_PATH" 'SELECT outcome, signal_number, signal_name FROM runs'
```

Expected: `status 162`, which is how the shell shows signal 34, and `killed|34|SIGRTMIN`. There must be
no line that starts with `logrun: internal error`.

## 5. Old and new version together (User Story 3)

The old version is built from the last commit before this feature:

```sh
git worktree add ../logrun-old 2f65b53
(cd ../logrun-old && cargo build --release)
OLD=../logrun-old/target/release
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
for i in $(seq 100); do
  "$OLD/logrun" echo "$i" > /dev/null &
  "$NEW/logrun" echo "$i" > /dev/null &
done; wait
sqlite3 "$LOGRUN_STORE_PATH" 'SELECT recording, count(*) FROM runs GROUP BY recording' \
  'PRAGMA integrity_check'
git worktree remove --force ../logrun-old
```

Expected: `complete|200` and `ok`.

## 6. Building without the right compiler (User Story 4)

On a computer without `musl-tools`, or in a container without it:

```sh
cargo build
```

Expected: the build stops and names `x86_64-linux-musl-gcc`. No program is produced.

## 7. aarch64

Building and starting on x86_64, in the Alpine container:

```sh
podman run --rm -v "$PWD:/src:ro" -w /src -e CARGO_TARGET_DIR=/tmp/target logrun-alpine \
  sh tests/alpine/check_aarch64.sh
```

Expected: `ELF 64-bit LSB executable, ARM aarch64`, `statically linked`, then `out`, `err`,
`status 7` and `complete|exited|7`. The script ends with an error if anything differs.

Before the first release for aarch64, checks 1 and 4 have to pass on a real ARM computer.
