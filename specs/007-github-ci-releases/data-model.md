# Data Model: Tests and Releases on GitHub

Nothing here is stored in a database. The entities exist as files, as Git tags, and on GitHub.

## Version

| Field | Rule |
|-------|------|
| Number | `MAJOR.MINOR.PATCH`, for trial versions with an addition such as `-rc.1` |
| Kind | Trial version if there is an addition, otherwise a regular one |

The number is the same in five places: `Cargo.toml`, the tag (`v` in front), the heading in
`CHANGELOG.md`, the output of `logrun --version`, and the names of the files. For regular versions, the
commands in the section "Install" of the README contain it as well. `release/verify` compares them before
anything is built.

## File for download

| Field | Rule |
|-------|------|
| Version | See above |
| Platform | `linux-x86_64` or `linux-aarch64`, with the names that `uname -m` prints |
| Kind | Program, or debug build |
| Name | `logrun-VERSION-PLATFORM.tar.gz`, for debug builds `logrun-VERSION-PLATFORM-debug.tar.gz` |
| Checksum | SHA-256 of the packed file, and of the program in it |
| Content | One folder with the name of the file: `logrun`, `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD-PARTY-LICENSES.md`, `README.md` |

Always true:

- Built from the tagged commit, with fixed tools. Building again gives the same bytes.
- Contains neither `fault_injection` nor paths of the computer that built it.
- At most 20 MB each. `release/build` fails above this.

## Check

| Field | Rule |
|-------|------|
| Name | Says what is tested and where, for example `tests (aarch64)` or `system tests (debian-12)` |
| Commit | Exactly one |
| Tested files | Checksums, for all checks of a release that use finished files |
| Result | Passed, failed, or cancelled. "Not run" counts as failed |
| Attempt | A repetition gets a new number. Earlier attempts stay visible |
| Time limit | Always set, see [checks.md](./contracts/checks.md) |
| Report | For failures of the system tests: the complete folder of results, for 30 days |

## Release

| Field | Rule |
|-------|------|
| Tag | `v` and the version |
| Files | Four files for download, `SHA256SUMS`, and the proof of origin `logrun-VERSION.proof.jsonl` |
| Description | The section of `CHANGELOG.md`, the tested systems from the results, the known limits, how to check a file |
| Mark | Trial version, or newest version |

States:

```text
tag pushed ──► verified ──► built ──► tested ──► draft ──► published ──► marked as faulty
                  │           │         │          │                     (only the description)
                  ▼           ▼         ▼          ▼
                failed: nothing is visible to users. The same tag can be tried again.
```

- Before `published`, only maintainers can see anything of the release.
- From `published`, no file and no tag can change, and there is no way back. A fault leads to a new
  version.
- If the commit has to change after a failure, the tag has to move. This is possible only before
  `published`.
