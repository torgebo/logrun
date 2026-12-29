# Research: Git Information in Records

All measurements were made on 28 December 2026 on the requester's computer (x86_64, SSD, Linux 7.0) with
Git 2.43, files already in memory. The prototype was a small C program that did what the plan describes,
and a script that decided from its output. Neither is part of the project.

## R1: Ask the installed Git

**Decision**: The tool runs the `git` that it finds in `PATH`. If there is none, the record says so.

**Rationale**: The specification defines `modified` and `untracked` by what Git reports. Only Git itself
gives that answer in every case: ignore rules, line endings, sparse checkouts, additional working trees,
and formats that are still to come. The tool needs no new dependency.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| libgit2, built in | It would work without Git and never starts programs. [Version 2.0](https://github.com/libgit2/libgit2/releases/tag/v2.0.0) of 19 December 2026 is the first one that supports SHA-256 and reftable in a normal build. Both are [to become the default in Git 3.0](https://git-scm.com/docs/BreakingChanges). It would be a second large C library in a program file of 3 MB, it would have to follow each new format of Git, and its answers can differ from Git's. |
| Own code that reads the repository | Staged changes can only be found by reading compressed objects, and new files only with Git's ignore rules. That is thousands of lines for something that Git already does. |

**Consequences**:

- Only absolute folders in `PATH` count. With an entry such as `.`, a repository could bring its own `git`.
- The options used exist since Git 2.18 (June 2018). With an older version, the commit is recorded, and
  the rest is unknown.

## R2: Which questions Git is asked

**Decision**: Two calls in most cases:

1. `git rev-parse --verify --quiet HEAD` for the commit. It takes 1 ms in a repository of any size, so
   the commit is known even if the time runs out afterwards.
2. `git status --porcelain=v2 -z --branch --no-ahead-behind --no-renames --untracked-files=normal
   --ignore-submodules=none` for everything else. It names the commit again. That one is recorded, so
   that commit and state belong together.

Before that, the tool looks for `.git` or `HEAD` in the working directory and the folders above it. If
there is neither, and no variable such as `GIT_DIR` points elsewhere, there is no repository and Git is
not started.

**Measured** with the prototype (median, with everything around it, for example starting the helper
process). The times of the finished program are in [plan.md](./plan.md#resource-estimates-principle-i):

| Tracked files | Commit | Commit and state | Slowest of 60 to 200 |
|---------------|--------|------------------|----------------------|
| 100 | 0.95 ms | 2.4 ms | 3.6 ms |
| 10,000 | 0.95 ms | 9.5 ms | 13.8 ms |
| 100,000 | 1.0 ms | 80 ms | 106 ms |
| no repository | – | 0.07 ms | 0.2 ms |

With about 100,000 files, the limit of 100 ms is therefore just enough on this computer, and sometimes
not. The record then holds the commit, and the rest is unknown.

**Alternatives considered**: Asking for modified and for new files in two calls at the same time took
59 ms instead of 72 ms with 100,000 files. That does not justify a second process and its special cases.

## R3: The kernel keeps Git from starting programs

**Decision**: Before the tool starts Git, it installs a rule in that process (seccomp) that refuses each
new process but allows threads. The rule cannot be removed again. In addition, `core.fsmonitor` is
switched off on the command line.

**Rationale**: FR-010 must hold for every setting, also for those that a future version of Git adds. A
list of known settings cannot promise that. Git starts programs only through a new process, for hooks,
filters, network access and submodules alike, so one rule covers them all. Every kernel from 4.18 on, the
oldest supported one, has this function, and no special rights are needed. The rule costs 0.2 ms. If it
cannot be installed, Git is not started.

**Tried**: `git status` starts a program that is named in `core.fsmonitor` or in a filter, also from the
settings of a submodule. With the rule, none was started in any case.

**What follows from the rule**:

- **An error message counts, even with status 0.** If an optional filter cannot run, Git compares without
  it, writes `cannot fork` to stderr and ends with 0. Its answer may be wrong then.
- **Submodules need calls of their own**, because Git starts itself for each of them (R4).
- **Files with a filter** (Git LFS, git-crypt) are unknown if only their time stamp has changed. If the
  size has changed too, Git reports that without the filter.
- **A `git` that is a shell script** and needs further processes fails. The state is then unknown.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| Override each setting that names a program | Names of filters are free, and submodules have settings of their own. A forgotten or new setting would start a program unnoticed. |
| Landlock, allowing only `git` to be run | Does not exist on kernel 4.18, and some suppliers have not switched it on. |
| Limit on the number of processes | Does not apply to the administrator, and also refuses the threads that make Git fast. |

## R4: Procedure when Git needs another program

**Decision**: If the second call fails or writes `cannot fork` to stderr, or if the repository has a file
`.gitmodules`, these steps follow within the same time limit:

1. Ask for the names of all filters (`git config`).
2. Ask for the state again, without looking into submodules and with each filter marked as not required.
   Git then no longer gives up.
3. If a changed file has none of these filters (`git check-attr`), or if a change is staged, `modified`
   is true. If only files with a filter are left, it is unknown.
4. Otherwise, list the submodules (`git ls-files --stage`) and ask in each one for its state in the same
   way, including the submodules in it. This is a list that is worked through, not a recursion.

**Tried**: In 41 states of a repository, the result was the same as that of plain `git status`, or unknown
in the 5 cases with a filter where the specification says so. Among them were: staged, renamed and
undone changes, a merge conflict, no commit, submodules on three levels, a nested repository with and
without `.gitmodules`, line breaks in names, and optional and required filters.

A repository without changes needs 1 call, one with a submodule 3, one with a filter that Git wants to
run 4. Each call takes about 1 to 2 ms in a small repository.

Settings that only hide something from the display (`status.showUntrackedFiles`, `submodule.*.ignore`)
are overridden by options. Otherwise the fields would mean something different in each repository.

## R5: A helper process with a time limit

**Decision**: The whole lookup happens in a helper process, a copy of the tool. It writes what it knows
into a pipe, first the commit, later the rest. The tool waits for the answer until the time is up, then
ends the helper with SIGKILL and starts the command.

**Rationale**:

- **The limit holds in any case.** A process that waits for a disk cannot be ended, but one need not wait
  for it. The tool itself touches no file of the repository.
- **Memory** for the answers of Git belongs to the helper and is gone before the command starts. Git gets
  a limit of 1 GiB. It used 25 MiB with 100,000 files.
- **A fault in evaluating** the answers cannot affect the command.
- The copy takes less than 0.1 ms, because the tool has allocated almost nothing yet and has only one
  thread at that time.

**Details**:

- The helper has `/dev/null` as stdin, stdout and stderr and closes all other files. A helper that hangs
  therefore cannot keep a pipe or lock of the user open. Without `/dev/null`, there is no helper.
- All other files are closed with `close_range`. It exists since Linux 5.9. If it fails, the helper closes
  each number up to the limit for open files, at most 65,536. A file with a higher number stays open until
  the helper ends, which matters only on an old kernel, with such a file, and if the disk hangs.
- After SIGKILL, the tool waits at most 5 ms for the end of the helper. The command may start 10 ms after
  the limit, so the other half is left for everything else.
- Git ends together with the helper (`PR_SET_PDEATHSIG`).
- The helper sets SIGCHLD to its default. If it was ignored when the tool started, the end of Git could
  not be read otherwise.
- **The lookup comes before the signal handlers are installed.** Ctrl-C during the lookup then ends the
  tool and the helper, just as it would have ended the command. If the handlers were there already, the
  signal would get lost, because the tool assumes that the command has received it as well.
- Variables that make Git write a log (`GIT_TRACE*`) are removed for the lookup.
  `GIT_OPTIONAL_LOCKS=0` keeps Git from rewriting its index (FR-009).
- With `LC_ALL=C`, three messages are recognized: "not a git repository", "must be run in a work tree" and
  "dubious ownership" (earlier "unsafe repository"). They only decide on the reason in the record.

**Tried**: With a pipe in place of `.git/config`, Git waits forever. It was ended after 100 ms. A disk
that does not answer can only be tried in a virtual machine and becomes a scenario there.

**Alternatives considered**: Running the lookup beside the command would cost no time, but the command
could change the files in the meantime (FR-004). Using the storage thread would mix two tasks, and it
could not be stopped.

## R6: A table of its own, and the same layout version

**Decision**: The new table `run_git` holds the information. `runs` stays as it is, and so does the layout
version 1. If the table is missing, the new version creates it when it opens the store.

**Rationale**: Adding columns to `runs` is too slow in large stores. SQLite checks the whole table for
each new column:

| Store with a million runs (84 MiB) | Time |
|------------------------------------|------|
| Five new columns in `runs` | 9.7 s |
| New table `run_git` | 0.8 ms |

A run may wait at most 5 seconds for storage. A large store would therefore never be converted, and each
run would try again.

The table also makes a new layout version unnecessary. The present version of the tool was tried with a
store that has the table:

- It records runs as before, also if the table is added in the middle of a run.
- When it deletes old runs, the Git information goes with them (`ON DELETE CASCADE`). Of 121 runs, the
  same 53 remained in both tables.

With a new version number, it would refuse to record. The rule from now on is: the version changes only if
an older tool could no longer work with the store correctly.

**Consequences**:

- The two fields are columns of `run_git`. Queries need `JOIN run_git USING (run_id)`.
- A run without a row there was recorded by a version without this feature. That needs no value of its
  own.
- Each run takes 61 bytes more, and one more page of 16 KiB is written to the log.
- Searching a commit among a million runs takes 53 ms without an index, so there is none.

**Alternatives considered**: Columns in `runs` by editing the schema directly (`writable_schema`) would be
fast, but a mistake there damages the store. Copying the table takes even longer than adding columns.

## R7: Settings

**Decision**: One setting, `LOGRUN_GIT_WAIT_MS_MAX`, default 100, from 0 to 10,000. 0 turns the lookup off.

**Rationale**: It follows the names and rules of the existing settings, where 0 already turns off the size
limit of the store. A second variable just for turning it off would allow contradictions. For a single run,
there is the flag from R9.

## R8: Tests

**Decision**:

- `tests/git.rs` compares the record with plain `git status` in all states from R4, each in a repository
  of its own without the settings of the user.
- The comparison of commands with and without the tool runs again inside a clean, a changed and a damaged
  repository (SC-002).
- Tests that count system calls in order to make one fail turn the lookup off. It would shift the count.
- Three new scenarios on all test systems, C29 to C31. For these, the supplier's Git is added to the
  packages of each system, so versions from 2.34 (Ubuntu 22.04) to the newest are covered.
- The ten complete runs come last, because each correction of the tool would make them worthless.

**Rationale**: The prototype has only seen Git 2.43. Its messages and options may differ in other
versions, and only the real systems show that.

**Result** (28 December 2026): Options and messages are the same in all versions tried. The packages are
those that a system needs in addition.

| System | Git | Packages |
|--------|-----|----------|
| Ubuntu 22.04 | 2.34.1 | contained in the system |
| Debian 12 | 2.39.5 | 7 with 16.7 MB |
| AlmaLinux 8 | 2.43.7 | 1 with 11.6 MB |
| Debian 13 | 2.47.3 | 10 with 19.3 MB |
| Alpine 3.22 | 2.49.1 | 8 with 4.7 MB |
| AlmaLinux 10 | 2.52.1 | 1 with 5.4 MB (aarch64: 5.5 MB) |
| Ubuntu 26.04 | 2.53.0 | contained in the system |
| openSUSE Leap 16.1 | 2.53.1 | 2 with 6.5 MB |
| Fedora 45 | 2.55.0 | 1 with 5.7 MB |
| Alpine 3.25 | 2.56.1 | 10 with 5.9 MB (aarch64: 6.0 MB) |
| NixOS 26.11 | 2.56.1 | from Nix, like its other programs |

**Ten complete runs** (29 and 30 December 2026, SC-008): all 330 results were the same in each run. 329
passed, and one is the approved exclusion of C22 on AlmaLinux 8. In C31, the lookup delayed the start by
99.5 to 105.3 ms (110 values, at most 110 ms allowed). The
[research of spec 002](../002-linux-system-tests/research.md#what-the-finished-scenarios-have-shown) says
what the earlier series have shown and how the runs were interrupted.

## R9: A flag for a single run

**Decision**: `--no-git`, only before the command name. With it, the tool treats the time limit for the
lookup as 0 for this run, which is what the setting does as well.

**Rationale**:

- All options of the tool come before the command name, so the tool never has to guess whom an option is
  meant for.
- There is only one place that decides whether to look, and one way to record it (`lookup = 'off'`). Flag
  and setting cannot differ.
- The environment is not touched, so the command sees nothing of the flag. The helper process is not even
  started, so neither Git nor a file of the repository can be involved.
- The settings are read and checked before the flag takes effect. A mistake in a setting is therefore
  reported in the same way with and without the flag.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| Only the setting, as `LOGRUN_GIT_WAIT_MS_MAX=0 logrun make` | It works for one command too, but the command inherits it. Runs inside `make` would then have no Git information either. |
| `--git` and `--no-git` as a pair | Turning the lookup on for one command is rare, and the setting can do it. |
| One option for all settings, such as `--set NAME=VALUE` | Much more than was asked for, and longer to type. |
| A value of its own in the record, to tell the flag from the setting | It would help nobody to understand the run. |

## R10: Reading the command line

**Decision**: The tool goes through the arguments from the front. It notes `--no-git` and goes on. Anything
else decides at once: `--help`, `--version`, `--`, an unknown option, or the command name.

**Rationale**: So far, only the first argument can be an option of the tool. The result is the same as with
that rule after all `--no-git` in front have been removed. This is easy to explain and to test.

**Tried**: A small program compared the rule so far with the planned one, over all command lines of up to 5
arguments made from 9 words (`--no-git`, `--`, `--help`, `--version`, `-x`, `--no-git=1`, `--no-gti`, an
empty one and `ls`):

| Command lines | Number |
|---------------|--------|
| All | 66,430 |
| Valid so far, and all with the same meaning as before (FR-020) | 36,904 |
| Newly valid, and all start with `--no-git` | 4,606 |

A shorter version of this comparison becomes a permanent test.
