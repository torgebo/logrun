# Quickstart: Checking That Signals Are Passed On

These checks show the feature working from end to end. What should happen is described in
[contracts/signals.md](./contracts/signals.md).

## Setup

Prerequisites as in the [README](../../README.md#develop), including `sqlite3`. Checks 1 and 5 need
podman.

```sh
cargo build --release
export PATH="$PWD/target/x86_64-unknown-linux-musl/release:$PATH"
export LOGRUN_STORE_PATH="$(mktemp -d)/logrun.db"
last() { sqlite3 "$LOGRUN_STORE_PATH" "SELECT recording, outcome, signal_name FROM runs ORDER BY run_id DESC LIMIT 1"; }
```

## Checks by hand

### 1. A container stops as it should (User Story 1)

```sh
podman run -d --name signals --stop-signal QUIT -e LOGRUN_STORE_PATH=/tmp/logrun.db \
  -v "$(command -v logrun):/logrun:ro" alpine:3.25 \
  /logrun sh -c 'trap "echo finishing; exit 7" QUIT; echo ready; while :; do sleep 0.1; done'
sleep 1; time podman stop -t 5 signals
podman logs signals; podman inspect -f '{{.State.ExitCode}}' signals; podman rm signals
```

Expected: it stops in well under 5 seconds, with `ready`, `finishing` and `7`. Before the change, it took
5 seconds and ended with `137`. The same with `INT` and `TERM` in both places.

### 2. The command is not left behind (User Story 2)

```sh
for signal in ABRT PWR XCPU RTMIN+3; do
  logrun sleep 60 & sleep 0.3; kill -$signal $!; wait $!; echo "status $?"; last; pgrep -x sleep
done
```

Expected: the status is 128 plus the number of the signal (134, 158, 152, 165). The records are
`complete` and `killed`, with the right signal, and no `sleep` is left. With ABRT and XCPU, the status
can take a few seconds, while the system collects a crash dump of `sleep`. The shell can show a message
of its own for each job.

### 3. Signals with a special meaning (User Story 3)

```sh
logrun bash -c 'for s in WINCH URG CONT PIPE; do trap "echo got $s" $s; done
  for i in {1..15}; do read -t 0.1 <> <(:); done' & sleep 0.4
for signal in WINCH URG CONT PIPE; do kill -$signal $!; sleep 0.1; done; wait
```

Expected: `got` once for each of the four. CHLD is left out here, because the shell also receives it for
its own programs.

### 4. At the terminal (User Stories 1 and 3)

In an interactive shell:

```sh
logrun perl -e '$|=1; for my $s (qw(INT CONT WINCH)) { $SIG{$s} = sub { print "got $s\n" } } sleep 1 while $n++ < 30'
```

Press Ctrl-C, then Ctrl-Z, enter `fg`, and change the size of the window once.

Expected: `got INT` once, `got CONT` once, `got WINCH` twice, as before the change. The run can be
suspended and resumed.

### 5. Signals ignored at the start (FR-009)

```sh
sh -c 'logrun perl -e "\$SIG{INT} = sub { print qq(got INT\n); exit 3 }; sleep 1 while 1" &
       sleep 0.5; kill -INT $!; wait $!; echo "status $?"'
```

Expected: `got INT` and `status 3`. Before the change, the run went on. End it with `kill` in that case.

## Automatic checks

| Command | What it shows |
|---------|---------------|
| `cargo test --features fault_injection --test signals` | All 62 signals: arrival, end, ignored at the start, after the end, invisible sender, own faults (SC-001, SC-002) |
| `cargo test --test terminal` | Keys, suspending and resuming, window size, also in a run inside a run (SC-004) |
| `cargo test --test forwarding` | Comparison suite (SC-005) |
| `cargo test --release --test performance` | Duration of short runs (SC-006) |
| `tests/check` with all its parts | Everything on Ubuntu and Alpine, and the style of the project |
| `tests/system/run --scenario C33` | One new scenario on every supported x86_64 system |
| `tests/system/check_detection` | The scenario notices a version with fault 1 |
| `tests/system/run` | Complete run (SC-007). About 27 minutes, during which it needs the whole computer |

For SC-003, repeat check 1 twenty times for each of INT, QUIT and TERM. None may end with `137`.
