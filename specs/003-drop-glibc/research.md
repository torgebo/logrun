# Research: Linux Support Without glibc

**Date**: 2026-12-27 | **Plan**: [plan.md](./plan.md)

Everything below was tried on the development machine (Linux 7.0, 8 cores, Ubuntu 24.04) and in
containers with Debian 13 and Alpine 3.25. The fixes were first prototyped in a copy of the source
code. What the implementation has added or corrected is marked as such, and its results are under
[Implementation](#implementation).
Requirements of [spec 001](../001-command-capture/spec.md) are written as 001/FR-004.

## Results

| Question | Result |
|----------|--------|
| Does SQLite work without glibc? | Yes, unchanged. Same version (3.55.0), and all 50 other compile options are the same. Only the compiler version differs. |
| Does the unchanged tool follow spec 001 under musl? | Not fully: see R4, R5 and R6. |
| Do all tests pass with the prototype? | Yes: 147 of 147 (146 existing, 1 new), on Ubuntu and on Alpine, in one run each. |
| Where does one release file run? | Alpine 3.25, Debian 12 and 13, AlmaLinux 8 and 10, and a system that contains nothing but the tool. |
| Size | 2.9 to 3.1 MB, depending on the C compiler (limit: 4 MB) |
| Speed | All targets met. Storing 64 MiB takes about 25 to 35 ms longer (R9). |
| aarch64 | Builds on x86_64. Output, exit code and the signals 11 and 15 were right in an emulator (R10). |

## Decisions

### R1. Rust's own musl target, linked statically

- **Decision**: Build for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. Rust links
  these programs statically, together with the musl 1.2.5 that it brings along. This is also the case
  on Alpine, whose own musl is not used.
- **Rationale**: One file per architecture with no needs beyond the kernel (FR-001, FR-002). No new
  dependency: `rustup` installs the target.
- **Alternatives**:
  - Building against an old glibc: does not run on Alpine.
  - A static glibc: supported only in part by glibc itself, and still reliance on glibc.
  - Linking musl dynamically: needs musl on the system, which most do not have.
  - `zig cc` or `cargo-zigbuild`: also works, but adds a second toolchain. A first try needed
    a wrapper script and extra options.

### R2. The target is the project's default

- **Decision**: `.cargo/config.toml` sets `build.target` to `x86_64-unknown-linux-musl`, and
  `rust-toolchain.toml` lists both targets. On an ARM computer, the developer sets
  `CARGO_BUILD_TARGET=aarch64-unknown-linux-musl` once.
- **Rationale**: Plain `cargo build`, `cargo test` and `cargo install --path .` then use the released
  variant (FR-011). All three were tried, `cargo install` also from another folder. `rustup` installed
  the listed targets without being asked.
- **Alternatives**: A script or `make` around `cargo`: a developer who uses plain `cargo test` would
  test the wrong program. Cargo has no setting for "the musl target of this computer".
- **Consequence**: Results are in `target/x86_64-unknown-linux-musl/`. A program in `target/release/`
  is left over from before and needs glibc.

### R3. C compiler for SQLite

- **Decision**: `musl-gcc` on glibc systems (package `musl-tools` on Debian and Ubuntu), the normal
  `gcc` on Alpine. No configuration is needed, because the build finds both by itself.
- **What happens without it** (FR-014), tried on Debian 13:
  - Compiler missing: the build stops with `failed to find tool "x86_64-linux-musl-gcc"`.
  - Wrong compiler forced with `CC=gcc`: linking fails, because glibc's functions are missing.
- **Alternatives**: `clang` needs the musl headers from somewhere too. It is used only for R10.

### R4. Signals that the C library reserves

- **Finding**: C libraries keep some signals for themselves and refuse to work with them: glibc 32 and
  33, musl 32 to 34. This has two effects, both against spec 001:
  1. If a command is killed by such a signal, the tool stops with SIGABRT instead of ending the same
     way (001/FR-004). **This already happens with glibc**, for 32 and 33. With musl it would also
     affect 34, which programs built with glibc can use as `SIGRTMIN`.
  2. If the caller has blocked such a signal, the command no longer finds it blocked. musl also
     unblocks 33 and 34 as soon as a program installs its first signal handler.
- **Decision**: Read and change the signal mask, and reset the action before ending by a signal, with
  direct system calls in `platform/linux.rs`. Read the original mask before the first handler is
  installed. The mask is a `u64` with one bit per signal.
- **Checked**: For all 56 signals that end a program, outcome and record are the same as in a direct
  run. A mask that blocks 32, 33, 34 and 40 arrives unchanged.
- **For the test**: Send the signals from outside to a program such as `sleep`. Some programs treat
  signals in their own way: `perl` ignores signal 8, and not every shell accepts every number.
- **Alternatives**: Treating 32 to 34 as "cannot be passed on" would be a new known limit for
  something that can be fixed in a few lines.
- **Added during implementation**: In a program built for glibc, 32 and 33 still do not work, because
  glibc's own `raise` and `posix_spawn` refuse them. This variant is no longer released, so the two new
  tests simply fail there.
- **Crash dumps in the test**: Where a program collects the dumps, as on Ubuntu, `ulimit -c 0` has no
  effect, and each crash of the command takes about two seconds. A limit of exactly one byte, set with
  `prlimit`, prevents the dump.

### R5. Names of signals and texts of errors

- **Decision for names**: Keep the table in `platform/linux.rs`, which does not depend on the C
  library. The test compares with the kernel's fixed numbers 34 and 64 instead of the C library's
  `SIGRTMIN` and `SIGRTMAX`.
- **Decision for errors**: Use the text of the C library. If it is the same as the text for 4095, a
  number that never occurs, the system does not know the error, and the tool writes
  `system error <number>`.
- **Rationale**: musl calls every unknown error `No error information` and reports success, so the
  number was lost (FR-008). The comparison works with any C library, including that of macOS.
- **Visible change**: Some texts differ from glibc's, for example `I/O error` instead of `Input/output
  error`. They appear in messages and in `start_error`.
- **Alternatives**: An own table of all texts would keep the old wording, but it is about 130 lines to
  maintain for no practical gain.

### R6. Diagnostics of failed assertions

- **Finding**: Found while looking into R4. If an assertion with values in its message fails after
  startup, the user sees `memory was allocated after startup` instead of the actual reason. Rust
  formats the message before the tool's hook runs and allocates memory for that. This happens with
  glibc too.
- **Decision**: The allocator lets a thread that is already panicking allocate. The constitution asks
  for known defects to be fixed in the change that finds them.
- **Checked**: Afterwards, such an assertion showed its own reason and place in the code, but on three
  lines. The contract of spec 001 promises one line per message, so the hook also has to replace the
  line feeds.

### R7. Tests that expect particular programs

Four tests failed on Alpine because of the programs there. None of the changes checks less than before.

| Test | Reason | Change |
|------|--------|--------|
| `commands_may_start_with_a_dash` | `echo` belongs to a program that stands for many commands and does not know the name `-echo` | A small script named `-echo` |
| `a_crash_is_passed_on_without_a_second_dump` | The same for a copy of `sh` that is called `shell` | The copy is called `sh` |
| `full_screen_programs_react_to_single_keys` | `vi` has no option `-u` | Start `vi` without it. The test's home folder contains no settings anyway. |
| `every_failure_is_harmless_and_reported` | `sh` is in only one folder, so an injected failure hides it | A `PATH` with exactly two folders that contain `sh`, on every system |

The last one also had a gap: it stops after four calls without an effect, and every folder in `PATH`
without `sh` counted as one. On Ubuntu it therefore never reached the later `control` calls. With the
fixed `PATH` it does, and meets a case that the [contract](../001-command-capture/contracts/cli.md)
describes: if output cannot be captured, the warning comes before the command's output. The test has
to accept that. A new test covers a `PATH` with a single folder: the command is then not found, as in a
direct run.

### R8. Tests that depend on the speed of the disk

- **Finding**: Two tests failed once each under musl. Delaying the tool's disk calls on purpose
  (`strace` with `delay_exit`) produces the same failures **with glibc and with musl**:
  - `arrival_order_covers_both_streams`: each of the first syncs takes 120 ms or more, so creating the
    store takes longer than the pauses in the test. Output waits meanwhile, and its order across the two
    streams is lost. Spec 001 promises that order only approximately, and the first run's wait is a
    documented limit.
  - `a_failed_sync_during_the_run_does_not_stop_it`: each write takes 0.5 ms or more, so the log is not
    merged within the test's pause of 0.5 seconds.
- **Decision**: The tests are at fault, not the tool. The first one creates the store beforehand and
  keeps it in memory, as other tests already do. The second one waits until the store shows the failure
  and only then lets the command go on. This version passed 24 of 24 times with 8 copies at once.
- **Added during implementation**: The performance test `the_store_keeps_to_its_limit` failed once on
  Ubuntu, with a store of 1,094 MiB instead of 1,024 MiB. The disk was slow at that moment: two earlier
  runs had been held up for 0.6 and 3.6 seconds. Two rules of spec 001 meet here. A run may wait at
  most 5 seconds for storage (001/FR-022), and the store must keep to its limit (001/SC-009). If
  merging a large log takes longer, the tool ends on time and leaves cleaning up to the next run.

  | Time a run may wait | Previous version (glibc) | New version (musl) |
  |---------------------|--------------------------|--------------------|
  | 200 ms, as if the disk were slow | up to 1,556 MiB, 895 MiB after one more run | up to 1,384 MiB, 895 MiB after one more run |
  | 60 seconds | at most 1,020 MiB | at most 1,020 MiB |

  Both versions behave the same, so this has nothing to do with musl. The order of the two rules is
  right: the command matters more than the size of the store. But the behaviour was not documented. It
  is now a known limit in the README and in the contract, and the test gives the runs enough time.

- **Added during implementation**: In the first series of complete runs, two more tests failed once
  each. The stores that they left behind show why:
  - `a_full_queue_is_given_up_after_the_limit`, on Ubuntu: creating the store took 1.5 seconds, but
    the test allows the tool only 0.5 seconds for storage. The tool gave up as intended, and the test
    found no store.
  - `waiting_for_background_output_has_a_limit`, on Alpine: a run ended after 508 ms, and the test
    expects less than 400 ms. The run had waited for the disk, not for the background process: that
    one holds no file of the store, and 3,234 runs with the store in memory ended at most 13 ms after
    the limit. On the disk, the same runs needed up to 329 ms more.

  To find all such tests at once, the functional tests ran with every sync delayed by 300 ms
  (`strace` with `delay_enter`). Twelve tests have a fixed time in which something has to happen on
  the disk. They now keep their store in memory. The other tests stay on the disk. Three of them fail
  under `strace` for reasons that have nothing to do with the tool: it changes how processes are
  suspended (two tests), and it also delays a sync that `less` itself makes when it ends, which takes
  no time on a real terminal. If only the tool's own syncs are slow, no keys are lost (8 of 8 runs).

### R9. Speed and memory

- **Finding**: For each stored piece of 64 KiB, SQLite requests and frees one large block. musl returns
  it to the system each time, glibc keeps it. That means about 1,050 more pairs of system calls and
  17,500 more page faults for 64 MiB.

  | Case | glibc | musl | Limit |
  |------|-------|------|-------|
  | 64 MiB into a store in memory (median of 20) | 47 ms | 71 ms | |
  | 64 MiB into a full store (median of 32) | 80 ms | 111 ms | |
  | Eight runs of 200 MB at once (median of 5) | 1.7 s | 2.0 s | |
  | 1 GB to a file, longer than without the tool | 95 ms | 86 ms | 150 ms |
  | 1 GB to a program, longer than without the tool | 114 ms | 104 ms | 150 ms |
  | Short command, longer than without the tool | 1.5 ms | 1.4 ms | 25 ms |
  | Memory for 10 GB of output | 16.2 MiB | 14.4 MiB | 64 MiB |

  These figures are from the prototype. The table under [Implementation](#implementation) has those of
  the finished program.

- **Decision**: Accept it. The extra time depends on what is stored, not on what the command prints: by
  default at most 65 MiB per stream. All targets of spec 001 are met.
- **Alternatives**: Another allocator is a new dependency. A fixed memory area for SQLite
  (`SQLITE_CONFIG_HEAP`) needs a different build of SQLite, which FR-003 rules out for this feature. It
  is the first thing to try if the speed ever matters.

### R10. Checking the aarch64 build on x86_64

- **Decision**: In the Alpine container, `clang` with the musl headers for aarch64, and the linker that
  comes with Rust. The result is started in the emulator `qemu-aarch64`.
- **What this shows**: The program builds, starts, forwards, records and ends by the signals 11 and 15.
  The direct system calls from R4 work there as well.
- **What it does not show**: Signal 34, because the emulator gives such signals other numbers. The test
  suite and the speed also need a real ARM computer, before the first release for it.

### R11. Tests on Alpine

- **Decision**: `tests/alpine/Containerfile` describes a system with the pinned Rust and all programs
  that the tests need. Developers use it with `podman` or `docker`.
- **Rules that the first attempts have shown**. Breaking them makes tests fail for reasons that have
  nothing to do with the tool:
  - Run as a normal user, because some tests rely on missing permissions.
  - Do not use the option `--init` of `podman`. It blocks SIGTSTP, so Ctrl-Z has no effect.
  - Do not start the tests as process 1. A shell in front of them is enough.
  - Give `/dev/shm` 4 GiB. By default it has only 64 MiB, and some tests keep their store there.
- **Added during implementation**: A failed test keeps its folder, whose name contained only the ID of
  the process. In a container, these numbers repeat, so the next run failed with "File exists". The
  name now also contains the time.
- **Alternatives**: A complete virtual machine for each system is the subject of
  [spec 002](../002-linux-system-tests/spec.md). A container uses the kernel of the computer, which is
  enough here, because only the C library and the programs differ.

### R12. Programs that a test needs but does not find

- **Finding**: Today such a test prints `NOT TESTED` and passes. `cargo test` hides the output of tests
  that pass, so nobody sees it.
- **Decision**: The test fails with `not run: the program 'man' is not installed`. The test of
  full-screen programs is split into one test per program, so that a missing one does not hide the
  others.
- **Alternatives**: Rust's test harness cannot mark a test as skipped while it runs. A harness of our
  own would be more code than the problem is worth.

### R13. Checking that the program needs no library

- **Decision**: A test reads the header of the program file. It fails if the file names a loader
  (`PT_INTERP`) or a needed library (`DT_NEEDED`). It runs with every `cargo test`, and once with
  `--release` before a release.
- **Rationale**: Independent of tools such as `ldd`, which behave differently on each system.

### R14. Licence texts

- **Decision**: A file `THIRD-PARTY-LICENSES.md` lists each component of the program file with its
  version and licence text: musl, Rust's standard library and the packages in it, `libc`,
  `libsqlite3-sys` and SQLite. The README says to pass it on together with the program.
- **Source**: Each component's own licence file, in exactly the version that is in the program. The
  versions of the packages in Rust's standard library are in `library/Cargo.lock` of the release.
  SQLite is in the public domain.
- **Corrected during implementation**: `share/doc/rust/COPYRIGHT-library.html`, which comes with Rust,
  is not enough. It mentions musl but does not contain its licence, it leaves out `addr2line`, and it
  names another version of `object`. LLVM's `libunwind` and the licence of the Unicode tables had been
  forgotten here.
- **Alternatives**: An option such as `--licenses` would change the command line of spec 001.

## Correction to the specification

The check during the specification phase named musl 1.2.6, the version of Alpine. The program actually
contains musl 1.2.5 from Rust (R1). The results are not affected, because it was the same program.

## Implementation

Results of the checks in [quickstart.md](./quickstart.md) with the finished program, on Ubuntu 24.04 and
in a container with Alpine 3.25.

| Check | Result |
|-------|--------|
| Program file | 2,909,080 bytes, needs no libraries, does not contain `fault_injection` |
| Other systems (check 2) | The same file works on Alpine 3.25, Debian 12 and 13, AlmaLinux 8.10 and 10.3, and in an empty container |
| Faults put in on purpose (T021) | Each of four faults was noticed on both systems: wrong exit code, one changed byte, SIGTERM not passed on, a cut record shown as complete |
| Signals (check 4) | Status 162, `killed`, `34`, `SIGRTMIN`. All 56 signals that end a program have the same number and name as before. For 32 and 33, the previous version crashed |
| Previous and new version together (check 5) | 100 pairs and one long run: 202 of 202 records complete, the store passes the integrity check |
| aarch64 (check 7) | Statically linked. Output, status and record are right under emulation |
| Complete runs (T035) | 10 of 10 on each system, without a failure: 164 functional tests (146 existing, 18 new), 2 checks of the release file and 7 performance tests. An earlier series had two failures, see R8 |
| Fresh systems (T030) | The section "Install" of the README is enough on Debian 13 and Alpine 3.25. On Alpine, the step `rustup-init` was missing at first. Each result also runs on the other system. Without `musl-tools`, or with the wrong compiler, the build stops with an error and creates no program |

The performance tests of the ten runs measured the following. Each cell gives the smallest and the
largest result.

| Target of spec 001 | Ubuntu | Alpine | Limit |
|--------------------|--------|--------|-------|
| SC-002: 100 runs at once, all recorded (20 rounds per run) | yes | yes | |
| SC-003: longest time until output appears | 0.20 to 0.30 ms | 0.20 to 0.31 ms | 50 ms |
| SC-004: short command, longer than without the tool | 1.4 ms | 1.0 to 1.1 ms | 25 ms |
| SC-004: 1 GB to a file, longer than without the tool | 86 to 125 ms | 52 to 162 ms shorter | 150 ms or 25% |
| SC-004: 1 GB to a program, longer than without the tool | 110 to 138 ms | 33 to 59 ms | 150 ms or 25% |
| SC-005: memory for 10 GB of output | 14.2 MiB | 14.4 MiB | 64 MiB |
| SC-005: the same with a last part of 16 MiB | 29.2 MiB | 29.4 MiB | 64 MiB |
| SC-009: largest store with a limit of 1,024 MiB | 1,021 MiB | 1,021 MiB | 1,024 MiB |

For SC-009, the test lets each run wait for the disk for up to 60 seconds. With the default of 5
seconds, the store can be larger for a while on a slow disk (R8).

### Success criteria

| Criterion | Met | Evidence |
|-----------|-----|----------|
| SC-001 | Yes | Check 2 |
| SC-002 | Yes | T035. No test was left out. Some were changed, as FR-012 allows (R7, R8) |
| SC-003 | Yes, with the exception on slow disks | Table above |
| SC-004 | Yes | Check 5 |
| SC-005 | Yes | Check 4 and a unit test of the names |
| SC-006 | Yes | T030 |
| SC-007 | Yes | 2.9 MB |

Still open: the complete tests on a real ARM computer, before the first release for aarch64.
