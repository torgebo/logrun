# Quickstart: Checking the Linux System Tests

These checks show the feature working from end to end. Options, messages and exit status are described
in [contracts/command.md](./contracts/command.md), the scenarios in
[contracts/scenarios.md](./contracts/scenarios.md). All commands start in the project's folder on an
x86_64 computer.

## Prerequisites

- Nix, and the software for building the tool that the README lists
- Hardware support for virtual machines, and permission to use `/dev/kvm`
- 30 GB of free disk space and 16 GB of free memory
- An internet connection without a data limit for the first run, which downloads about 7 GB

## 1. The first result (User Story 1, SC-004, SC-007)

```sh
tests/system/run --prepare      # once: download and prepare all systems
time tests/system/run --scenario C25
```

Expected: The downloads show a progress bar, and continue where they stopped if you interrupt them with
Ctrl-C and start again. Then `PASSED` for C25 on all 11 systems, exit status 0, and at most 5 minutes
for the second command.

## 2. Missing prerequisites (FR-019, SC-009)

A container has neither Nix nor access to `/dev/kvm`:

```sh
time podman run --rm --network none -v "$PWD:$PWD:ro" -w "$PWD" docker.io/library/alpine:3.25 \
  tests/system/run --system alpine-3.25; echo "status $?"
```

Expected: exit status 3 in less than 10 seconds, and three messages at once: Nix and cargo were not
found, and there is no hardware support for virtual machines. Nothing is downloaded.

## 3. The runner itself

```sh
tests/system/run --self-test
cargo test --test style
```

Expected: both pass. The first also checks that a missing result, a time limit and missing evidence
never count as passed, and that `COVERAGE.md` is up to date (FR-016, SC-006).

## 4. Deliberate faults are noticed (SC-003)

```sh
tests/system/check_detection
```

Expected: five lines, each naming the fault and the scenario that failed because of it.

## 5. Complete run (User Stories 2 and 3, SC-001, SC-004, SC-008)

```sh
store="${XDG_DATA_HOME:-$HOME/.local/share}/logrun"
find "$store" -type f -exec sha256sum {} + 2>/dev/null >/tmp/store-before
time tests/system/run
find "$store" -type f -exec sha256sum {} + 2>/dev/null | diff /tmp/store-before - && echo unchanged
pgrep -af 'qemu-system|nbdkit' || echo 'nothing left running'
```

Expected: every scenario `ok` or an approved exclusion, at most 60 minutes, `unchanged`, `nothing left
running`. Do not use `logrun` yourself in the meantime.

For SC-002, repeat the complete run ten times, for example overnight, and compare the summaries.

## 6. A program file that is passed on (FR-020)

```sh
cargo build --release
sha256sum target/x86_64-unknown-linux-musl/release/logrun
tests/system/run --scenario C25 --program target/x86_64-unknown-linux-musl/release/logrun
```

Expected: the first line of the output contains the same checksum.

## 7. Finding the cause of a failure (FR-006)

```sh
tests/system/run --system debian-12 --scenario C04 --open
```

Expected: a command line in a fresh Debian 12, with the store disk of C04. `exit` ends the machine.

## 8. ARM by emulation (User Story 4, SC-005)

```sh
time tests/system/run --arch aarch64
```

Expected: results for `almalinux-10` and `alpine-3.25`, each marked `emulated`, in at most 2 hours.

On an ARM computer, `tests/system/run` without options gives the same without `emulated`.
