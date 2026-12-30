# Research: Tests and Releases on GitHub

All measurements were made on 30 December 2026 on the requester's computer (x86_64, 8 processors, Ubuntu
24.04). "With 4 processors" means that a run was limited to 4 of the 8, as on GitHub's machines, while
another one used the other 4. Nothing has been tried on GitHub itself yet, because the project is not
there. What only GitHub can show is collected in R10.

## R1: Two workflows, and all commands in scripts of the project

**Decision**: `.github/workflows/check.yml` tests every change. `.github/workflows/release.yml` does
everything that a release needs, and publishes only if it was started by a version tag. Without a tag, it
runs weekly and on request, as a complete rehearsal. Both only set up machines and call scripts of the
project: `tests/check`, `tests/system/run`, `release/build`, `release/verify` and `release/publish`.

**Rationale**:

- FR-005 demands the same commands on GitHub and on a developer's computer. If the workflows contain no
  commands of their own, the two cannot drift apart.
- The weekly run of the system tests (FR-008) also shows whether a release would work. A fault in the
  release procedure is then found before a tag exists, not with the first tag after months.
- The publishing step is the only difference between a rehearsal and a release, so it is small.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| A third workflow for the system tests | It would have to build the files as well, or get them from the release workflow. Two ways to the same tests |
| A ready-made release tool such as `cargo-dist` or `release-plz` | They build and publish, but know nothing of tests that need exactly the published files. They would be further programs of others with the right to publish |
| Commands in the workflow files | Could only be tried by sending them to GitHub |

## R2: One machine for each test system

**Decision**: Each of the 13 test systems gets a machine of its own. 11 run on x86_64 with hardware
support. The two ARM systems are emulated on x86_64 machines (R3).

**Rationale**: Measured with 4 processors, for one system each, with all 31 scenarios:

| System | Time | Result |
|--------|------|--------|
| Ubuntu 26.04 | 6 min 13 s | 31 of 31 passed |
| NixOS 26.11 | 6 min 28 s | 31 of 31 passed |

- Installing Nix, fetching 1.5 GB of programs and one image of up to 1.8 GB, and preparing it come on
  top. This gives 15 to 20 minutes (estimated).
- The free plan allows 20 jobs at the same time, so all 13 can run at once.
- A failed system can be repeated alone, and its name is in the list of results.

**Disk space**: GitHub promises 14 GB. The check of `tests/system/run` wants 8 GB for running machines,
which is meant for 8 of them. With 4 processors, there are 4. If the amount depends on their number,
NixOS as the largest system needs about 11 instead of 15 GB.

**Images are not stored between runs.** The storage that GitHub offers is limited to 10 GB and is emptied
after some days without use, so a release could not rely on it. An image that its supplier has deleted
therefore stops the run with its name, and the entry in `systems.json` has to be updated, as today.

## R3: ARM

**Decision**: The tests without virtual machines and all measurements run on GitHub's ARM machines
(`ubuntu-24.04-arm`). The system tests for ARM run in emulation on x86_64 machines, the way they do
today. Before that, each run asks the ARM machine whether it offers hardware support. If it does, the
system tests for ARM run there instead, as FR-007 demands.

**Rationale**:

- GitHub says nothing about virtual machines on its ARM machines. A request for them was closed as "not
  planned". A contributor wrote in August 2026 that the ARM machines have no such device. Another report
  says that it is there on Ubuntu 24.04, and a third one contradicts this.
- The emulated run took 61 minutes for both systems with 4 machines at a time. With one system on each
  GitHub machine and 2 machines at a time, it takes about as long, 75 to 100 minutes (estimated).
- `tests/system/run` already supports both ways, but the one with hardware support has never been tried
  on ARM. The weekly rehearsal would try it first.

**Alternatives considered**: Emulation on the ARM machine itself. The runner does not support it, and the
emulator would still have to imitate the processor, so it would not test more.

## R4: Published files are built once, with fixed tools

**Decision**: `release/build` builds all four files on one x86_64 machine, with the compiler `clang` and
musl's headers from Nix for both platforms. This is how `tests/system/run --arch aarch64` builds today.
All further jobs get these files and never build their own for a release.

**Tried**: The four files were built twice in folders with different names and lengths:

| File | Size | Same in both folders | Paths of the computer |
|------|------|----------------------|-----------------------|
| x86_64 | 2.87 MB | Yes | None |
| x86_64, debug build | 12.9 MB | Yes | None |
| aarch64 | 2.92 MB | Yes | None |
| aarch64, debug build | 13.5 MB | Yes | None |

A release build takes 40 seconds and a debug build 8, for each platform.

**Rationale**:

- The same commit gives the same bytes. Everybody can build a release again and compare the checksums.
  That is a stronger proof than any signature, and it costs nothing.
- The compiler does not depend on the day on which GitHub updates its machines.
- Without the new setting `trim-paths` of Rust 1.101, a debug build contains hundreds of paths of the
  computer that built it. FR-021 forbids that.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| Building on a machine of each platform with `musl-gcc` from Ubuntu | The compiler changes with every update of the package, and the files with it |
| Building in a container with Alpine | Packages of Alpine cannot be fixed to a version for long, because old ones are deleted |

## R5: The published files go through the whole test suite

**Decision**: If `LOGRUN_TEST_PROGRAM` is set while the tests are built, they test this file instead of
the one that Cargo has built. In a release, the suite runs with the program and the debug build on x86_64
with glibc, on x86_64 with Alpine, and on ARM. The performance tests run with the published program on
both platforms.

**Rationale**: The constitution demands all tests on each platform. FR-009 demands the published files
only for the system tests, but it would be odd to test a similar file elsewhere. The tests with simulated
faults need a special build and still use their own.

**Tried** on x86_64 with a finished program and a finished debug build: 249 tests each, in about 20
seconds. The debug build passed all. With the program, one failed:
`endless_background_output_is_cut_off`. The cause is the test. It records whatever `yes` prints in 100
ms, and the optimized program is so fast that this was more than the limit of 64 MiB. The recording is
then marked as cut, which is correct. The test has to allow for it.

## R6: What a debug build shows

**Decision**: A new build profile `debug-build` is the usual one for development, without paths of the
computer. In builds with additional checks, the tool prints the list of called functions after the
message about a fault in itself.

**Rationale**: At present both builds print the same line with file and line number, but no function. The
standard library can add the functions. Tried with a deliberate fault:

```text
logrun: internal error: a deliberate fault (src/run.rs:74)
   …
   8: logrun::run::main
             at ./src/run.rs:74:5
```

The list needs memory after the start, which is allowed while the tool stops because of a fault. It goes
through a buffer of fixed size and is cut at its end, with the time limit that applies to all messages.
The program itself stays as it is, with a single line.

**Alternatives considered**: A setting that shows the list in the program as well. It has no information
about lines, so the list would be of little use.

## R7: How users check a file

**Decision**: Two ways, both in the README:

1. `sha256sum --check` with the file `SHA256SUMS` of the release. Every Linux system has this.
2. `gh attestation verify` with a proof file that is part of the release. It shows that the file was made
   by this project's release workflow from the version tag.

**Tried** with a public file of another project and its proof:

| Case | Result |
|------|--------|
| Unchanged file, with the proof file, without a login | Accepted |
| One byte added | Rejected |
| Other project given | Rejected |
| Other tag given | Rejected, and the message names both |
| Without the proof file and without a login | `gh` demands a login |
| `gh` 2.45 from Ubuntu 24.04 | Does not know the command. The README has to name the oldest version that does |

**Rationale**: Checksums find damaged files, but whoever could replace a file could also replace the
checksum. The proof closes this gap. It is a file of the release, so nobody needs an account for it.

**Alternatives considered**: Signing with a key of the requester. The key would have to be a secret on
GitHub, or a release would need the requester's computer.

## R8: Nothing, or everything, and nothing twice

**Decision**: Three protections that do not depend on each other:

- **Order**: The publishing job waits for all others. It creates a hidden draft, adds all files, compares
  their checksums with those in the test results, and only then makes it visible.
- **Setting of the project**: "Enable release immutability". From then on, GitHub refuses to change files
  or the tag of a published release. The description can still be edited, which is needed to mark a
  faulty version.
- **Rights**: The publishing job uses the environment `release`, which GitHub only offers to runs for
  tags `v*`. All other jobs may only read. Pull requests from outside get a token that can only read, and
  no secrets.

If the job is interrupted, the draft stays hidden. The next attempt for the same tag deletes the draft
and starts again. If the release has been published already, it stops with an error.

**Before anything is built**, `release/verify` compares the tag with the version in `Cargo.toml`, in the
README and in `CHANGELOG.md`, and checks that the release does not exist yet.

## R9: Fixed versions of everything

**Decision**:

| Component | How it is fixed |
|-----------|-----------------|
| Rust, dependencies | `rust-toolchain.toml` and `Cargo.lock`, as before |
| Compiler, emulator, all programs of the system tests | `tests/system/nixpkgs.nix`, as before |
| Nix itself | Address with version, and checksum of the installation script, which contains the checksums of the rest |
| Building blocks of workflows | Full commit identifier. Only four, all from GitHub itself: `checkout`, `upload-artifact`, `download-artifact`, `attest` |
| Alpine container | Checksum of the image |
| **Software on GitHub's machines, and packages of Ubuntu and Alpine for tests** (`htop`, `vim`, `git` …) | **Not fixed** |

**The last line** is as FR-023 allows it since 30 December 2026. GitHub renews its machines about weekly, and
nobody can choose an older one. Both distributions sign their packages, but remove old versions. None of
this gets into a published file. The versions are in the results of each run.

**Checks**: `actionlint` and `zizmor`, both from Nix, look for mistakes and unsafe settings in the
workflows. `tests/style.rs` makes sure that every building block has a full commit identifier, and every
job a time limit.

## R10: What only GitHub can show

**Decision**: The requester connects the project to GitHub and pushes. This feature ends with files and
instructions that were tested on a computer. The first run on GitHub is a rehearsal: `release.yml`,
started by hand and without a tag. It does everything except publishing, and answers these questions:

| Question | If the answer is no |
|----------|---------------------|
| Can x86_64 machines start virtual machines with hardware support, after the setting that GitHub names for Android? | No complete system tests on GitHub, so no releases either (FR-008). The requester would have to decide |
| Is there enough disk space for NixOS and for the emulated systems? | Delete preinstalled software that is not needed |
| Do ARM machines have hardware support? | Emulation (R3) |
| Do the scenarios work with GitHub's network? | Adapt the scenarios affected |
| Do measurements vary too much on shared machines? | The requester decides, with the measured values. A target is not relaxed silently |

The last one is the greatest uncertainty after the first. The targets are far away for most values, but
"at most 25% longer for 1 GB of output" compares two values that vary.

**Consequences**:

- The first runs may fail for reasons that nobody can see on a computer. Corrections are then normal
  commits.
- No tag may be pushed before a rehearsal has passed. GitHub never releases a used tag of a published
  release again.
- Neither workflows nor scripts contain the name of an account. On GitHub, they take it from the run. So
  the requester can also try them in another project first.
- Only the README needs the address of the project. It contains `OWNER` until the requester enters their
  account. On GitHub, `release/verify` compares it with the actual project, so it cannot be forgotten.

**As much as possible is tested before**: The self-tests let the scripts work with a pretended GitHub,
which answers as the real one does, also with errors and interruptions. `actionlint` and `zizmor` check
the workflows.

## R11: The address in the commits

**Decision**: A script, `prepare_history`, gets the new address and creates a copy of the project in a
new folder. There, `develop` and `master` contain the new address as author and committer. One more
commit replaces the five identifiers that files mention. The requester runs the script, checks the copy,
and connects it to GitHub. The present folder is never changed.

**Tried** with an invented address, for all commits of both branches: the file trees, names, dates and
messages are the same as before. Only the address differs. It takes less than a second.

**Checked**: All commits have the same address as author and committer. It appears in no file, in no
earlier state of a file, and in no commit message.

**Rationale**:

- Nobody but the requester has to know the new address.
- A copy cannot destroy anything. It is made so that it does not contain the old commits any more.
- Replacing the identifiers in old states of files as well would make it impossible to prove that nothing
  else has changed.

**Whoever pushes the present folder instead of the copy publishes the private address.** The instructions
begin with this. The project cannot prevent it: a check would have to contain the address, which would
publish it. GitHub's account setting "Block command line pushes that expose my email" does.

**Afterwards**, the script enters the new address into the Git settings of the copy, for later commits.

## R12: Licence and files of a release

**Decision**: `LICENSE-MIT` and `LICENSE-APACHE` in the project, and `license = "MIT OR Apache-2.0"` in
`Cargo.toml`. Each file for download is a `.tar.gz` with one folder, which contains the program, both
licences, `THIRD-PARTY-LICENSES.md` and the README.

**Rationale**: `tar` and `gzip` are on all supported systems. With fixed order, owner and time, the
packed files are the same in every build as well. `xz` would save 1 MB on a debug build, but is missing
on small systems.

**`CHANGELOG.md`** takes over the section "Changes" of the README. Each version has a section, with a
part "Stores" about earlier and later versions (FR-018).

## R13: The default branch

**Recommendation**: `develop` as the default branch on GitHub. The requester chooses it there.

**Rationale**: GitHub starts weekly runs only for the default branch, and that is where changes arrive.
Visitors then see the README of the next version, so its section "Install" names the version it is about.

GitHub switches weekly runs off after 60 days without any activity in the project. Nothing has changed by
then, but they have to be switched on again later. The instructions for maintainers say so.

## Sources

- GitHub: [machines](https://docs.github.com/en/actions/reference/runners/github-hosted-runners),
  [limits](https://docs.github.com/en/actions/reference/limits),
  [events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows),
  [immutable
  releases](https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/immutable-releases),
  [proof of
  origin](https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations/using-artifact-attestations-to-establish-provenance-for-builds),
  [hardware support for
  Android](https://github.blog/changelog/2024-04-02-github-actions-hardware-accelerated-android-virtualization-now-available/)
- ARM and virtual machines: [request](https://github.com/actions/runner-images/issues/14062),
  [other report](https://github.com/actions/runner-images/issues/14549)
- `gh`: [checking a proof](https://cli.github.com/manual/gh_attestation_verify)
- Rust: [`trim-paths`](https://rust-lang.github.io/rfcs/3127-trim-paths.html), tried with Rust 1.101.0
