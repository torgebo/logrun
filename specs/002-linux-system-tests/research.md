# Research: Linux System Tests

**Date**: 2026-12-27 | **Plan**: [plan.md](./plan.md)

Requirements of [spec 001](../001-command-capture/spec.md) and
[spec 003](../003-drop-glibc/spec.md) are written as 001/FR-004 and 003/FR-001.

Decisions marked with "tried" were tried with real virtual machines: a prototype of the runner started
the two most different systems, Alpine 3.25 and AlmaLinux 8, and ran the scenarios C03 to C05, C07, C25
and C28 in them. The results are under [Trial](#trial).

## Results

| Question | Result |
|----------|--------|
| How can the tests use the hardware support for virtual machines? | By running as the developer and not as a Nix build (R1). No administrator is needed. |
| Are there official images for all 11 systems? | For 10, with fixed version numbers. The NixOS image is built from its configuration (R5). |
| Can real disk faults be produced? | Yes, tried: hanging, errors, slow disk and power failure (R8). |
| Does the tool work on kernel 4.18? | Yes, tried on AlmaLinux 8. The newest system call it uses exists since 2.6.36 (R10). |
| Does the tool follow spec 001 on a disk that hangs? | **No.** The caller waits until the disk responds, not 5 seconds. A very slow disk has the same effect (R9). |
| How much has to be downloaded? | About 7 GB for x86_64 and 1.1 GB more for aarch64 (R14) |

## Decisions

### R1. The tests run as the developer, not as a Nix build

- **Finding**: Nix offers its builds the feature `kvm`, and `/dev/kvm` exists in the build environment.
  But the build accounts are not in the group `kvm` and cannot open it. The developer's account can.
  Nix's own tests for complete systems would therefore run in emulation, without saying so.
- **Decision**: Nix provides the emulator, the images and the runner. The runner is then started like
  any other program, with the developer's rights.
- **Rationale**: This needs no change by an administrator (FR-003). It also makes other requirements
  possible that a Nix build does not allow: testing any given file (FR-020), a result for each
  scenario even if others fail (FR-005), opening a system (FR-006), and several machines at once,
  although Nix is set to one task at a time.
- **What is lost**: Nix does not isolate the runner. The test systems have no connection to the
  internet (R7), and the runner writes only to `target/system-tests/`.
- **Alternatives**: Adding the 32 build accounts to the group `kvm` works only after a change to the
  system on each computer, and solves none of the other points.

### R2. Plain Nix files and a start script

- **Decision**: `tests/system/default.nix` with one pinned version of the package collection, and the
  shell script `tests/system/run` as the documented command.
- **Rationale**:
  - The newer form ("flakes") is switched off in the installed Nix 2.36.1 and calls itself
    experimental. It would need an option in each command, and it ignores files that are not in git.
  - The checks of FR-019 have to come before Nix starts to download, otherwise the 10 seconds of
    SC-009 cannot be kept. A shell script can do that.
  - The script also finds Nix if the shell does not know it yet, as was the case here.
- **Version**: The branch `nixos-26.11`, which also provides the NixOS test system. On the day of
  planning this was `nixos-26.11.3765.6aa7b2cef3e5`.

### R3. A runner of our own

- **Decision**: A runner in Python that uses only Python's standard library. The scenarios are Python
  functions that send shell commands to the test system.
- **Rationale**: The candidates were examined:

| Candidate | Why not |
|-----------|---------|
| Test driver of NixOS | Made for NixOS machines. Others need an extra service in the image that speaks its private protocol, and Alpine has no systemd to start it. One test is one Nix build (R1), and there is no result for each scenario. Its part for machines alone has 2,232 lines, without a promise of stability. |
| [nix-vm-test](https://github.com/numtide/nix-vm-test) | Supports Ubuntu, Debian, Fedora, Rocky and Arch, but not Alpine, openSUSE or NixOS. It builds its images in a Nix build that needs `kvm` (R1). |
| Rust, as in the other tests | Rust's standard library has no JSON, which the emulator's control channel uses, and no process pool. That would mean new dependencies. |

- **Consequence**: The project gets a second language, but only in `tests/system/`. The rules for
  function and line length apply there too, and `tests/style.rs` checks them.

### R4. The program file comes from the documented build

- **Decision**: Without `--program`, the script runs `cargo build --release` and tests the result. Nix
  does not compile the tool.
- **Rationale**: It is then exactly the file that users get (FR-010). A build by Nix would differ in the
  C compiler and would have to repeat the pinned version of Rust. Its C compiler for musl is also not in
  the public cache, so it would first be compiled itself.
- **Consequence**: Besides Nix, the tests need the software for building that the README lists.

### R5. Images of the systems

- **Decision**: The suppliers' official cloud images, with a fixed version and a checksum in
  `systems.json`. The runner downloads them with the `curl` that Nix provides, verifies them and adds
  them to the Nix store.
- **Why not by Nix itself**: For Nix, such a download is a build. It has no progress bar of its own and
  starts again from the beginning after an interruption (FR-022). An image added by the script gets
  exactly the path that Nix expects for it, so Nix does not download it again (tried with Alpine 3.25).
  If it is missing, Nix still can.
- All of these addresses existed on 27 December 2026. [images.tsv](./images.tsv) has them in full, with
  size and the supplier's checksum:

| System | Image | MB |
|--------|-------|----|
| Debian 12 | `cloud.debian.org`, bookworm, genericcloud, 20261217-2695 | 348 |
| Debian 13 | `cloud.debian.org`, trixie, genericcloud, 20261217-2695 | 341 |
| Ubuntu 22.04 | `cloud-images.ubuntu.com`, release-20261213 | 704 |
| Ubuntu 26.04 | `cloud-images.ubuntu.com`, release-20261212 | 846 |
| AlmaLinux 8 | GenericCloud 8.10-20261123 | 1,807 |
| AlmaLinux 10 | GenericCloud 10.3-20261207.0 | 520 |
| Alpine 3.22 | nocloud 3.22.4, bios, cloudinit | 182 |
| Alpine 3.25 | 3.25.0, cloudinit | 160 |
| Fedora 45 | Cloud Base Generic 45-1.4 | 606 |
| openSUSE Leap 16.1 | Minimal-VM Cloud, Build4.11 | 342 |
| NixOS 26.11 | Built, see below | about 500 |
| AlmaLinux 10, aarch64 | GenericCloud 10.3-20261207.0 | 464 |
| Alpine 3.25, aarch64 | 3.25.0, cloudinit | 206 |

- **NixOS** has no such image. The usual way to build one starts a virtual machine inside a Nix build
  (R1). The module `image/repart.nix` does not need one, but it needs user namespaces, which Ubuntu
  24.04 and newer forbid for the accounts of Nix. So `default.nix` puts the image together with
  `make-ext4-fs.nix`, `mtools` and `sfdisk`.
- **Alternatives**: Installing each system from its packages would not give the "standard installation"
  that FR-010 asks for. Container images have no kernel and no service manager.

### R6. A fresh system for each scenario

- **Decision** (tried): Each image is started once to set up accounts and keys through `cloud-init`,
  which the official images contain, and is then shut down. This prepared image is kept. Each scenario
  starts from an empty layer on top of it, which is deleted afterwards.
- **Rationale**: The first start of an image is slow and always the same. The layer guarantees FR-002 at
  almost no cost.
- **If starting takes too long** (SC-004): Continue from a saved state of the running machine. This is
  not the first choice, because the clock and random numbers would then be the same in each scenario.

### R7. Connection to the test system

- **Decision** (tried): Commands go over SSH, through a port that only the developer's computer can
  reach. The system's messages and its console are on a serial line, which the runner records. The
  emulator's control channel is used for power failures and slow disks.
- **Rationale**: SSH works the same on all systems, provides real remote logins (C10, C11), and needs no
  extra service. With the network option `restrict=on`, the system reaches neither the internet nor the
  developer's computer, but the forwarded port still works
  ([QEMU documentation](https://www.qemu.org/docs/master/system/invocation.html)).

### R8. Real disk faults

- **Decision** (tried): The store is on a disk of its own, which the program `nbdkit` provides
  outside the test system:

```text
test system → pause → error → cache → log → file
```

| Fault | How | Corner cases |
|-------|-----|--------------|
| Disk stops responding | The [pause filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-pause-filter.1.en.html) holds all requests until it is told to go on, and confirms both | C04 |
| Disk reports errors | The [error filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-error-filter.1.en.html) returns errors as long as a certain file exists | C03 |
| Power failure | The [cache filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-cache-filter.1.en.html) keeps writes until the system flushes them. The emulator and `nbdkit` are killed together, so everything that was not flushed is lost | C05 |
| Very slow disk | The emulator limits the speed, and the limit can be changed while the system runs | C28 |
| Full disk, quota, read-only, `noexec` | Inside the test system, with its own means | C01, C02, C17 |

- **Rationale**: Killing only the emulator would not be a real power failure: what the system has
  written but not flushed would survive on the developer's computer.
- **Two settings matter**: The emulator must pass errors on (`werror=report`), because by default it
  stops the machine when the disk is full. The disk must be connected as `virtio-blk`, which waits for a
  silent disk without a time limit.
- **The log** ([log filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-log-filter.1.en.html))
  shows when the disk of the computer was busy with the file. C04 needs that to judge the end of the tool.
- **Why a disk of its own**: If the system's disk hangs, the command hangs too, also in a direct run.
- **Alternatives**: `dmsetup` inside the test system can do some of this, but is not installed
  everywhere and needs other commands on each system.

### R9. A hanging disk keeps the tool from ending

- **Finding**: 001/FR-022 allows 5 seconds of waiting for storage. With a disk that stops responding,
  the tool does not keep this. At first, the store was put on a file system in user space
  (`fuse-overlayfs`), which was frozen at six different moments of a run and thawed after 14 seconds:

| | Result in 6 of 6 runs |
|---|---|
| Output | All 200 lines reached the caller |
| Warning | `record 2 is incomplete: storage held the command up for more than 5000 ms` |
| Status | 3, as in a direct run |
| End of the tool | Only when the file system responded again, after 14.3 to 15.3 seconds instead of at most 7.3 |

- **Confirmed on a virtual disk** (C04): The disk stopped for 15 seconds. The warning came after 5
  seconds, and the tool ended 0.9 seconds after the disk was back.
- **Slow disks have the same effect** (C28). A run that prints 8 MB, with a store at its size limit,
  takes 0.1 seconds on a fast disk. With a limited disk it took:

| Speed of the disk | Nothing else unsaved | 80 MB unsaved from earlier runs |
|-------------------|----------------------|---------------------------------|
| 20 MB/s | 4.2 and 0.3 s | 8.6 s |
| 5 MB/s | 15.9 and 15.7 s | 19.5 s |
| 1 MB/s | 9.7 and 9.8 s | more than 75 s |

  At most 5.1 seconds are allowed. There was no warning, because the records were complete.
- **Cause**: The storage thread is inside a sync that the kernel does not interrupt, not even for
  SIGKILL. Samples at 5 MB/s show that the main thread ended after about 5 seconds, as intended, but
  the kernel tells the caller only once all threads have ended.
- **Existing tests** did not notice, because their simulated failures return an error or hold a lock.
  Both can be interrupted.
- **Options**, between which FR-018 lets the requester choose:

| | A. Known limit | B. Storage in a process of its own |
|---|---|---|
| Change | One entry in the list of known limits. C04 checks that output, warning and status are right, and that the tool ends as soon as the disk responds | The storage thread becomes a second process. The queue moves to shared memory, and waking each other needs other means |
| Effect | On a hanging disk, the caller waits until it responds | The tool ends after 5 seconds. The second process stays until the disk responds, and can then still mark the record |
| Cost | None for the tool | A change to the central parts `queue.rs`, `recorder.rs` and `run.rs`, and to principle VI of the constitution, which allows a thread |
| New risks | None | A process that remains after the run, for example in a service (C09), and signals that reach two processes |

- **Decision** of the requester on 27 December 2026: A, for hanging and for very slow disks. The output
  is not held up, the result is right, and a disk that is silent for more than 5 seconds usually stops
  the command itself as well. B would be worth a specification of its own if the store is to be used on
  unreliable disks. The plan records A as an exception.

### R10. Old kernels

- **Finding**: `strace` recorded the finished program in six situations: normal run, 30 MB of output,
  command not found, killed command, terminal, and a store at its size limit. It used 43 different
  system calls. The newest are `prlimit64` (Linux 2.6.36) and `pipe2` (2.6.27), according to the manual
  page `syscalls(2)`. No newer option of an older call was seen.
- **Conclusion**: The oldest kernel of the test systems, 4.18 in AlmaLinux 8, is no problem. The trial
  confirms it. Rare paths that neither has reached remain open, which is what the tests are for.

### R11. Programs from the supplier

- **Need**: Some scenarios need programs in the supplier's version that the image may not contain:
  pagers and editors (C12), a terminal multiplexer (C11), container software (C18), the database client
  (C22), tools for quotas (C01).
- **Decision** (tried on all 11 systems): For each system, a file `packages/<system>.json` lists the
  packages with address, size and checksum, including what they depend on and the image lacks. The
  maintenance command `update_packages` creates it by asking the system's own package manager. The
  runner downloads the packages like the images (R5), because Nix would show no progress for them
  either. A scenario that needs them installs them without a network. The lists come to 5 MB (Fedora)
  to 87 MB (Ubuntu 22.04, because of the kernel module for quotas), 410 MB in total.
- **NixOS** has no packages of this kind. The programs are part of a second configuration
  (`nixos_programs` in `default.nix`). Its files are copied into the running system, which then changes
  to it.
- **Rationale**: Only the package manager knows what the image already contains. FR-004 requires fixed
  versions. The tool itself is tested without these packages first (C25).
- **Exclusion** for C22 on AlmaLinux 8, approved on 28 December 2026: its client 3.26 cannot open the
  store at all, because the tables are strict, which needs 3.37. The README asked for 3.38 because of a
  single function in the first query. The query now uses an older one, so Ubuntu 22.04 with its 3.37.2
  needs no exclusion.
- **Installed once**: `prepare.py` installs all programs of a system in a second prepared image, and
  scenarios with programs start from it. Installing them in each scenario took 144 seconds on
  AlmaLinux 8 when the computer was busy, because podman's packages build the rules of SELinux twice,
  and would take far longer in emulation. C25 still runs on the image without any addition.
- **Quotas** (C01) work on all systems. An exclusion is not needed.

### R12. No compiled helpers in the test systems

- **Decision**: Scenarios use the shell and Python, which `cloud-init` needs and which is therefore on
  each image. The configuration of the NixOS image adds it.
- **Tried** on Ubuntu, and all as in a direct run:
  - Blocking the signals 32 to 34 before the tool starts: ten lines of Python with a direct system call.
  - Ending by the signals 32 to 34: `kill` in the shell gives the status 160, 161 and 162.
- **One finished program is brought along**: C25 and C18 need a program without libraries. The package
  collection has `pkgsStatic.busybox`, and the public cache provides it for both architectures.
- **Loader variables** (C27): A missing library in `LD_PRELOAD` leads to a message with glibc, but is
  ignored silently on Alpine. The scenario therefore names an existing library and looks for it in the
  memory map of the command, where it must be, and of the tool, where it must not be.

### R13. aarch64

- **Decision** (tried): The emulator for all processors instead of the one for the computer's own,
  with the images of AlmaLinux 10 and Alpine 3.25. For C24, the kernel package `kernel-64k` of
  AlmaLinux 10 is installed when the image is prepared.
- **Program file**: On x86_64, it is built with `clang` and musl's headers for aarch64, the way that
  `tests/alpine/check_aarch64.sh` already does. Nix provides both, so no container is needed.
- **On an ARM computer**, the same images run with hardware support, and the documented build creates
  the program file.
- **Only one emulated machine for two processor cores** (measured): An emulated processor is always
  busy. With eight machines of two processors each on 8 cores, the start of AlmaLinux 10 took 7 minutes
  and a single remote command 7 seconds, and 13 of its 28 scenarios failed, most of them at a time
  limit. With four, each machine is about twice as fast.
- **Scenarios wait for events, not for seconds**: In emulation, 7 seconds can pass before a command even
  starts. A scenario therefore acts when the command has printed something or the shell shows its
  prompt, and a command that has to last longer waits for a file from the runner. This holds on x86_64
  as well, where the old waiting times were long enough only by chance.
- **What emulation cannot show**: The time limits of the tool (FR-013). When 100 runs start at once
  (C07), many reach the limit of 5 seconds. There, each run has to be recorded completely or reported
  by a warning.

### R14. Time, memory and disk space

| Resource | Amount | Basis |
|----------|----------|-------|
| Download, x86_64 | About 7 GB | Images 5.9 GB and programs 0.5 GB (measured), NixOS about 0.5 GB |
| Supplier's packages (R11) in addition | 0.4 GB, and 0.8 GB of disk space for NixOS | Measured |
| Download, aarch64 in addition | 1.1 GB | Images 0.7 GB, larger emulator 0.5 GB (measured) |
| Disk space, x86_64 | About 15 GB | Images 5.9, programs 1.6, packages and NixOS 1.7, prepared images 2.8, running machines at most 2.8 GB (measured) |
| Disk space, aarch64 in addition | About 5 GB | Images 0.7, emulator 2.2, compiler 1.7 GB (measured) |
| Memory | 12 GB | 8 machines with 1.5 GB each (tried) |
| First preparation | 3.5 minutes | 21 images, without the downloads (measured) |
| Complete x86_64 run | 23 to 27 minutes | 330 tests, 8 at a time, C31 only 4 at a time (measured 10 times). No scenario takes longer than 112 seconds (C28 on Ubuntu 26.04). Without C29 to C31, there were 297 tests in 21 to 23 minutes |
| Complete aarch64 run, emulated | 61 minutes | 55 tests, 4 at a time (measured). The longest scenario takes 12 minutes (C09 on AlmaLinux 10) |

- All of this is within the limits of the specification: 30 GB of disk space, 16 GB of memory, 60
  minutes, and 3 minutes for one scenario (SC-004). The processor is the limit: more than 8 machines
  at once would not help.

### R15. Checking that the tests notice faults

- **Decision**: Small patches in `tests/system/broken/`, one for each fault of SC-003, and two for
  Git information. A script applies each to a copy of the source code, builds it, and runs the scenario that must fail.
- **Rationale**: Such a program differs from the real one only in the fault. A patch that no longer fits
  the source code is reported, so the check cannot pass by accident.

### R16. The overview of requirements

- **Decision**: Each scenario names the requirements it checks. The runner creates the overview
  `tests/system/COVERAGE.md` from this and from the lists in both specifications. A test fails if the
  file is out of date or a requirement is neither checked nor listed with a reason.

### R17. A failing disk does not always lead to a warning

- **Finding**: In the eighth run of a series of complete runs on 29 December 2026, C03 failed on Debian 12.
  The disk had failed, the record was lost, and there was no warning, although 001/FR-021 demands one.
- **Cause**: The tool writes into the memory of the kernel and syncs only when it merges the log. The log
  has to be larger than 4 MiB for that, and no output may be waiting. The tool saves output after 0.25
  seconds. If the next output comes after 0.3 seconds, as in C03 until then, a short delay is enough to
  miss the pause. If it misses all of them, it never syncs. At the end, it only merges logs of 4 to 8 MiB.
- **Not all systems need a sync** to report the failure. Five runs on each, in which the disk failed after
  0.5 seconds. "Silent" means without a warning:

| System | Small run silent | 10 MB with pauses of 0.2 s silent | Record after a silent run |
|--------|------------------|-----------------------------------|---------------------------|
| Debian 12 | 2 of 2 | 1 of 3 | lost |
| Ubuntu 22.04 | 2 of 2 | 3 of 3 | lost |
| AlmaLinux 8 | 2 of 2 | 2 of 3 | complete |
| AlmaLinux 10 | 2 of 2 | 2 of 3 | complete |
| openSUSE Leap 16.1 | 2 of 2 | 3 of 3 | complete |
| Alpine 3.22 and 3.25, Debian 13, Fedora 45, NixOS 26.11, Ubuntu 26.04 | none of 12 | none of 18 | – |

- **Decision** of the requester on 29 December 2026: a known limit for now. The correction is part of
  [spec 005](../005-slow-disks/spec.md) (User Story 3), because it needs the same change as slow disks: a
  sync that does not hold the tool up. The plan records it as an exception.
- **Consequence for C03**: The output now has a pause of 3 seconds after the first 5 MB, which the tool
  cannot miss. A warning is always demanded, as before. On the five systems with silent runs, all 45 runs
  of a trial had a warning, also those with short pauses of 0.2 seconds and with a disk that failed later.
  C04 uses the same command, because it has to show a thread that waits for the disk. C03 no longer finds
  a missing warning by chance. That is up to the scenarios of spec 005.

## Trial

On 27 December 2026, with the release build of commit `28d4499`, on the developer's computer (8 cores),
as the developer and without administrator rights.

### Alpine 3.25 (kernel 7.3, musl, OpenRC)

| Question | Result |
|----------|--------|
| Does the image start and accept the setup (R6, R7)? | Yes. First start with setup 23 seconds, prepared layer 2 MiB |
| How long does a start take? | 12.5 seconds until the first command, of which 2 before the kernel |
| Is the system cut off from the internet? | Yes, while SSH works |
| Basic scenario (C25) | Same output and status as direct, for 1 MiB of input, exit code 7, SIGTERM, signal 34 and a missing command. All records right |
| 100 first runs at once (C07) | 100 complete records in 1.6 seconds |
| Disk stops for 2 seconds (C04) | Not noticeable, record `complete` |
| Disk stops for 15 seconds (C04) | Output and status right, warning after 5 seconds, end 0.9 seconds after the disk was back (R9) |
| Write errors (C03) | Output and status right, one warning: `the disk failed to save data` |
| Power failure (C05) | The three finished records are unchanged. The run in progress left no record. The next run was recorded |
| Does the store disk forget what was not flushed (R8)? | Yes. What was flushed is still there |
| Slow disk (C28) | Runs take longer than spec 001 allows (R9) |
| Eight machines at once, each with C25 | 17.7 seconds in total, 8 of 8 passed |

### AlmaLinux 8 (kernel 4.18, glibc 2.28, systemd, SELinux enforcing, XFS)

The same setup description and the same scenarios worked without changes.

| Question | Result |
|----------|--------|
| First start with setup, prepared layer | 12.5 seconds, 22 MiB |
| How long does a start take? | 7.7 seconds alone, about 15 with 4 machines at once, 26 to 30 with 8 |
| Basic scenario (C25), 100 first runs at once (C07) | As on Alpine. The 100 runs took 3.4 seconds. SELinux refused nothing |
| Disk stops (C04), write errors (C03), power failure (C05) | As on Alpine. After 15 seconds of silence, the tool ended as soon as the disk was back |
| Slow disk with 5 MB/s (C28) | 5.5 and 0.5 seconds, less than on Alpine, whose store disk had ext4 instead of XFS |
| Eight machines at once, each with C25 | 35 seconds in total, 8 of 8 passed, processors 97 % busy |

### What the trial has changed

- **The disk to start from has to be named.** Otherwise the emulator tried the empty store disk first
  and did not start at all.
- **The boot menu waits 10 seconds** for a key. The runner presses Enter.
- **`cloud-init` is switched off after the preparation** (`/etc/cloud/cloud-init.disabled`). At the next
  start, it would otherwise look for its data on the network, which is blocked, and not finish.
- **`tester` needs a password.** SSH refuses an account without one, because it counts as locked.
- **A failed connection must not look like a status.** SSH reports it as 255, which a command can also
  return. In the first attempt, both the direct run and the run with the tool failed in this way, and
  the comparison said "same". The runner therefore sends the status separately.
- **The scenarios have to force a sync.** During a run, the tool only waits for the disk when it creates
  the store or merges the log. With little output, a hanging or failing disk goes unnoticed, and the
  scenario would test nothing. C03 and C04 therefore print 10 MB with pauses, one of them 3 seconds long
  (R17).
- **The state of the threads is read from `/proc/*/task/*/stat`.** `pidof` on AlmaLinux 8 no longer
  lists the tool once its main thread has ended, and its kernel does not name what a thread waits for.
  State `D` of the storage thread was visible on both systems.
- **The images stay compressed.** With unpacked images, eight AlmaLinux machines were done in 31
  instead of 35 seconds (one measurement each). In return, 11 unpacked images of that size would need
  up to 27 GB more (estimated).

### What the finished scenarios have shown

- **Three faults of `logrun`**, all corrected: BusyBox `less` got no keys (C12), with very few open
  files the command did not run at all (C19), and an idle run woke up once a second. See R2, R9 and R3
  in the research of spec 001.
- **How the third was found**: In the first complete run on aarch64, C08 got stuck on AlmaLinux 10. The
  suspicion that only the busy computer was to blame was wrong. Eight emulated machines at once, each
  with all four cases in a different order, needed this long until the kernel ended the program that
  took all memory:

  | Case | Median | Longest | Still going on after 300 seconds |
  |------|--------|---------|----------------------------------|
  | Without the tool | 52 s | 75 s | 0 of 8 |
  | Tool before the correction | 300 s | 300 s | 5 of 8 |
  | Tool after the correction | 118 s | 145 s | 0 of 8 |
  | Without the tool, next to a small program that wakes up once a second | 114 s | 300 s | 3 of 8 |

  With hardware support, there was no difference before the correction either: a median of 3.5 seconds
  with the tool and 3.8 without it, 12 runs each on AlmaLinux 10. Why a run with the tool still takes
  longer than one without it in emulation has not been examined.
- **The driver of virtual consoles sleeps in `tcsetattr`** until the next key if the last line is still
  being shown. C11 got stuck once because of this, without `logrun`. `react.py` now waits a moment
  before it hides the input. Afterwards, 293 of 293 attempts went well, instead of 0 of 3.
- **A test waited for text that was already there.** In the third complete run, C12 failed on Fedora 45
  for the first time: the screens of `vi` differed. Vim shows for one second that a file is read-only,
  and only then goes on. The step waited for a row that had been visible before, so it depended on the
  load of the computer whether the comparison fell into this second. Each step now expects a row that
  was not visible before, the runner checks this, and it compares only when the screen has come to rest.
- **A start of Ubuntu 26.04 sometimes did not finish.** It happened once during development and once in
  the first ten complete runs, where C20 was `not run`. After the first time, systems with systemd 256 or
  newer got a unit from outside (`guest/report_start.service`) that shows on the console what the system
  waits for, so the second time could be explained:
  - Ubuntu starts `multipathd`, which looks for disks with several access paths, already before the
    change to the real system. It is stopped before the change. In the failed start, the process was
    still there 66 seconds later, and 116 jobs waited for it.
  - With a process in its place that ignores the signal to end, the start failed in the same way, with
    exactly the same 116 jobs. After 90 seconds, systemd ended the process, and the system was ready
    after 103 seconds. The limit of the runner is 90 seconds.
  - Why `multipathd` does not end is not known. In a running system, 1,501 ordinary stops and 702 more
    during many device events all went well.
  - **Correction**: The machine gets a setting from outside that keeps this service out of the early
    start. Afterwards it runs as always, and the image stays as the supplier made it. No test system has
    disks that need it earlier. Without it, the start went well even with the process that ignores the
    signal. A longer limit would only have hidden the delay.
- **Two assumptions of the runner about terminals were wrong**, which showed once each on 28 December 2026,
  both without a fault of `logrun`:
  - C12 failed on Debian 12 with `server exited unexpectedly`. The runner had told the server of `tmux` to
    end and opened the next window at once. The new window then sometimes reaches the old server, which
    is still there for a moment. On the developer's computer, 32 of 150 windows failed in this way, and
    none of 150 after waiting for the end of the server. The runner now waits for it.
  - C13 failed on Debian 13 in a direct run, because the prompt was not at the end of the screen, which
    showed `$ ^C`. The kernel first sends the signal and then shows the key, so the shell can be faster if
    the virtual machine loses its processor in between. In 400 attempts on the developer's computer, this
    did not happen. The runner now accepts a prompt followed by `^C` or `^Z`.
- **Other test machines falsified the measurement of C31**, which showed on 29 December 2026 in the seventh
  of ten complete runs. On AlmaLinux 8, the command started 111.6 ms later than without the lookup, and
  110 ms are allowed. The other 76 values of these seven runs were between 99.4 and 105.9 ms.
  - The tool needs about 105 ms on AlmaLinux, Fedora and openSUSE: 100 ms until the time limit, and 5 ms in
    which it waits for the end of a helper that cannot be ended while the disk stands still. 5 ms are left
    for everything else.
  - Eight machines with two processors each share the 8 processors of the computer. In a repetition, the
    computer denied AlmaLinux 8 a processor for 140 ms during the measurement, and single starts took up to
    128 ms. Where nothing was denied, single starts on these systems took 107 to 109 ms.
  - **Correction**: C31 now runs after all other scenarios, on four machines at once instead of eight. The
    speed test of the same limit in `tests/performance.rs` needs a quiet computer as well. The tool and the
    allowed 110 ms are unchanged. All 44 values of four repetitions were between 99.6 and 105.3 ms. The
    scenario notes how long a processor was denied. It still fails with a tool that waits 10 ms longer.
  - On a very busy computer, the command can therefore start more than 10 ms after the time limit. A program
    that is denied the processor cannot prevent that.
- **C28 did not allow for the whole known limit on slow disks** (R9). In the sixth run of the next series of
  complete runs, a run on NixOS was still going after 60 seconds, when the scenario gave up. The other
  426 of these runs, in 13 complete runs, ended after at most 20.1 seconds.
  - On all systems, the nine quick runs before leave 60 to 80 MiB in the write-ahead log. A run merges it
    during a pause in its output, once it has lasted 10 ms for each MiB, here about 0.8 seconds. The runs of
    C28 usually finish printing after 0.3 seconds. This one was probably held up for a moment and got that
    far, so it had to save the whole log at 1 MB/s. This was not seen directly, but a command that pauses on
    purpose shows the same: it took 70.5 seconds, with the same warning.
  - There, the tool did what the known limit says: output and status were right, there was one warning, and
    it ended when the save was finished.
  - The next run with a pause starts the merge again from the beginning, because the tool has ended before
    it could note that the log is merged. On three systems, three such runs in a row all took 30 seconds,
    until the disk was fast again, and had an incomplete record. This goes on until a run lasts long enough
    for the whole merge, or the disk is faster. The known limit does not say so yet.
  - **Correction**: C28 now takes this path every time, with a command that pauses for 2 seconds. After 30
    seconds, the disk gets fast again, and the tool has to end within 10 seconds. C28 now also checks that
    there is no other message than the one about slow storage. The rule for the output is unchanged.
- **C04 counted the time that the computer itself needed.** In the first run of the next series, on
  29 December 2026, the tool on Debian 12 ended 2.3 seconds after the silent disk was back, and 2 seconds
  are allowed. The other ten systems kept the limit, and the computer was quiet.
  - After the silence, the tool cannot end before the save in progress is finished (R9). On Debian 12, that
    takes up to four syncs in a row. Each of them reaches the disk of the computer, which all test systems
    share.
  - In 132 repetitions, also with the command that C04 used before, the end came after at most 0.43 seconds.
    In the same phase of a complete run, a single small sync on the computer's disk took up to 0.8 seconds,
    and 0.004 seconds in the middle. Several of these in a row explain 2.3 seconds. For the failed run
    itself, this cannot be shown any more, because nothing was measured there.
  - With the computer's disk busy on purpose, the end came up to 1.13 seconds late, 1.09 of them for saving.
    The tool itself needed 0.01 to 0.04 seconds in all five attempts.
  - **Correction**: C04 leaves out the time in which the computer was saving data of the test disk, and
    notes it. The limit of 2 seconds for the tool is unchanged. A faulty version that ends 3 seconds late
    is noticed.
- **Ten complete runs gave the same results** (SC-002), on 29 and 30 December 2026: 330 results in each run,
  329 passed and one excluded (C22 on AlmaLinux 8, whose `sqlite3` is too old). No result differed, no
  process was left, and all runs tested the same program file.
  - After the third run, the requester shut down the computer, which cut off the fourth after 7 minutes. It
    does not count. The remaining seven followed after the restart, as the requester decided. A checksum
    showed that the commit, the changes and the program file were the same as before.
  - Five earlier series had stopped after 1 to 8 runs. Twice, other programs had used most of the computer.
    The other failures are those of C31, C28, C03 and C04 above. After each correction, all ten started
    again.
  - In C04, the end came at most 1.3 seconds after the disk was back. The tool itself needed at most 0.05
    seconds of that, and the computer was saving in the rest.
- **The test systems did not survive a new name of the project folder.** The requester renamed it between
  the third and the fourth run. In a trial before the fourth, C01 failed on Ubuntu 22.04 before its machine
  started: 25 images with additional programs contained the full path of the image they are based on.
  - For the remaining runs, the path in these images was corrected by hand. Checksums showed that nothing
    after their header changed.
  - Nix also knows the links that protect the downloads only by their full path. Its next cleaning would
    have deleted all of them.
  - **Correction**, after the ten runs: such an image now contains only the name of the other one, which is
    in the same folder. At the start, the runner registers links again that Nix does not know. A copy of the
    project with one system was renamed to try this. Before the correction, both scenarios failed and Nix
    knew 1 of 13 links. With it, both passed without a new preparation, and Nix knew all 13.
- **100 runs at once are too slow in emulation for the time limits of the tool**, so C07 and C30 do not
  judge these limits there (FR-013). They still check that each run is either complete or reported with one
  of the two time limits as the reason, and that no record is wrong. C30 lacked this rule and failed in its
  first emulated run. To see whether the new version is to blame, both versions got the same small share of
  one processor on the developer's computer, one trial each:

  | Share | Before Git information | With it | With `--no-git` |
  |-------|------------------------|---------|-----------------|
  | 10% and more | 100 complete | 100 | 100 |
  | 5% | 88 | 85 | 100 |
  | 3% | 64 | 58 | 58 |
  | 2% | 52 | 30 | 35 |
  | 1.5% | 69 | 14 | 83 |

  - Below 10%, both versions reach the time limits, and the numbers vary a lot. With so little processor
    time, the 100 calls of Git cost records as well.
  - In the emulated systems, 81 and 79 of 100 runs reached a time limit in C07, which does not use Git, and
    83 in C30 on both. So the lookup is not what matters there.
  - In all groups, every run was complete or reported. After 60 seconds of waiting for a single lock, the
    message names no time. The version before does the same.
  - Up to 7 of 100 runs had a complete record **and** a warning that it is incomplete, in both versions:
    the last save succeeded just as the tool gave up. All 1,636 complete records of this comparison were
    right, also the 19 with a warning, so only the warning is too cautious. The rule of C07 counted such
    a run twice, which is corrected.

### Settings that worked

The prototype was only a trial and is not part of the project. The runner takes over these settings:

| Part | Setting |
|------|---------|
| Machine | `-machine q35,accel=kvm -cpu host -smp 2 -m 1536 -display none -no-reboot`, `virtio-rng-pci` |
| System disk | Layer from `qemu-img create -f qcow2 -b IMAGE -F qcow2`, `virtio-blk-pci` with `serial=system,bootindex=1` |
| Store disk | `file=nbd+unix:///?socket=…,format=raw,cache=writeback,werror=report,rerror=report`, `virtio-blk-pci` with `serial=store`. In the system, `/sys/block/vd*/serial` tells which one it is |
| Network | `-netdev user,restrict=on,hostfwd=tcp:127.0.0.1:PORT-:22`, `virtio-net-pci` |
| Firmware `uefi` | `edk2-x86_64-code.fd` read-only and a copy of `edk2-i386-vars.fd`, both as `if=pflash` |
| nbdkit | `-f --exit-with-parent -U SOCKET --filter=pause --filter=error --filter=cache file DISK pause-control=SOCKET error=EIO error-pwrite-rate=100% error-zero-rate=100% error-trim-rate=100% error-file=FILE cache=writeback`, with `TMPDIR` in the folder of the machine |
| Pause, resume | Send `p` or `r` to the control socket. The answer is the same letter as a capital |
| Slow disk | Command `block_set_io_throttle` of the control channel with `bps_wr`, all other limits 0 |
| Boot menu | Key `ret` by `send-key` every 0.2 seconds until the system answers. One press can stop the countdown without choosing anything |
| Setup disk | ISO file with the label `cidata`, made by `xorriso -as mkisofs -J -r` from `user-data` and `meta-data`, only at the first start |
| Accounts | `disable_root: false`, the public key for each account, `lock_passwd: false` and a random `plain_text_passwd` |
| Status of a command | The command is sent as `(COMMAND); s=$?; printf '\nstatus %s\n' $s >&2`. Without the last line, the connection has failed |
| Copying the tool | `cat` over SSH, `chmod 755`, and `restorecon` if the system has it |
| Output that forces a sync | 10 times 1 MB with pauses of 0.3 seconds. The disk trouble starts after 0.8 seconds |
| Store at its limit | `LOGRUN_STORE_SIZE_MIB_MAX=84 LOGRUN_HEAD_SIZE_MIB_MAX=8 LOGRUN_TAIL_SIZE_MIB_MAX=1` and 9 runs with 8 MB each, then `sync` before the disk becomes slow |

## Sources

- [nbdkit pause filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-pause-filter.1.en.html),
  [error filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-error-filter.1.en.html),
  [cache filter](https://manpages.debian.org/trixie/nbdkit/nbdkit-cache-filter.1.en.html)
- [QEMU: options of the emulator](https://www.qemu.org/docs/master/system/invocation.html)
- [nix-vm-test](https://github.com/numtide/nix-vm-test)
- Maintenance dates of the distributions: [endoflife.date](https://endoflife.date)
