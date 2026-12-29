# Contract: Git Information

What users of `logrun` can rely on. The table is also in
[store.sql](../../001-command-capture/contracts/store.sql), and the setting and limits are in
[cli.md](../../001-command-capture/contracts/cli.md) and in the README.

## Table

```sql
CREATE TABLE run_git (
    run_id    INTEGER PRIMARY KEY REFERENCES runs (run_id) ON DELETE CASCADE,
    lookup    TEXT NOT NULL CHECK (lookup IN ('complete', 'incomplete', 'no_repository', 'off')),
    problem   TEXT,    -- For 'incomplete': the reason.
    commit_id TEXT,    -- Checked out when the command started. NULL if unknown or none yet.
    modified  INTEGER CHECK (modified IN (0, 1)), -- Tracked files differ from it. NULL if unknown.
    untracked INTEGER CHECK (untracked IN (0, 1)) -- There are new files. NULL if unknown.
) STRICT;
```

`PRAGMA user_version` stays 1. Runs without a row were recorded by a version without this feature.

## Reasons

| `problem` | Meaning | Still known |
|-----------|---------|-------------|
| `git is not installed` | `PATH` contains no `git` in an absolute folder | – |
| `the time limit was reached` | `LOGRUN_GIT_WAIT_MS_MAX` was not enough | the commit, if it was found in time |
| `the repository belongs to another user` | Git refuses to use it, see `safe.directory` in its manual | – |
| `there are no working files here` | Bare repository, or a folder inside `.git` | the commit |
| `an external program is needed` | A filter such as Git LFS would have to run, there are more than 100 filters or 100 files to examine for them, or content is missing that is only on a server | the commit, and `untracked` if Git could tell it |
| `there are too many submodules` | More than 1,000, or paths of more than 256 KiB in total | the commit and `untracked` |
| `git does not recognize the repository` | There is a `.git`, but Git finds no repository. With `no_repository` | – |
| `git failed` | Any other error, for example a damaged index, or a working directory that has been deleted or is below a folder without access. `git status` shows more | the commit, if Git could tell it |
| `the system does not allow it` | The helper process or the rule against further programs could not be set up, for example because there is no `/dev/null` | – |
| `the lookup ended unexpectedly` | A fault in `logrun` | what was found before |

## Setting

| Variable | Default | Allowed | Meaning |
|----------|---------|---------|---------|
| `LOGRUN_GIT_WAIT_MS_MAX` | 100 | 0 to 10000 | Time to look up the Git information before the command starts. 0 turns it off. |

The flag `--no-git` turns it off for a single run, see [command-line.md](./command-line.md). The setting is
inherited by the command, the flag is not.

A value outside this range is a mistake: status 125, and nothing is started or recorded.

## Behaviour

- There are no messages about the Git information, whatever happens. The reason is in the record.
- The command starts at the latest 10 ms after the time limit, unless the computer is very busy, see
  [known limits](#known-limits).
- Nothing in the repository changes, and no program is started except `git` itself. The network is not
  used.
- If a signal ends `logrun` during the lookup, the command is not started, and there is no record.
- Output, exit status and environment of the command stay the same.

## Limits

| Limit | Value | When reached |
|-------|-------|--------------|
| Submodules, including those inside others | 1,000, with paths of up to 256 KiB in total | `modified` is unknown, unless a change has been found before. |
| Changed files with a filter that are examined one by one | 100 | `modified` is unknown, unless a change has been found before. |
| Different filters | 100 | As above. |
| Memory for Git | 1 GiB | Git fails, and the reason is `git failed`. |

## Known limits

- With about 100,000 files or more, or shortly after the computer has been started, the time limit may not
  be enough. The commit is recorded all the same.
- On a very busy computer, the command can start more than 10 ms after the time limit. `logrun` needs up
  to 5 of these 10 ms to end the lookup. If it has to wait longer than the rest for a processor, it cannot
  start the command in time. With the limit of 100 ms, starts in a test took up to 128 ms on a busy
  computer, and 107 to 109 ms otherwise.
- With Git older than 2.18, `modified` and `untracked` are unknown.
- If `git` is a shell script that needs other programs, the information is unknown.
- Many short runs in a large repository take noticeably longer, for example if a build calls `logrun` for
  every file. `LOGRUN_GIT_WAIT_MS_MAX=0` or `logrun --no-git` helps.
- If the repository changes at the very moment of the lookup, the record shows the state shortly before or
  after that.

## Queries for the README

**All runs of a commit** (the beginning of the identifier is enough):

```sql
SELECT run_id, datetime(started_at_us / 1000000, 'unixepoch', 'localtime') AS started,
       command, modified, untracked, outcome, exit_code
FROM runs JOIN run_git USING (run_id)
WHERE commit_id GLOB '4a4afad*'
ORDER BY run_id;
```

**Runs of `make` on unchanged code**, to see since when it has been failing:

```sql
SELECT run_id, commit_id, outcome, exit_code
FROM runs JOIN run_git USING (run_id)
WHERE command = 'make' AND modified = 0 AND untracked = 0
ORDER BY run_id;
```

**Runs in a "dirty" repository**, in which anything differed from the commit: `WHERE modified = 1 OR
untracked = 1`.

To delete a run yourself, `DELETE FROM run_git WHERE run_id = 42;` is added to the documented commands.
