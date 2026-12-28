# Feature Specification: Flag to Leave Out Git Information

**Feature Branch**: `005-no-git-flag`

**Created**: 2026-12-28

**Status**: Draft

**Input**: User description: "Add a flag to logrun that disables inclusion of git info."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Leave out Git information for one run (Priority: P1)

A developer runs a command in a Git repository and does not want Git information in its record, for example because the repository is large and the command has to start at once. They put `--no-git` in front of the command. The run is recorded as usual, only without commit, `modified` and `untracked`. Other runs are not affected.

**Why this priority**: This is the request itself. [Spec 004](../004-git-commit-history/spec.md) already offers a setting that turns the lookup off (004/FR-008), but a setting is meant for a whole session and is awkward for a single command.

**Independent Test**: Run the same command in a repository with and without the flag, and compare both records.

**Acceptance Scenarios**:

1. **Given** a Git repository, **When** a command is run with `logrun --no-git <command>`, **Then** output and outcome are those of a direct run, and the record says that the lookup was turned off, without commit, `modified` and `untracked`.
2. **Given** the same repository, **When** the next command is run without the flag, **Then** its record contains the Git information as usual.
3. **Given** a repository in which looking up the information takes until its time limit, **When** a command is run with the flag, **Then** it starts without that delay.
4. **Given** a directory outside any repository, **When** a command is run with the flag, **Then** the record also says that the lookup was turned off, because nobody has looked.

---

### User Story 2 - The flag never gets in the way of the command (Priority: P2)

A developer runs commands that have options of their own, possibly one with the same name. What belongs to `logrun` and what belongs to the command stays clear: everything from the command name onward is left alone.

**Why this priority**: So far, only the first argument can be an option of `logrun`. This feature extends that rule for the first time. If it did so carelessly, commands would receive other arguments than before.

**Independent Test**: Run a command that prints its arguments, with the flag at different places, and compare what it receives.

**Acceptance Scenarios**:

1. **Given** a command with an option `--no-git` of its own, **When** it is run with `logrun <command> --no-git`, **Then** the command receives the option unchanged, and the record contains the Git information.
2. **Given** a command whose name starts with a dash, **When** it is run with `logrun --no-git -- <command>`, **Then** exactly this command is run, without Git information in the record.
3. **Given** an alias that always adds the flag, **When** the user calls it with `--help`, `--version` or the flag once more, **Then** it works as without the alias.
4. **Given** a misspelled flag such as `--no-gti`, **When** the user enters it before a command, **Then** nothing is started or recorded, the exit status is 125, and the message names the unknown option.

### Edge Cases

- **Flag without a command**: a mistake, as without the flag. Nothing is started, and the exit status is 125.
- **Flag given several times**: it has the same effect as once.
- **Flag with a value, such as `--no-git=1`**: an unknown option.
- **Flag and the setting that turns the lookup off**: they do not contradict each other. The lookup is off if one of them says so.
- **Flag and a time limit for the lookup**: the flag wins, and the time limit has no effect.
- **Flag and an invalid setting**: the setting is reported as a mistake, as without the flag.
- **Command that itself uses the tool**: the flag applies only to the run for which it was given. Passing it on would change the environment of the command, which spec 001 forbids (001/FR-002). The setting is inherited and is therefore the right means for this.
- **Program that is itself called `--no-git`**: it can be run with `logrun -- --no-git`.
- **Older version of the tool**: it does not know the flag and refuses it with status 125, without starting the command.

## Requirements *(mandatory)*

### Functional Requirements

**Effect**

- **FR-001**: The tool MUST accept the flag `--no-git` before the command name. With it, the record of this run MUST NOT contain a commit, `modified` or `untracked`.
- **FR-002**: With the flag, the tool MUST NOT look for a repository, MUST NOT read any of its files and MUST NOT start Git.
- **FR-003**: The record MUST show that the lookup was turned off, in the same way as with the setting (004/FR-005). It MUST NOT look like a run outside a repository, a failed lookup, or a run of a version without Git information.
- **FR-004**: The flag MUST apply only to the run for which it was given. It MUST NOT change the environment of the command.
- **FR-005**: The flag MUST NOT change anything else: output, outcome, messages and all other parts of the record stay the same.

**Command line**

- **FR-006**: Everything from the command name onward MUST reach the command unchanged, even if it looks like the flag (001/FR-001). `--` MUST end the options of the tool, also after the flag.
- **FR-007**: `--help` and `--version` MUST also work after the flag. Giving the flag several times MUST have the same effect as giving it once.
- **FR-008**: Any other argument before the command name that starts with a dash MUST be rejected as before: with status 125, a message that names it, and without starting or recording anything.
- **FR-009**: Every command line that was valid before MUST have the same meaning as before.

**Documentation and tests**

- **FR-010**: The help text and the documentation MUST describe the flag, say that it applies to one run only, and name the setting for a whole session and for commands that use the tool themselves.
- **FR-011**: The system tests MUST check the flag on every supported system, together with the scenarios for Git information (004/FR-015).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In each of at least 5 states of a repository (clean, modified, untracked, damaged, too large for the time limit), 100% of the runs with the flag have a complete record without Git information, and Git is never started.
- **SC-002**: With the flag, a short command takes at most 1 millisecond longer (median) in a repository with 100,000 files than outside any repository.
- **SC-003**: The comparison suite of spec 001 (001/SC-001) passes completely with the flag.
- **SC-004**: In a suite of at least 15 command lines with the flag, `--` and similar arguments at different places, the command receives exactly the intended arguments in 100% of the cases, or the mistake is reported.
- **SC-005**: A user who only knows that Git information is recorded finds out within 1 minute how to leave it out for one command, using only `logrun --help`.

## Assumptions

- The flag is called `--no-git`. It is short, says what is left out, and follows the usual form of flags that turn something off. There is no one-letter form.
- "Disable inclusion" means that the information is not looked up at all, not only that it is left out of the record. Looking it up without using it would only cost time.
- There is no opposite flag. Who has turned the lookup off by the setting can turn it on for one command with the same setting.
- Out of scope: flags for the other settings, and leaving out only a part of the Git information.
- **Dependency**: This feature builds on [spec 004](../004-git-commit-history/spec.md), which has been planned but not implemented. It can only be implemented after or together with it.
- The flag is finished before the ten complete runs of the system tests (004/SC-008). Otherwise these would have to be repeated, because the flag changes the tool again.
