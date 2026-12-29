---

description: "Task list for Linux System Tests"
---

# Tasks: Linux System Tests

**Input**: Design documents from `/specs/002-linux-system-tests/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md) (decisions
R1 to R16 and the trial), [data-model.md](./data-model.md), [images.tsv](./images.tsv),
[contracts/command.md](./contracts/command.md), [contracts/scenarios.md](./contracts/scenarios.md),
[quickstart.md](./quickstart.md)

**Tests**: The scenarios are the feature itself. The runner has tests of its own (`--self-test`),
because a test system that reports "passed" by mistake is worse than none. They are written before the
part they check and must fail first.

**Organization**: Tasks are grouped by user story. The runner comes first, because every story needs it.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependency on an unfinished task other than those
  named)
- **[Story]**: The user story the task belongs to
- Paths are relative to the repository root. `runner/` stands for `tests/system/runner/`

## Rules for every task

- Follow `.specify/memory/constitution.md`: functions of at most 70 lines, lines of at most 100
  columns, no abbreviated names, units at the end of names, a limit for every wait and loop. Each
  scenario and each test begins with its goal and method.
- Python: only the standard library, started with `-B`. No administrator rights on the developer's
  computer. Write only to `target/system-tests/` and the Nix store.
- Wait for events and not for fixed times, unless spec 001 gives a time.
- **Never weaken a scenario to make it pass (FR-018), and repeat nothing silently.** If a scenario
  shows that `logrun` breaks spec 001 or 003, correct `src/`, add a test in `cargo test` if the fault
  can be shown there, and run the complete existing test suite. If the correction is large or not
  sensible, report it to the requester with a proposal and go on with the next task.
- Only the requester approves exclusions and known limits. `exclusions.py` holds the date of the
  approval.
- Commit only when the requester asks for it.
- A task that changes Python or Nix files is done when `tests/system/run --self-test` and
  `cargo test --test style` pass, as soon as both exist.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Programs in fixed versions, and the basic data

- [X] T001 Create `tests/system/nixpkgs.nix` with the package collection at `6aa7b2cef3e53e8098d6f01a7dc8f54b350f4957` (R2) through `fetchTarball` with its `sha256`, and `tests/system/default.nix` with the attribute `programs`: a `buildEnv` with `ignoreCollisions = true` of `qemu_kvm`, `nbdkit`, `openssh`, `xorriso`, `python3`, `curl` and `cacert`, plus `pkgsStatic.busybox` as `share/static/busybox`. All of them are in the public cache; nothing may be compiled. Done when `nix-build tests/system/default.nix -A programs --out-link target/system-tests/roots/programs` works
- [X] T002 [P] Create `runner/limits.py` with one named constant, unit at the end, for each row of the table "Limits" in `data-model.md`, with a comment on what happens when it is reached: checks before the start 10 s; start of a system 90 s, emulated 600; first preparation 600 s, emulated 3,600; one scenario 180 s, emulated 900; one command 60 s; machines at once "one per processor core and 1.75 GB of free memory, at most 16"; memory of a machine 1,536 MiB; store disk 1 GiB; recorded messages and output 16 MiB for each scenario; kept folders of failures: the last 10 runs. Also the limits of loops and polling that later tasks need
- [X] T003 [P] Create `tests/system/systems.json` with `alpine-3.25` and `almalinux-8` for x86_64. Fields as in `data-model.md`, "Test system"; address, size and checksum from `images.tsv`; `firmware` is `bios` for both. One field per line, because `tests/system/run` reads `size_bytes` with `awk`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: One system can be downloaded, prepared, started, used and ended, and results are recorded

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [X] T004 Create `tests/system/self_tests/__init__.py` with Python's `unittest`: it finds the runner's modules and all `test_*.py` beside it, runs without virtual machines, Nix builds and internet access, and gives each test a folder of its own below `target/system-tests/self-test/`. Each following task writes its tests first, in `tests/system/self_tests/test_<module>.py`. Until T017 is done, start them with `target/system-tests/roots/programs/bin/python3 -B -m unittest discover -s tests/system/self_tests -t tests/system`
- [X] T005 [P] Extend `tests/style.rs` to all `tests/system/**/*.py` (principle V): at most 70 lines per function, found by indentation, and at most 100 columns. Test the new search itself with sample text of 70 and 71 lines. The other rules of the file stay limited to `src/`
- [X] T006 [P] Create `runner/systems.py`, which reads and checks `systems.json`. Tests first: `name` "Unique together with `architecture`"; `architecture` is `x86_64` or `aarch64`; `firmware` is `bios` or `uefi`; `service_manager` is `systemd` or `openrc`; `file_system` is `ext4`, `xfs` or `btrfs`; `c_library` is `glibc` or `musl`; the checksum has 64 (SHA-256) or 128 (SHA-512) digits. An unknown name is an error that lists the valid ones.
- [X] T007 [P] Create `runner/disk.py`: starts `nbdkit` with the filters pause, error and cache, and offers pause, resume, errors on and off, kill and end (R8; exact options and the control protocol are in `research.md`, "Settings that worked"). Pause and resume return only after the confirmation. Tests first, with `qemu-io` as the client: writes hang while paused; fail with an error while errors are on; are lost after `kill` without a flush; are kept after a flush
- [X] T008 [P] Create `runner/remote.py`: commands over SSH as a given user, with input, time limit, both streams and the status (R7). The status is sent separately as in "Settings that worked". A missing status is a connection error and never a result. A second function reads both streams while the command runs and notes when output arrives and when the command ends, each in a thread of its own, so that actions of the scenario cannot delay the measurement. Tests first, with a small script in place of `ssh`: status 255 of a command and a failed connection are told apart; output above the 16 MiB limit has its middle left out and marked
- [X] T009 [P] Create `runner/console.py`: the serial line as a socket with a recording to a file for each start, so that a scenario can also log in there (C11). It returns the last messages for reports. Tests first: recording, waiting for a text, time limit
- [X] T010 Create `runner/machine.py` from T007 to T009 with the settings in `research.md`, "Settings that worked": start with an empty layer that is deleted at the end (FR-002), wait until SSH answers (press Enter in the boot menu, stop at once if the emulator ends), copy the tool to `/usr/local/bin/logrun` and compare its checksum there (FR-020), control channel (QMP), slow disk, power failure (kill emulator and `nbdkit` together, then start again), shut down, end. Emulator and `nbdkit` belong to one process group per machine that also ends if the runner is killed (SC-008). For the emulator, that takes `prctl(PR_SET_PDEATHSIG)`; `nbdkit` has `--exit-with-parent`. Look up the store disk by its serial number, not by its name
- [X] T011 [P] Create `runner/downloads.py` (FR-004, FR-022, R5): files from `systems.json` that are missing in the Nix store are listed first, then downloaded one after the other with the `curl` and `cacert` from T001 into `target/system-tests/downloads/`, verified, added with `nix-store --add-fixed`, linked in `target/system-tests/roots/` and deleted from the folder. Bar, line for each 10 % without a terminal, and messages exactly as in `contracts/command.md`, "Downloads". A download that stalls for 60 seconds is continued, at most 8 times. Tests first, with a small local web server: continues after an interruption; ends with a message after the last attempt; deletes and names a file with a wrong checksum; both kinds of display
- [X] T012 Create `runner/prepare.py` (R6): a key pair for SSH and random passwords for the accounts below `target/system-tests/`, readable only by the developer; the setup disk with the accounts `tester` and `second` ("both without special rights") and the administrator; first start; wait for `cloud-init`; compare `service_manager`, `file_system`, `c_library` and the kernel with `systems.json`; check that the system reaches no address (FR-004); switch `cloud-init` off; shut down; keep the layer in `target/system-tests/prepared/`. The key of a prepared image is the "Checksum of image, setup description and runner version. If one changes, the image is prepared again"; "runner version" means the files that affect the preparation. Afterwards the image is read-only. Tests first for the key and the setup description
- [X] T013 [P] Create `runner/records.py`: copies the store (`logrun.db` and `-wal`) out of the system, checks its integrity and returns runs and output with the SQLite of Python. Tests first, with a store that the test makes from `src/store.sql`
- [X] T014 Create `runner/scenarios/__init__.py` and `runner/compare.py`: a scenario has the fields from `data-model.md`, "Scenario", and consists of parts with preparation, evidence and expectation. `compare.py` runs a command directly and through the tool on the same system and compares both streams byte by byte and the status (FR-015). The defaults from the start of `contracts/scenarios.md` (one record, `complete`, no message, integrity) are checked unless a part says otherwise. Tests first: a part without evidence fails (FR-017); each kind of difference is found; "Warning" is "exactly one line that starts with `logrun: warning:`"
- [X] T015 Create `runner/results.py`: status `passed`, `failed`, `not run` or `excluded`; the reason is "Required for all except `passed`"; requirement, expected and actual are "Required for `failed`"; the states follow the diagram in `data-model.md`. Output, summary table, `results.json` and folders as in `contracts/command.md`, "Output". Tests first: "A scenario never goes from `failed` to another state"; a missing result never counts as passed; only the last 10 runs with failures are kept; the exit status is 0 only if every scenario passed or is an approved exclusion (FR-005)
- [X] T016 Create `runner/__main__.py` (FR-001): all options from `contracts/command.md`, "Options", except `--open` (T025). C25 first, then the longest scenarios; as many machines at once as `limits.py` allows, and a message if there are fewer because of memory; time limit for each scenario (FR-007); Ctrl-C ends all machines, reports the rest as `not run` and returns 130; `--prepare`, `--list` and `--self-test`. Tests first, with scenarios that only wait or fail: time limit, Ctrl-C, unknown names, order, and the exit statuses 0, 1, 2 and 130
- [X] T017 Create `tests/system/run` in POSIX shell: `--help` without Nix; find Nix in `PATH` or in `/nix/var/nix/profiles/default/bin` (R2); all checks from `contracts/command.md`, "Checks before the start", at once, with exactly these messages, before anything is downloaded (FR-019); no check of `/dev/kvm` for `--list`, `--self-test` and another architecture; build with `cargo build --release` or take `--program` (R4); reject a file that contains `LOGRUN_FAULT` or has the wrong architecture (FR-010); remove all variables that start with `LOGRUN_`; build the attribute `programs`; start the runner. Tests first in `tests/system/self_tests/test_run.py`, which replaces the places that the script checks: each message, two problems at once, exit status 3 in less than 10 seconds (SC-009), and the sum of the sizes that `awk` finds in `systems.json` is the one of `runner/systems.py`

**Checkpoint**: `tests/system/run --self-test` and `cargo test --test style` pass, and
`tests/system/run --prepare --system alpine-3.25 --system almalinux-8` prepares both systems without a
new download.

---

## Phase 3: User Story 1 - See whether the tool works on every supported Linux system (Priority: P1) 🎯
MVP

**Goal**: One command starts all 11 systems and shows for each whether the basic scenario passed

**Independent Test**: `tests/system/run --scenario C25` reports `PASSED` on 11 systems in at most 5
minutes. With a tool that returns a wrong exit code, it reports `FAILED` and returns 1

- [X] T018 [US1] Implement C25 in `runner/scenarios/basic.py` as in `contracts/scenarios.md`: input of 1 MiB with all byte values, both streams, status 7; SIGTERM (143); missing command (127); all records. The second part does the same with `chroot` in a folder that contains only the tool and `share/static/busybox` from T001 (003/FR-001, FR-002). The first part runs before any package is added
- [X] T019 [US1] Run C25 on `alpine-3.25` and `almalinux-8`, and compare with the times of the trial (18 and 35 seconds with 8 machines at once). Check that a file from one machine is missing in the next one (FR-002). Correct `runner/` where needed
- [X] T020 [US1] Add `debian-12`, `debian-13`, `ubuntu-22.04`, `ubuntu-26.04`, `almalinux-10`, `alpine-3.22`, `fedora-45` and `opensuse-leap-16.1` to `tests/system/systems.json` from `images.tsv` (FR-009; 3.9 GB of downloads). One at a time, each with C25 before the next one. Settings that only one system needs go into its entry and not into the runner. The security rules of each system stay switched on (FR-011)
- [X] T021 [US1] Create `tests/system/nixos.nix` and the attribute `nixos_image` in `tests/system/default.nix` (R5): built without a virtual machine and without user namespaces; `firmware` is `uefi`; SSH, serial console and Python (R12); accounts `tester` and `second`, whose key and passwords a small service takes from the setup disk at the first start, because NixOS creates accounts from its configuration. Add `nixos-26.11` to `tests/system/systems.json` and run C25 there
- [X] T022 [P] [US1] Create `runner/exclusions.py`: "Scenario, part, system: Exactly one combination each", reason, and the "Date on which the requester agreed (SC-001). Without it, the run fails". Tests first: an exclusion without a date fails the run; an excluded part that would work is reported
- [X] T023 [US1] Create `runner/coverage.py`, which writes `tests/system/COVERAGE.md` from the requirements that the scenarios name, from the lists in both specifications (all of spec 001, and 003/FR-001 to FR-009) and from `exclusions.py` (FR-016, R16). Reasons for requirements without a scenario: 001/FR-008, FR-010, FR-011 and FR-016, 003/FR-005 and FR-009, as in the assumptions of `spec.md`. Tests first: the file is out of date; a requirement is neither checked nor listed; a scenario names an unknown requirement. Scenarios that are still missing are listed as open until T053
- [X] T024 [US1] Complete the failure report in `runner/results.py` (FR-006): system, scenario, requirement, expected, actual and folder on the screen; messages of the system, all commands with their output, and the store in the folder. Tests first in `tests/system/self_tests/test_results.py`, with a scenario that fails on purpose
- [X] T025 [US1] Add `--open` to `runner/__main__.py`: exactly one system; with `--scenario`, after its preparation; a command line over SSH as the administrator; `exit` ends the machine
- [X] T026 [US1] Create `tests/system/broken/wrong_exit_code.patch` for `src/` and the script `tests/system/check_detection` (R15): it applies a patch to a copy of the source code in `target/system-tests/broken/`, builds it, runs the named scenario on `alpine-3.25` and succeeds only if that scenario fails because of this fault. A patch that does not fit is an error
- [X] T027 [US1] Update `README.md`: a section "System tests" below "Develop" with the one-time setup (Nix, permission for `/dev/kvm`, disk space and memory), the command, its most important options and how to delete everything, including `target/system-tests/roots/`; a list of the tested systems with their versions near "Install" (FR-021). Add a test in `tests/system/self_tests/test_documents.py` that compares this list with `systems.json`
- [X] T028 [US1] Run the checks 1, 2, 3, 6 and 7 of `quickstart.md` (7 with C25) and `tests/system/check_detection`. Interrupt a download and continue it. Check that the basic scenario on all systems takes at most 5 minutes (SC-004), that `cargo test` works without Nix in `PATH` (FR-008), that nothing has changed outside `target/` and the Nix store (FR-003), and that no process is left (SC-008)

**Checkpoint**: User Story 1 works on its own. The tool has been tried on 11 real systems.

---

## Phase 4: User Story 2 - Real storage trouble and power failures (Priority: P1)

**Goal**: The promises about storage trouble hold on real disks

**Independent Test**: `tests/system/run --scenario C01` to `C07` and `C28` pass on one system, and each
result shows the evidence that its condition occurred

- [X] T029 [P] [US2] Create `tests/system/update_packages` (R11): it starts the system once with access to the internet, which `runner/machine.py` allows only for this command, asks its package manager for the addresses, sizes and checksums of the named packages and everything they depend on that is missing in the image, and writes `tests/system/packages/<name>.json`. Prefer addresses that keep old versions, for example those of the supplier's archive. For NixOS, a second result of `tests/system/nixos.nix` takes the place of the file
- [X] T030 [US2] Create `runner/packages.py`: installs the listed packages in a running system without a network, with the package manager of the system; on NixOS by a change to a second configuration. Extend `runner/downloads.py` to packages, with one bar for each system. Tests first: a package without a checksum is refused. Then create the lists for quota tools on systems that lack them
- [X] T031 [US2] Implement C02, C06 and C07 in `runner/scenarios/storage.py`. C02 has two parts: disk mounted read-only, and a folder of the administrator. C06 compares the type of the file system with `systems.json` and adds a store in memory. C07 confirms that there was no store and that all 100 commands ran at the same time
- [X] T032 [US2] Implement C03 and C04 in `runner/scenarios/storage.py` with output that forces a sync (`research.md`, "Settings that worked"). Evidence for C03: write errors in the kernel's messages. Evidence for C04: both confirmations, and state `D` of a thread of the tool in `/proc/*/task/*/stat`, not `pidof`. C04 checks the known limit: the tool ends "within 2 seconds after the disk responds again"
- [X] T033 [US2] Implement C05 in `runner/scenarios/storage.py`: three finished runs, `sync`, a fourth in progress, a file without `sync`, power failure, new start. Evidence: another `/proc/sys/kernel/random/boot_id`, and the file is gone or empty
- [X] T034 [US2] Implement C28 in `runner/scenarios/storage.py` with the settings for a store at its limit from `research.md`, "Settings that worked". Evidence: writing 4 MiB directly takes more than 3 seconds. Check that the output is held up for at most 5 seconds, that each run ends when the save in progress is finished, and that the store is within its limit after two more fast runs
- [X] T035 [US2] Implement C01 in `runner/scenarios/storage.py` in two parts: 8 MiB left on the store disk, and a quota of 8 MiB for `tester` with the means of the file system. If the kernel of a system has no quotas, propose an exclusion for this part in `runner/exclusions.py` without a date
- [X] T036 [P] [US2] Add the known limit on hanging and very slow disks (R9) to "Known limits" in `README.md` and in `specs/001-command-capture/contracts/cli.md`, with the same words in both: the tool ends only when the save in progress is finished, while output, warning and status are right. Add a test in `tests/system/self_tests/test_documents.py` that finds this entry in both
- [X] T037 [US2] Run C01 to C07 and C28 on all 11 systems (FR-014). Deal with each failure according to FR-018. Update `tests/system/COVERAGE.md`

**Checkpoint**: User Stories 1 and 2 work. The behaviour on real disks is known on each system.

---

## Phase 5: User Story 3 - Sessions, services, users and restricted environments (Priority: P2)

**Goal**: Signals, terminals and permissions behave as in a direct run outside a developer's terminal
too

**Independent Test**: `tests/system/run --system debian-13` passes for C08 to C23, C26 and C27

- [X] T038 [US3] Add `less`, `vi`, `nano`, `tmux`, `podman` and the database client to the package lists in `tests/system/packages/` and to `nixos_programs` in `tests/system/default.nix`, only where the image lacks them (needs T029 and T030)
- [X] T039 [P] [US3] Create `runner/terminal.py`: a terminal of a given size in which a scenario types keys and waits for text, for a remote login (`ssh -tt`) and for the console (T009), where it logs in with the password from T012. Tests first, with a local shell: keys, change of the size, time limit
- [X] T040 [US3] Implement C09 in `runner/scenarios/sessions.py` for `systemd` and OpenRC: a service that ends by itself, with status 3, and is stopped; with `systemd` also with `KillMode=process`, so that only the tool gets the signal. Compare result and remaining processes with the same service without the tool
- [X] T041 [US3] Implement C10 in `runner/scenarios/sessions.py` and C11 in `runner/scenarios/interactive.py` with T039: the connection is cut by killing the client; Ctrl-C, Ctrl-Z and `fg`, size and hidden input on the console, in a remote login and in `tmux`. The hidden input is neither on the screen nor in the record
- [X] T042 [US3] Implement C12 and C13 in `runner/scenarios/interactive.py`: `less`, `vi` and `nano` from the supplier, with the same settings of the terminal afterwards; loop with Ctrl-C, pipeline that ends early and the exit codes 0, 1, 126, 127 and 255 in each common shell of the system, including its default shell
- [X] T043 [US3] Implement C08 and C14 in `runner/scenarios/sessions.py`. C08: the administrator of the system sets `oom_score_adj` so that first the command and then the tool is the victim, and the kernel's messages name the killed process. C14: use the collection of crash dumps that the system has, and a plain file through `core_pattern` where it has none. The direct run must create exactly one dump
- [X] T044 [US3] Create `tests/system/guest/block_signals.py` (R12: `rt_sigprocmask` by its number, 14 on x86_64 and 135 on aarch64, then `execvp`) and implement C26 in `runner/scenarios/sessions.py`: each signal from 1 to 64 that ends a program in the direct run; same status, number and name in the record; names are the same on all systems. With 32 to 34 blocked before the start, they are still blocked in the command (`SigBlk` in `/proc/self/status`)
- [X] T045 [P] [US3] Implement C15, C16 and C17 in `runner/scenarios/restricted.py`: `tester` and `second` with `umask 000`; the administrator on behalf of `tester`, and an account without a home folder; a file system with `noexec`
- [X] T046 [US3] Implement C18 in `runner/scenarios/restricted.py`: `podman run --rootfs` with a folder that contains the tool and the static `busybox`, `--network none` and otherwise the default rules of the supplier; without a terminal; and in a `chroot` without `/dev/pts` and `/proc`
- [X] T047 [US3] Implement C19, C20, C21 and C27 in `runner/scenarios/restricted.py`: limits with `ulimit` (3 to 12 open files, no further process, 64 MiB of address space); clock one hour forward and back during a run of 4 seconds; bytes that are not text with `LC_ALL` as `C`, `C.UTF-8` and unset; `LD_PRELOAD` with an existing library of the system, looked for in `/proc/PID/maps` of the command and of the tool
- [X] T048 [P] [US3] Implement C22 in `runner/scenarios/stores.py`: take the queries from the section "Look up runs" of `README.md` itself, so that the two cannot differ, and run them with the supplier's database client. Propose an exclusion without a date for `almalinux-8`, whose client cannot open the store
- [X] T049 [US3] Implement C23 in `runner/scenarios/stores.py` with a second machine: a store from `alpine-3.25` (on Alpine: from `debian-13`) is copied, continued and read again at its origin. The first record contains the output of `uname -m` and `/etc/os-release` as evidence of the origin
- [X] T050 [US3] Run C08 to C23, C26 and C27 on all 11 systems (FR-014). Deal with each failure according to FR-018. Update `tests/system/COVERAGE.md`
- [X] T051 [US3] Show the requester all proposed exclusions with their reasons, and enter the date of each approval in `runner/exclusions.py`. A rejected one becomes a task here

**Checkpoint**: `tests/system/run` runs all 27 scenarios for x86_64 on 11 systems.

---

## Phase 6: User Story 4 - Other processor architectures (Priority: P3)

**Goal**: The same scenarios run on aarch64, by emulation or on a real ARM computer

**Independent Test**: `tests/system/run --arch aarch64 --scenario C25` passes on an x86_64 computer,
and each line says `emulated`

- [X] T052 [US4] Add the attribute `aarch64_build` to `tests/system/default.nix` and use it in `tests/system/run` (R13): `clang`, `llvm-ar` and `rust-lld` with the headers of musl and the kernel from the cache for aarch64, and the variables from `tests/alpine/check_aarch64.sh`. On an ARM computer, the documented build is used. Done when `file` calls the result a static program for ARM aarch64
- [X] T053 [US4] Extend `runner/machine.py` to aarch64: `qemu-system-aarch64` from `pkgs.qemu`, machine `virt`, firmware for aarch64, hardware support only on an ARM computer. `pkgs.qemu` is downloaded only when it is needed. Add `almalinux-10` and `alpine-3.25` for aarch64 from `images.tsv` to `tests/system/systems.json` (FR-012). Limits for emulation from `runner/limits.py`; limits of spec 001 are not judged there (FR-013). Each result and each line says `emulated`. Tests first for the marking and the limits. From here on, `COVERAGE.md` may not list missing scenarios as open, except C24
- [X] T054 [US4] Create the package lists `tests/system/packages/almalinux-10-aarch64.json` and `alpine-3.25-aarch64.json` with `update_packages --arch aarch64`
- [X] T055 [US4] Implement C24 in `runner/scenarios/stores.py`: a prepared image of its own for `almalinux-10` on aarch64 with the package `kernel-64k`; evidence: `getconf PAGESIZE` gives 65536; basic scenario, C07 and 32 MiB of output; less than 64 MiB of memory for the tool. On all other systems, the scenario names why it does not run there
- [X] T056 [US4] Extend C23 in `runner/scenarios/stores.py`: on aarch64, the store comes from x86_64 and goes back there
- [X] T057 [US4] Run check 8 of `quickstart.md`: all scenarios on both emulated systems in at most 2 hours (SC-005). Deal with each failure according to FR-018. Add aarch64 and what emulation does not show to `README.md`. A run on a real ARM computer stays open until one is available, and is required before the first release for aarch64

**Checkpoint**: All user stories work.

---

## Phase 7: Polish & Cross-Cutting Concerns

**Purpose**: Evidence for the success criteria

- [X] T058 [P] Create the other four patches in `tests/system/broken/` and add them to `tests/system/check_detection` (SC-003): changed output (found by C25), missing record (C25), signal not passed on (C09, in the part with `KillMode=process` on `almalinux-8`, because otherwise the service manager also signals the command), cut-off record shown as complete (C01). Each must be found by the named scenario
- [X] T059 Run `tests/system/run` completely and check 5 of `quickstart.md`: at most 60 minutes, no scenario longer than 3 minutes on one system (SC-004), own store unchanged, no process left (SC-008). If the time is missed, look first at the start of the systems (R6)
- [X] T060 Final state of `tests/system/COVERAGE.md`: every functional requirement of spec 001 and 003/FR-001 to FR-009 is checked or listed with a reason (SC-006), and nothing is open
- [X] T061 Run the complete existing tests from `README.md`, "Develop", on the developer's computer and in the Alpine container, even if `src/` has not changed
- [X] T062 Enter the measured times, sizes and memory into `specs/002-linux-system-tests/research.md` (R14) and `plan.md`, and remove the marks "(not tried)" where they no longer apply. Compare `README.md` and both contracts with the finished command
- [X] T063 Let `tests/system/run` run completely ten times in a row and compare the ten `results.json` (SC-002). It uses all processor cores, so agree on the time with the requester. A result that differs even once is a fault to be explained, not a reason to repeat. **Postponed by the requester on 28 December 2026**: the ten runs are part of testing and implementing [Git Information in Records](../004-git-commit-history/spec.md) (SC-008 there). In the first ten, one of 2,970 results differed; cause and correction are in `research.md`. Done on 29 and 30 December 2026: none of 3,300 results differed
- [X] T064 Follow `README.md` from a fresh copy of the project to the first result (SC-007), and go through all checks of `quickstart.md` once more

---

## Dependencies & Execution Order

### Phases

```text
Setup (T001–T003) → Foundation (T004–T017) → US1 (T018–T028) → US2 (T029–T037) → US3 (T038–T051)
    → US4 (T052–T057) → Polish (T058–T064)
```

- **US1** needs only the foundation. It is the first useful result.
- **US2** needs the systems from US1.
- **US3** needs T029 and T030 from US2 (supplier's packages). Its scenarios are otherwise independent
  of US2.
- **US4** can start with C25 after US1. All its scenarios need US2 and US3.
- **Polish** needs all stories. T058 needs only C01 and C09.

### Within the phases

- Foundation: T004 first. T010 needs T007, T008 and T009. T011 needs T006. T012 needs T010 and T011.
  T013 needs T008. T014 needs T008 and T013. T016 needs T006, T012, T014 and T015. T017 comes last.
- US1: T018 → T019 → T020 → T021. T023 needs T022. T028 comes last.
- US2: T029 → T030 → T035. T031 to T035 change the same file, so one after the other.
- US3: T040 to T044 change `sessions.py`, T045 to T047 `restricted.py`, T048 and T049 `stores.py`. The
  three files can be worked on at the same time. T041 and T042
  need T039; T041, T042, T046 and T048 need T038.

### Parallel Opportunities

| Phase | At the same time |
|-------|------------------|
| Setup | T002, T003 |
| Foundation | T005 to T009 after T004, then T011 and T013 beside T010 |
| US1 | T022 beside T018 to T021 |
| US2 | T029 and T036 beside T031 to T034 |
| US3 | T039, T045 and, after T038, T048 beside T040 |
| Polish | T058 beside T059, except for the runs |

Runs of the scenarios (T019, T020, T028, T037, T050, T057, T059, T063) use all processor cores. Only
one of them can run at a time.

## Parallel Example: User Story 3

```text
Task: "Create the terminal for scenarios in runner/terminal.py"               (T039)
Task: "Implement C09 in runner/scenarios/sessions.py"                         (T040)
Task: "Implement C15, C16 and C17 in runner/scenarios/restricted.py"          (T045)
Task: "Implement C22 in runner/scenarios/stores.py"                           (T048)
```

## Implementation Strategy

### MVP First (User Story 1)

1. Setup and foundation (T001 to T017), tried with the two systems whose images are already there.
2. User Story 1 (T018 to T028). The other images are downloaded in T020 (3.9 GB) and T021.
3. **Stop and check**: The promise "one program file for every maintained Linux system" is then tested
   on all 11 systems with their own kernels. So far, only two of them have been tried.

### Incremental Delivery

1. US2 answers the question with the highest risk: storage trouble on real disks.
2. US3 covers the places where systems differ most.
3. US4 adds aarch64.
4. The ten complete runs come last, because each correction of the tool would make them worthless.

## Notes

- After each phase, report the results to the requester, including faults found in the tool and
  proposals for exclusions.
- A scenario that passes at the first attempt has to prove itself too: check its evidence in the folder
  of the run before the task is marked as done.
