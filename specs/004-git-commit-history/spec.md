# Feature Specification: Git Commit History in Records

**Feature Branch**: `004-git-commit-history`

**Created**: 2026-12-28

**Status**: Draft

**Input**: User description: "Add git commit history if cwd is situated inside a git repo. Add also a boolean field "dirty" (meaning the git repo is dirty)"

## Clarifications

### Session 2026-12-28

- Q: When should the ten complete runs of the system tests take place that spec 002 still asks for (002/SC-002)? → A: As part of testing and implementing this feature.
- Q: Which commits should a record contain: only the one that is checked out, or also the ones before it? → A: Only the commit that is checked out.
- Q: Do new files that have not been added to Git make a repository `dirty`? → A: Use two columns: `modified` and `untracked`.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - See which code a run used (Priority: P1)

A developer runs builds and tests through the tool while working in a Git repository. Later they look at a record and see which commit was checked out when the command started, and whether the files differed from it at that time.

**Why this priority**: This is the request itself. Output and exit code say what happened, but not to which version of the code.

**Independent Test**: Run a command in a repository without changes, then change a file and run it again. Do the same with a new file. Compare the commit and the fields `modified` and `untracked` of all records with what Git reports.

**Acceptance Scenarios**:

1. **Given** a repository without changes, **When** a command is run in it through the tool, **Then** the record names the commit that is checked out, and `modified` and `untracked` are both false.
2. **Given** the same repository with a change to a tracked file, staged or not, **When** the command is run, **Then** the record names the same commit, `modified` is true and `untracked` is false.
3. **Given** the same repository with nothing but a new file that has not been added to Git, **When** the command is run, **Then** `modified` is false and `untracked` is true. If Git is set to ignore the file, both are false.
4. **Given** a working directory several folders below the top of the repository, **When** a command is run there, **Then** the record holds the same Git information as at the top, including changes elsewhere in the repository.
5. **Given** a command that creates a commit itself, **When** it is run through the tool, **Then** the record shows the commit and the state from before the command started.
6. **Given** a working directory outside any repository, **When** a command is run there, **Then** it is recorded as before, and the record says that there was no repository.

---

### User Story 2 - The command and the repository notice nothing (Priority: P2)

A developer leaves the tool in front of all their commands. Looking up the Git information never changes a command's output or result, never delays it noticeably, never disturbs Git, and never runs anything that a repository brings along.

**Why this priority**: Spec 001 promises that the tool is transparent. That matters more than complete Git information.

**Independent Test**: Run the comparison suite of spec 001 inside a clean, a changed and a damaged repository. Compare all files of the repository before and after.

**Acceptance Scenarios**:

1. **Given** a damaged repository, or a computer without Git, **When** a command is run through the tool, **Then** output and outcome are those of a direct run, nothing appears on stderr, and the record says why the Git information is missing.
2. **Given** a repository so large that its state cannot be determined within the time limit, **When** a command is run, **Then** it starts once the limit is reached, and the record holds the commit, while `modified` and `untracked` are unknown unless they were determined in time.
3. **Given** a repository whose settings name programs to be run by Git, **When** a command is run through the tool, **Then** the tool starts none of these programs.
4. **Given** a Git command that is changing the repository, **When** the tool looks up the information at the same moment, **Then** the Git command succeeds as it would without the tool.

---

### User Story 3 - Earlier records stay usable (Priority: P2)

A developer installs the new version and goes on using their existing store. All earlier records are still there, and it is clear that they were made before Git information was recorded.

**Why this priority**: This is the first addition to the layout of the store. Losing records would cost more than the new information is worth.

**Independent Test**: Fill a store with the previous version, run one command with the new version, and compare all earlier records.

**Acceptance Scenarios**:

1. **Given** a store of the previous version, **When** the new version records its first run, **Then** all earlier records are unchanged and the new run is stored with its Git information.
2. **Given** the same store, **When** the user looks at an earlier run, **Then** they can tell "made before this feature" from "no repository" and "could not be determined".
3. **Given** the new version is preparing the store for Git information, **When** it is forcibly killed at any moment, **Then** the store opens normally, no record is lost, and the next run completes the preparation.
4. **Given** 100 runs started at the same moment with a store of the previous version, **When** all have finished, **Then** the store has been prepared once and holds 100 more complete records.
5. **Given** a store that the new version has used, **When** the previous version records a run in it, **Then** that works as before, and the record looks like one from before this feature.

---

### User Story 4 - Find runs by commit (Priority: P3)

A developer wants to know since when a test has been failing. With one documented query they list the runs of that command with commit, `modified`, `untracked` and result.

**Why this priority**: This is what the information is for. It comes last because existing database clients make it possible as soon as the information is stored.

**Independent Test**: Record runs on three commits, with and without changes and new files. Using only the documentation, find the first commit on which the command failed.

**Acceptance Scenarios**:

1. **Given** runs on several commits, **When** the user asks for all runs of one commit, **Then** a single documented query returns them with start time, `modified`, `untracked` and outcome.
2. **Given** runs of one command on several commits, **When** the user asks for runs on unchanged code only, **Then** a documented query returns only runs with `modified` and `untracked` both false, and none for which one of them is unknown.

### Edge Cases

- **Repository without any commit**: the record says so. `modified` is true if files have been added for the first commit, and `untracked` is determined as usual.
- **No branch checked out, or a merge or rebase in progress**: the record names the commit that is checked out at that moment.
- **Repository without working files (bare), or a working directory inside `.git`**: the commit is recorded, and `modified` and `untracked` are unknown because there are no files to compare.
- **Repository inside another one (submodule), or an additional working tree**: the record describes the repository that Git itself would use in the working directory.
- **Submodule that differs from what the repository expects**: `modified` is true whenever `git status` lists the submodule as changed, which includes new files inside it.
- **Another repository inside this one that is not a submodule**: it counts as untracked, as in `git status`.
- **Unresolved merge conflict**: `modified` is true.
- **Empty folder**: it does not count, because Git does not track folders.
- **Git is set not to show new files, or to ignore changes in submodules**: both fields are determined all the same. These settings only affect what Git displays.
- **Environment variables that point Git to another repository, for example inside a Git hook**: the tool follows them as Git does.
- **Repository that belongs to another user**: if Git itself refuses to use it, the information counts as not determined.
- **Repository of which some content is only on a server**: the tool fetches nothing. If `modified` cannot be determined without it, it is unknown.
- **File whose state can only be determined by an external program (a filter such as Git LFS or git-crypt)**: that program is not started, whoever has set it up. `modified` is unknown, unless another change already makes it true. This only concerns files with a new time stamp and an unchanged size, because Git recognizes any other change without the program.
- **Repository on a disk that is slow or does not answer**: the time limit applies there too.
- **Repository changes while the tool looks**: the record can show the state before or after that change, but never a commit that was not checked out.
- **Command that cannot be started**: the failed attempt is recorded with Git information as well.
- **Command that itself uses the tool**: each record holds the Git information of its own working directory and start time.
- **Older version of the tool that uses the same store, before, during or after its preparation**: it goes on recording as usual, without Git information.
- **Signal that ends the tool while it looks up the information**: the tool ends by that signal, as the command would have. The command is not started, and there is no record.

## Requirements *(mandatory)*

### Functional Requirements

**What is recorded**

- **FR-001**: For each run, the tool MUST determine whether the working directory belongs to a Git repository. It MUST choose the same repository that Git itself would use there with the same environment.
- **FR-002**: In a repository, the record MUST contain the full identifier of the commit that is checked out. Earlier commits are not recorded.
- **FR-003**: In a repository, the record MUST contain two separate fields, each of them true, false or unknown:
  - `modified` is true if tracked files differ from the commit, whether the change is staged or not.
  - `untracked` is true if there are files that have not been added to Git and that Git is not set to ignore.
- **FR-004**: The Git information MUST describe the repository immediately before the command starts, not after or during the run.
- **FR-005**: Each record MUST show which of these applies: Git information recorded, no repository, not determined (with the reason), looking it up was turned off, or run made before this feature. If only some of commit, `modified` and `untracked` are known, these MUST be recorded. An unknown value MUST NOT appear as false.
- **FR-006**: The tool MUST NOT record commit messages, names or email addresses of authors, addresses of remote repositories, or names or contents of changed or new files.

**Transparency**

- **FR-007**: Looking up the Git information MUST NOT change the output, outcome, environment or working directory of the command. If it fails, the tool MUST NOT write a message. The reason belongs in the record, which still counts as complete.
- **FR-008**: Looking up the Git information MUST delay the start of the command by at most 100 milliseconds (adjustable). After that, the command MUST start, and whatever is not known yet is recorded as not determined. Users MUST be able to turn the lookup off.
- **FR-009**: The tool MUST NOT change anything in the repository, not even internal files that Git itself refreshes when it is asked for the state. It MUST NOT make a Git command that runs at the same time fail or wait.
- **FR-010**: The tool MUST NOT start any program that a repository names, for example in its settings or hooks, and MUST NOT use the network.
- **FR-011**: The limits on memory of spec 001 (001/FR-024) MUST also hold during the lookup, whatever the size of the repository. New limits MUST be documented with their value and what happens when they are reached.

**Store**

- **FR-012**: The Git information MUST be stored with the run in the same store and be deleted together with it. Its layout MUST be documented, with example queries for all runs of one commit and for runs of one command on unchanged code (`modified` and `untracked` both false).
- **FR-013**: The new version MUST prepare a store of the previous version by itself on first use, without losing or changing any record. The time for this MUST NOT depend on the number of runs in the store. If it is interrupted at any moment, the store MUST still be usable.
- **FR-014**: Versions of the tool without this feature MUST be able to go on recording into the same store. The documentation MUST say that their records contain no Git information.

**Tests**

- **FR-015**: The system tests of spec 002 MUST contain scenarios for this feature on every supported system. They MUST cover at least a clean repository, one with a modified file, one with an untracked file, a directory outside any repository, a computer without Git, and a store of the previous version. The rules of spec 002 apply to them.

### Key Entities

- **Git information of a run**: the state of the repository when the run started. Holds whether it could be determined and, if not, why, the commit that was checked out, `modified` and `untracked`. Belongs to exactly one run.
- **Commit**: a recorded version of the code, known by its identifier. Many runs can name the same commit.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In a suite of at least 20 repository states, covering all edge cases above that concern the repository, commit, `modified` and `untracked` match what Git itself reports in 100% of the cases, or are unknown where this specification says so.
- **SC-002**: The comparison suite of spec 001 (001/SC-001) passes completely inside a clean, a changed and a damaged repository.
- **SC-003**: Outside a repository, a short command takes at most 1 millisecond longer (median) than with the previous version. In a repository with 10,000 tracked files, the tool still adds less than 25 milliseconds (001/SC-004). In no repository does the lookup delay the start by more than its limit plus 10 milliseconds.
- **SC-004**: After 100 runs in a repository, all of its files are byte-for-byte unchanged, and 100 out of 100 commits made at the same time as a run succeed.
- **SC-005**: In a repository that names a program in every setting and hook that Git would use when asked for the state, the tool starts none of them.
- **SC-006**: After the new version has used a store with 1,000 runs of the previous version, all 1,000 records are unchanged. After a forced end during the preparation, the store is usable and complete in 50 out of 50 trials. The previous version can record into the store afterwards.
- **SC-007**: A developer who has not used the feature before finds all runs of a given commit in under 2 minutes, using only the documentation and a standard database client.
- **SC-008**: With this feature finished, ten complete runs of the system tests in a row on x86_64 give the same results, and every scenario passes or is an exclusion that the requester has approved. This also fulfils 002/SC-002.

## Assumptions

**Defaults chosen for this specification**

- Git information is recorded without being asked for, because a record made without it cannot be completed later.
- The commit history from the request results from the commits of successive runs.
- The two fields replace `dirty` from the request. A repository is dirty if one of them is true, and the documentation shows how to ask for that.
- 100 milliseconds is the default limit because a delay of that length is hardly noticed, and because it was enough for repositories with up to about 100,000 files in the measurements.
- Only Git is supported, no other version control system.
- Out of scope: earlier commits, commit messages, branch names, tags, the changes themselves, the state of the repository after the command, and commands of the tool for searching records.
- Whether the tool asks an installed Git or reads the repository itself is decided in planning. Either way, `logrun` stays a single file that also works on computers without Git.
- The previous version is the one described by specs 001 and 003, whose store has layout version 1.

**Checked while writing this specification**

- Measured with Git 2.43 on the requester's computer, with an SSD and files already in memory (median of 30). Finding the commit takes about 1 ms. Finding out the rest takes:

  | Tracked files | `modified` only | `modified` and `untracked` |
  |---------------|-----------------|----------------------------|
  | 100 | 1.2 ms | 1.3 ms |
  | 10,000 | 5.3 ms | 8.6 ms |
  | 100,000 | 34.1 ms | 72.0 ms |

  These files were tiny and in memory. Right after the computer has been started it takes longer, which was not measured.
- When Git is simply asked for the state, it rewrites an internal file of the repository and starts a program that the repository names in its settings. FR-009 and FR-010 therefore need attention during planning.
- The edge cases on submodules, other repositories inside, conflicts, empty folders and hidden new files describe how Git 2.43 behaved in a test.
- The tool so far adds 1.0 to 1.4 ms to a short command (spec 003), so about 23 ms of the allowed 25 ms are left.

**Dependencies**

- The system tests of spec 002 are finished except for the ten complete runs (task T063 there). These follow after the implementation of this feature, see SC-008.
