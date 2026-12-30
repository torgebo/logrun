# Contract: Releases

## Workflow `release.yml`

| Start | Publishes |
|-------|-----------|
| A tag `v*` | Yes |
| Every Sunday at 02:00 UTC, if something has changed since the last successful run | No |
| By a maintainer, for any branch | No |
| By a maintainer, for a tag whose release does not exist yet | Yes, as a second attempt |

| Job | Machine | Command | Waits for | Time limit |
|-----|---------|---------|-----------|------------|
| `verify` | x86_64 | `release/verify [TAG]`, in weekly runs `release/changed` before it | — | 5 min |
| `build` | x86_64 | `release/build` | `verify` | 20 min |
| `check` | see [checks.md](./checks.md) | all jobs of `check.yml` | `verify` | as there |
| `question to an ARM machine` | ARM | `.github/set_up arm_machine` | `verify` | 5 min |
| `finished files (…)`, 3 jobs | x86_64, x86_64 with Alpine, ARM | `tests/check finished DIR`, `finished-alpine DIR` | `build` | 20 min |
| `speed (…)`, 2 jobs | x86_64, ARM | `tests/check speed DIR` | `build` | 20 min |
| `system tests (…)`, 13 jobs | x86_64 | `tests/system/run --program … --system …` | `build` | 60 min, emulated 240 min |
| `rehearsal` | x86_64 | `release/publish TAG FILES RESULTS` | all above | 10 min |
| `publish` | x86_64, environment `release` | `release/publish TAG FILES RESULTS --really` | all above | 15 min |
| `download (…)`, 2 jobs | x86_64, ARM | the commands of the README, from `release/readme_commands` | `publish` | 10 min |

- `publish` runs only for tags, and only if every other job has passed. It is the only job with rights to
  write: release, proof of origin.
- `rehearsal` runs every time. It compares all results with the files and shows the description of the
  release on the page of the run, so that a mistake is noticed before there is a tag.
- `download` acts like a user without an account. If it fails, the release has to be marked as faulty.
- The reports of `system tests` are uploaded for every run and kept for 30 days.
- An ARM machine is asked first whether it offers hardware support for virtual machines. If so, both ARM
  systems are tested there. The results say which way it was.

## Files of a release

For version 0.1.0:

```text
logrun-0.1.0-linux-x86_64.tar.gz
logrun-0.1.0-linux-x86_64-debug.tar.gz
logrun-0.1.0-linux-aarch64.tar.gz
logrun-0.1.0-linux-aarch64-debug.tar.gz
SHA256SUMS
logrun-0.1.0.proof.jsonl
```

GitHub adds two archives of the source code by itself.

## Commands for users

This becomes part of the README. The requester replaces `OWNER` with their account before the first push.

```sh
version=0.1.0
file="logrun-$version-linux-$(uname -m).tar.gz"
address="https://github.com/OWNER/logrun/releases/download/v$version"
curl -fLO "$address/$file" -O "$address/SHA256SUMS" &&
grep " $file\$" SHA256SUMS | sha256sum -c &&
tar -xzf "$file" &&
"${file%.tar.gz}/logrun" --version
```

The commands are connected, so that nothing is unpacked or started after a failure, although the shell
stays open.

The origin can be checked in addition, with `gh` 2.68 or newer, which is the first one with
`--source-ref`. An account is not needed:

```sh
curl -fLO "$address/logrun-$version.proof.jsonl" &&
gh attestation verify "$file" --bundle "logrun-$version.proof.jsonl" --repo OWNER/logrun \
  --signer-workflow OWNER/logrun/.github/workflows/release.yml --source-ref "refs/tags/v$version"
```

The check of the checksum was tried with the tools of Ubuntu and of Alpine. Alpine has `wget` instead of
`curl`, and the README names both.

## `release/verify [TAG]`

Fails, with one message for each problem, if

- the tag is not `v` and a version, or differs from `Cargo.toml`. The message names both versions
- `Cargo.lock` contains another version
- `CHANGELOG.md` has no section for the version, or the section has no text or no part "Stores"
- the README names another version in "Install" (not for trial versions)
- the address in the README is not the one of the project (only on GitHub)
- a published release with this tag exists (only on GitHub).

Without a tag, only the files of the project are compared with each other.

## `release/changed`

For the weekly run. Prints `is_unchanged=true` if the workflow has already succeeded for the present commit,
and names that run in the error output. In any other case, also if GitHub does not answer, it prints
nothing, and the tests run. The status is 0 in both cases, so that a fault of the script is not taken for
an answer.

## `release/build [DIR]`

Builds all files of a release in DIR, by default `target/release-files/`, on an x86_64 computer with Nix.
Fails if a file is too large, needs libraries, contains `fault_injection` or a path of the computer, or
if a program for x86_64 reports another version. Works only with a committed state, so that everybody
gets the same bytes from the same commit.

## `release/unpack DIR TARGET`

Compares the files in DIR with `SHA256SUMS` and unpacks the two programs for the system tests, as
`TARGET/x86_64/logrun` and `TARGET/aarch64/logrun`.

## `release/readme_commands [--wget]`

Prints the commands under "Commands for users" from the README, for the present version. A line after each
part ends the script if the part has failed. `--wget` prints the first part for a system without `curl`.

## `release/publish TAG FILES RESULTS [--really]`

FILES is the folder with the files of the release, and RESULTS the one with the results of all jobs. The
name of a folder in it ends with `-attempt-N`. If a maintainer has repeated a job, its last attempt counts.

Without `--really`, it does step 1, prints the description, and says what it would do. This needs neither
GitHub nor a login. With `--really`, it takes the project and the right to write from the run on GitHub,
and never uses the login of a developer.

1. Compares the checksums of the files, and of the programs in them, with those in the results. These have
   to be complete: `finished` on three systems, `speed` on two, and every scenario on all 13 test systems,
   passed or excluded with approval. It names everything that is missing.
2. Stops if the release is published. Checks that the tag still points to the tested commit, and that the
   proof of origin fits each file.
3. Deletes a draft that an interrupted attempt has left for this tag.
4. Creates a draft with the description, adds all files, and downloads them again to compare them.
5. Publishes the draft. A version with an addition such as `-rc.1` is marked as a trial, and never becomes
   the newest release.

## Debug builds

- The same source code and version as the program, not optimized, with information for debuggers and with
  the additional checks of the compiler.
- After a fault in itself, the usual line is followed by the called functions with file and line, at most
  64 KiB. All other output is the same.
- Slower than the program. The limits for speed and memory do not apply.

## `specs/007-github-ci-releases/prepare_history ADDRESS FOLDER`

Creates a copy of the project in the new folder FOLDER, with ADDRESS in all commits of `develop` and
`master`, and one more commit with the new identifiers. Changes nothing in the present folder. Fails if
FOLDER exists, if ADDRESS is not an address, or if anything else in the commits differs afterwards.
