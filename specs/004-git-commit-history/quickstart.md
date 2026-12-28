# Quickstart: Checking the Git Information

These checks show the feature working from end to end. Details are in
[git-information.md](./contracts/git-information.md) and [data-model.md](./data-model.md).

## Setup

Prerequisites as in the [README](../../README.md#develop), including `git` and `sqlite3`.

```sh
cargo build --release
export PATH="$PWD/target/x86_64-unknown-linux-musl/release:$PATH"
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
last() { sqlite3 "$LOGRUN_STORE_PATH" \
  "SELECT lookup, problem, commit_id, modified, untracked FROM run_git ORDER BY run_id DESC LIMIT 1"; }
repository="$(mktemp -d)"; cd "$repository"
git init -q; echo one > file; git add file
git -c user.name=x -c user.email=x@example.com commit -qm first
```

## Checks by hand

### 1. Commit, modified and new files (User Story 1)

```sh
logrun true; last; git rev-parse HEAD
echo two > file; logrun true; last
git checkout -q file; touch new; logrun true; last
cd /; logrun true; last; cd "$repository"
```

Expected: `complete||<commit>|0|0` with the same commit as Git prints, then the same with `1|0` and with
`0|1`, and finally `no_repository||||`.

### 2. No program of the repository is started (User Story 2)

```sh
printf '#!/bin/sh\ntouch /tmp/started\n' > /tmp/program; chmod +x /tmp/program
git config core.fsmonitor /tmp/program
sha256sum .git/index; logrun true; last; ls /tmp/started; sha256sum .git/index
git status --short; ls /tmp/started
```

Expected: `complete|...|0|1`, no file `/tmp/started`, and an unchanged checksum. Plain `git status`, on the
other hand, creates the file. Afterwards: `rm /tmp/program /tmp/started; git config --unset core.fsmonitor`.

### 3. The time limit (User Story 2)

```sh
mv .git/config config.saved; mkfifo .git/config      # Git waits for this file forever.
time logrun echo hello; last
rm .git/config; mv config.saved .git/config
LOGRUN_GIT_WAIT_MS_MAX=0 logrun true; last
```

Expected: `hello` after about 0.1 seconds without any message, and
`incomplete|the time limit was reached|||`. With the lookup turned off: `off||||`.

### 4. Old and new versions share a store (User Story 3)

Build the previous version (`d1079e4`) in a separate folder, and let both versions record in turns:

```sh
git -C <project> worktree add /tmp/previous d1079e4 && (cd /tmp/previous && cargo build --release)
previous=/tmp/previous/target/x86_64-unknown-linux-musl/release/logrun
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
$previous echo 1; logrun echo 2; $previous echo 3; logrun echo 4
sqlite3 "$LOGRUN_STORE_PATH" "SELECT run_id, recording, lookup FROM runs LEFT JOIN run_git USING (run_id)"
```

Expected: no warning, four `complete` runs, and only 2 and 4 with Git information. Afterwards:
`git -C <project> worktree remove --force /tmp/previous`.

### 5. Find runs by commit (User Story 4)

Follow only the README: find all runs of the current commit, and the runs of `true` on unchanged code.

Expected: the right runs in less than 2 minutes (SC-007).

## Automated checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --features fault_injection
cargo test --release --test performance -- --ignored --test-threads=1 --nocapture
tests/system/run --scenario C29 --scenario C30 --scenario C31
```

The speed test shows the additional time outside a repository (at most 1 ms), with 10,000 files (under
25 ms in total) and when the limit is reached (at most 10 ms more than the limit).

## Ten complete runs (SC-008)

Once everything else is finished, `tests/system/run` runs ten times in a row. All summaries must be the
same, and every scenario must pass or be an approved exclusion. This takes the whole computer for about
four hours, so agree on the time with the requester. It also completes T063 of
[spec 002](../002-linux-system-tests/tasks.md).
