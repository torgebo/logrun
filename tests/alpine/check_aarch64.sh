#!/bin/sh
# Builds the program for aarch64 on an x86_64 computer and starts it in an emulator. Runs in the
# container of this folder, as its administrator, because it installs packages:
#
#   podman run --rm -v "$PWD:/src:ro" -w /src -e CARGO_TARGET_DIR=/tmp/target logrun-alpine \
#     sh tests/alpine/check_aarch64.sh
#
# This shows that the program builds, starts, forwards and records. It does not replace the tests on
# a real ARM processor, which GitHub runs for every change and before every release (`tests/check`,
# and .github/workflows/): the emulator gives some signals other numbers, and says nothing about
# speed.
set -eu

target=aarch64-unknown-linux-musl
system=/tmp/aarch64
mirror=https://dl-cdn.alpinelinux.org/alpine/v3.25/main

fail() {
    echo "FAILED: $1" >&2
    exit 1
}

apk add --quiet clang llvm qemu-aarch64 sqlite
# SQLite needs the headers of the C library and of the kernel. Nothing of this gets into the
# program, because Rust brings its own musl.
apk add --quiet --root "$system" --initdb --arch aarch64 --no-scripts \
    --keys-dir /usr/share/apk/keys/aarch64 --repository "$mirror" musl-dev linux-headers

export CC_aarch64_unknown_linux_musl=clang
export AR_aarch64_unknown_linux_musl=llvm-ar
export CFLAGS_aarch64_unknown_linux_musl="--sysroot=$system"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_BUILD_TARGET="$target"
cargo build --locked

program="$CARGO_TARGET_DIR/$target/debug/logrun"
description="$(file -b "$program")"
echo "$description"
case "$description" in
    "ELF 64-bit LSB "*"ARM aarch64"*"static"*"linked"*) ;;
    *) fail "this is not a program for aarch64 that needs no libraries" ;;
esac

export LOGRUN_STORE_PATH=/tmp/store/logrun.db
status=0
qemu-aarch64 "$program" sh -c 'echo out; echo err >&2; exit 7' >/tmp/out 2>/tmp/err || status=$?
cat /tmp/out /tmp/err
echo "status $status"
test "$(cat /tmp/out)" = out || fail "stdout differs"
test "$(cat /tmp/err)" = err || fail "stderr differs, or there is a warning"
test "$status" -eq 7 || fail "the exit code differs"

record="$(sqlite3 "$LOGRUN_STORE_PATH" 'SELECT recording, outcome, exit_code FROM runs')"
echo "$record"
test "$record" = "complete|exited|7" || fail "the record differs"

# The emulator may not know the rule that keeps Git from starting other programs. Then the lookup
# must not go on without it.
repository=/tmp/repository
git init --quiet "$repository"
cd "$repository"
echo text >file
git add file
git -c user.name=Tester -c user.email=tester@example.invalid commit --quiet --message text
export LOGRUN_GIT_WAIT_MS_MAX=10000
test "$(qemu-aarch64 "$program" echo text 2>&1)" = text || fail "the output in a repository differs"
columns="lookup, problem, commit_id, modified, untracked"
found="$(sqlite3 "$LOGRUN_STORE_PATH" "SELECT $columns FROM run_git ORDER BY run_id DESC LIMIT 1")"
echo "$found"
case "$found" in
    "complete||$(git rev-parse HEAD)|0|0" | "incomplete|the system does not allow it|||") ;;
    *) fail "the Git information is wrong" ;;
esac

# The command itself prints what it has received. The entry with a byte that is not text makes the
# tool store the bytes as they are, so both can be compared without reading JSON.
for bytes in text "$(printf 'not text \377')"; do
    BYTES="$bytes" qemu-aarch64 "$program" --record-env cat /proc/self/environ >/tmp/seen
    kind="$(sqlite3 "$LOGRUN_STORE_PATH" "SELECT typeof(variables) FROM run_environment
        ORDER BY run_id DESC LIMIT 1")"
    echo "environment as $kind, $(wc -c </tmp/seen) bytes"
    case "$kind" in
        text)
            found="$(sqlite3 "$LOGRUN_STORE_PATH" "SELECT value FROM run_environment,
                json_each(variables) WHERE key = 'BYTES' ORDER BY run_id DESC LIMIT 1")"
            test "$found" = "$bytes" || fail "the variable in the record differs"
            ;;
        blob)
            sqlite3 "$LOGRUN_STORE_PATH" "SELECT writefile('/tmp/stored', variables)
                FROM run_environment ORDER BY run_id DESC LIMIT 1" >/tmp/size
            cmp /tmp/seen /tmp/stored || fail "the environment in the record differs"
            ;;
        *) fail "there is no environment in the record" ;;
    esac
done
test "$kind" = blob || fail "bytes that are not text were stored as text"
count="$(sqlite3 "$LOGRUN_STORE_PATH" 'SELECT count(*) FROM run_environment')"
test "$count" -eq 2 || fail "there is an environment without the flag"
