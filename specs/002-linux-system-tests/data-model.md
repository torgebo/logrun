# Data Model: Linux System Tests

**Plan**: [plan.md](./plan.md)

The store of the tool does not change. This page describes what the tests work with.

## Test system

One entry in `tests/system/systems.json` for each distribution, version and architecture.

| Field | Rule |
|-------|------|
| `name` | Distribution and version, for example `alpine-3.25`. Unique together with `architecture` |
| `architecture` | `x86_64` or `aarch64` |
| `image` | Address with a fixed version, size in bytes, and the supplier's checksum (SHA-256 or SHA-512). For NixOS, the configuration in `nixos.nix` |
| `firmware` | `bios` or `uefi` |
| `service_manager` | `systemd` or `openrc` |
| `file_system` | Default file system: `ext4`, `xfs` or `btrfs` |
| `c_library` | `glibc` or `musl` |
| `kernel` | Start of the kernel's version, for example `4.18` |
| `network` | Only where the system's own choice does not fit: settings of the network for `cloud-init`. `ubuntu-26.04` would wait two minutes for a name server at each start |
| `packages` | File with the supplier's packages: `packages/<name>.json`, for aarch64 `packages/<name>-aarch64.json`. For NixOS, the second result of `nixos.nix` |

The runner compares `service_manager`, `file_system`, `c_library` and the version of the kernel with the
running system and records them in the result. A wrong entry is a failure, so nobody relies on a table
that is out of date.

## Prepared image

| Field | Rule |
|-------|------|
| Key | Checksum of image, setup description and runner version. If one changes, the image is prepared again |
| Accounts | `tester` and `second`, both without special rights, and the administrator |
| Place | `target/system-tests/prepared/`. An image with programs only contains the name of the image it is based on, which is in the same folder. The project folder can therefore be renamed |
| With programs | A second image for each group of programs that scenarios need and the system lacks: one with all programs of the supplier, and on AlmaLinux 10 for aarch64 one with the kernel for large pages |

It is only read after it has been created. Each scenario gets an empty layer of its own (FR-002).

## Program file

| Field | Rule |
|-------|------|
| Path | From `--program`, or the result of `cargo build --release` |
| Version | Output of `logrun --version` |
| Checksum | SHA-256. Taken once before the first scenario and compared inside each test system |
| Architecture | Must match the test system |

A file that contains the text `LOGRUN_FAULT` was built with `fault_injection` and is rejected (FR-010).

## Scenario

| Field | Rule |
|-------|------|
| ID | `C01` to `C33`, as in the specification |
| Checks | At least one requirement, for example `001/FR-017` |
| Systems | All, or a named reason why not |
| Needs | Store disk, packages, a second system, or nothing |
| Depends on time | If yes, its time limits are not judged in emulation (FR-013) |
| Needs quiet | If yes, it runs after all others, with processors that no other machine uses. Only C31 |
| Parts | Each with its own preparation, evidence and expectation |

Each part has to show **evidence** that its condition occurred, for example that the kernel reports a
write error. Without it, the part has failed (FR-017).

## Result

One for each scenario on each system.

| Field | Rule |
|-------|------|
| Status | `passed`, `failed`, `not run` or `excluded` |
| Reason | Required for all except `passed` |
| Requirement, expected, actual | Required for `failed` |
| Machine | Name, kernel, and whether emulated |
| Program file | Version and checksum |
| Duration | In milliseconds |
| Folder | Messages of the system, commands with their output, and the store. Kept for `failed` |

### States

```text
waiting → starting → preparing → checking → passed
              │           │           ├────→ failed   (expectation or evidence missing, time limit)
              │           └───────────┴────→ failed   (the system or the tool does not react)
              └────────────────────────────→ not run  (the system does not start)
waiting ───────────────────────────────────→ excluded (listed exclusion)
waiting ───────────────────────────────────→ not run  (stopped with Ctrl-C)
```

A scenario never goes from `failed` to another state. Nothing is repeated automatically, because a fault
that occurs only sometimes would then stay hidden.

## Exclusion

| Field | Rule |
|-------|------|
| Scenario, part, system | Exactly one combination each |
| Reason | For example "database client is older than 3.37" |
| Approved | Date on which the requester agreed (SC-001). Without it, the run fails |

An excluded part that would work is reported, so that old exclusions are noticed.

## Limits

All are constants in `tests/system/runner/limits.py`.

| Limit | Value | When reached |
|-------|-------|--------------|
| Checks before the start | 10 seconds | The run ends with a message |
| Start of a system | 90 seconds, emulated 600 | `not run` |
| First preparation of an image | 600 seconds, emulated 3,600 | All its scenarios are `not run` |
| One scenario | 180 seconds, emulated 1,800 | `failed`, and the machine is ended |
| One command in a test system | 60 seconds, emulated 300, unless the scenario says otherwise | `failed` |
| Text that a program has to show | 20 seconds, emulated 180 | `failed` |
| Machines at once | One per processor core and 1.75 GB of free memory, at most 16. Emulated, and for a scenario that needs quiet: one per two cores | The others wait |
| Memory of a machine | 1,536 MiB | The system in it runs out of memory |
| Store disk | 1 GiB | It is full |
| Recorded messages and output | 16 MiB for each scenario | The middle is left out and marked |
| Kept folders of failures | The last 10 runs | The oldest is deleted |
