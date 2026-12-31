# Changes

What each version of `logrun` has changed for its users, newest first.

Each version has a section with its number as the heading, for example `## 0.1.0`. It says what has
changed, and has a part `### Stores` about using the same store with earlier and later versions. The
section becomes the description of the release, and there is no release without it.

## 0.1.0

The first published version, for Linux on x86_64 and aarch64.

- `logrun COMMAND` runs a command and records its arguments, output, outcome and timing in a local
  SQLite database. The command behaves as if `logrun` were not there.
- In a Git repository, the record also contains the commit, and whether anything differed from it.
  `--no-git` turns this off for one run.
- With `--record-env`, the record contains all environment variables of the command as well.
  **Passwords and tokens in them are stored as they are.**
- One file runs on every Linux system from kernel 4.18 on. Nothing else has to be installed.

### Known limits

- **Slow disks**: if the disk of the store hangs, or saving takes longer than the 5 seconds that a
  run may wait for storage, `logrun` ends only when the save in progress is finished. The output,
  the warning and the exit status are right. If a lot of output is still to be moved to its final
  place, this can happen again with later runs, until the disk has had the time to finish it.
- **Failing disks**: if the disk of the store fails during a run, there may be no warning, and the
  record can be lost.
- **Quotas**: if your quota on the disk of the store is used up, the warning says `disk I/O error`
  instead of naming the quota. The output of the command is not affected.

The [README](README.md#known-limits) lists the others.

### Stores

There is no earlier release. If you have built `logrun` yourself before:

- Your store can be used as it is. The tables `run_git` and `run_environment` are added on first
  use, and no record is changed. The older program can go on using the same store, even at the same
  time. Its records then lack what it does not know.
- If that program still used glibc, some system errors are worded differently now, for example
  `I/O error` instead of `Input/output error`. This affects messages and the column `start_error`.
  Queries should use `outcome` and `exit_code`.
- All signals are now passed on to the command. Earlier builds lost INT, QUIT and TSTP from outside
  a container, ended without the command after ABRT, PWR, real-time signals and others, and dropped
  WINCH, PIPE, URG, CHLD and CONT.
