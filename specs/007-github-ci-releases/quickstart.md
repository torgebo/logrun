# Quickstart: Checking Tests and Releases on GitHub

These checks show the feature working from end to end. Details are in [checks.md](./contracts/checks.md)
and [release.md](./contracts/release.md). Checks 1 to 4 need no connection to GitHub. The others follow
after the requester has pushed the project.

## On the developer's computer

Prerequisites as in the [README](../../README.md#develop), including Nix and `podman`.

### 1. The checks for a change

```sh
tests/check
```

Expected: `style`, `tests`, `alpine` and `tools` pass, with one line each. Then make a test fail and
start it again. Expected: status 1, and the name of the test at the end.

### 2. The same files from the same commit

```sh
release/build target/release-files
git clone . /tmp/logrun-elsewhere && (cd /tmp/logrun-elsewhere && release/build)
diff target/release-files/SHA256SUMS /tmp/logrun-elsewhere/target/release-files/SHA256SUMS && echo same
tests/check finished target/release-files
```

Expected: `same`, and all tests pass with the program and with the debug build.

### 3. A fault in a debug build (User Story 5)

Put a failing assertion into `src/run.rs`, commit it on a branch of its own, run `release/build`, and
start both programs. Expected: the same first line. The debug build also lists the functions with file
and line.

### 4. The history without the address

```sh
specs/007-github-ci-releases/prepare_history 1234567+example@users.noreply.github.com /tmp/logrun-public
git -C /tmp/logrun-public log --format='%ae%n%ce' develop master | sort -u
git log --format=%T develop >/tmp/old
git -C /tmp/logrun-public log --format=%T develop | tail -n +2 | diff - /tmp/old && echo same
```

Expected: only the invented address, then `same`. The present folder is unchanged.

## On GitHub, after the requester's first push

Start `release.yml` by hand first, without a tag. Expected: everything passes, and nothing is published.
Checks 5 and 6 are only needed once, and can also be done in another project.

### 5. Changes (User Stories 1 and 3)

Send one correct change and these faulty ones, each as a pull request. One of them comes from another
account.

| Fault | Expected |
|-------|----------|
| A compiler warning | `style` fails |
| A test that fails only on Alpine | Only `tests (x86_64, Alpine)` fails and names it |
| A test that fails only on ARM | Only `tests (aarch64)` fails, and the page shows an ARM processor |
| `htop` is not installed | The tests that need it fail with its name |
| A workflow that uses `@v7` instead of a commit | `style` and `tools` fail |
| Another account tries to print secrets and to create a release | No secrets, and no right to do it |

Expected: the correct change passes on all machines within 20 minutes.

### 6. A release that must not appear (User Stories 2 and 4)

| Tag on a commit | Expected |
|-----------------|----------|
| With another version in `Cargo.toml` | `verify` fails after seconds and names both versions |
| Without a section in `CHANGELOG.md` | `verify` fails |
| With a fault that only the system tests find (a patch from `tests/system/broken/`) | One or more system tests fail, and the report can be downloaded |
| With a test that fails only on ARM | `publish` does not run |

Expected each time: the release section stays empty, also for visitors without an account.

### 7. A release

Push the tag of a trial version, then of a regular one. Cancel the first attempt during `publish`, and
start it again.

Expected: after at most 4 hours, a release with six files appears. Its checksums are the same as in the
test results and as in check 2 on the developer's computer. The trial version is marked and not the
newest. Pushing the same tag again, moving it, or replacing a file is refused.

### 8. A user (Success Criteria 3 and 7)

On a fresh x86_64 system and on a fresh ARM system, somebody who does not know the tool follows only the
README, from the download to the first recorded run.

Expected: at most 2 minutes. Then change one byte of the file. Expected: both ways of checking reject it.

## Before the first push

For the requester, also in `RELEASING.md`:

- [ ] Checks 1 to 4 passed
- [ ] Files and history were searched for private data, and each finding was decided on
- [ ] `prepare_history` was run with the real address, and **the copy** is connected to GitHub, not the old
      folder
- [ ] `OWNER` in the README is replaced
- [ ] GitHub's settings: release immutability, environment `release` only for tags `v*`, tokens with read
      rights by default, approval before runs of people outside the project
