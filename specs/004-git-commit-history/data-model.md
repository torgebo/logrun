# Data Model: Git Information in Records

The table and all texts are defined in
[contracts/git-information.md](./contracts/git-information.md). The other tables stay as described in
[spec 001](../001-command-capture/data-model.md).

## Entities

| Entity (spec) | Stored as |
|---------------|-----------|
| Git information of a run | One row of `run_git`, with the same `run_id` as its run |
| Commit | Its full identifier in `commit_id`: 40 characters, or 64 with SHA-256 |

A run has at most one row. It is created in the same transaction as the run, before any output is
forwarded, and never changes. It is deleted together with its run.

## States

| What happened | Row | `lookup` | `commit_id` | `modified`, `untracked` | `problem` |
|---------------|-----|----------|-------------|-------------------------|-----------|
| Everything is known | yes | `complete` | identifier, or NULL if there is no commit yet | 0 or 1 | NULL |
| Something is unknown | yes | `incomplete` | what is known, otherwise NULL | what is known, otherwise NULL | reason |
| No repository | yes | `no_repository` | NULL | NULL | NULL, or a reason if there is a `.git` that Git does not recognize |
| Lookup turned off, by the setting or by `--no-git` | yes | `off` | NULL | NULL | NULL |
| Recorded by a version without this feature | no | – | – | – | – |

- NULL in `modified` or `untracked` always means "unknown" and never "no".
- The record does not tell the flag from the setting. The flag is not recorded as an argument either,
  because `run_arguments` only holds what belongs to the command, as before.
- `lookup` is independent of `recording` in `runs`. A record can be `complete` although its Git
  information is `incomplete`.

## Rules

- `modified` is 1 if `git status` lists a tracked file or a submodule as changed.
- `untracked` is 1 if `git status` lists a new file or folder.
- A file that is new inside a submodule counts as `modified`, because the submodule is tracked.
- Both describe the whole repository, whatever folder of it is the working directory.
- `commit_id` and both fields come from the same answer of Git, unless only the commit is known.

## Life of the information

1. The tool reads its arguments and settings and finds the program.
2. The helper process looks up the information, for at most `LOGRUN_GIT_WAIT_MS_MAX`. This step is left out
   if the lookup is turned off.
3. The tool installs its signal handlers, connects the output and starts the command.
4. The storage thread creates the run, its arguments and the row of `run_git` in one transaction.

The information is passed on as a value of fixed size, together with the other facts about the start of a
run.

## Versions

- The layout version stays 1. It changes only if an older tool could no longer work with the store
  correctly.
- When the tool opens a store without `run_git`, it creates the table in a transaction. If several runs do
  this at the same time, the first one creates it, and the others find it there.
- A store that a version without this feature has created or used needs no other change.
