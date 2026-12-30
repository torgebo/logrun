# Feature Specification: Environment Variables in Records

**Feature Branch**: `006-record-environment`

**Created**: 2026-12-30

**Status**: Draft

**Input**: User description: "Add a flag for recording env vars and log all of them in a single column if the flag is present"

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Keep the environment of a run (Priority: P1)

A developer runs a command whose result depends on environment variables, for example a build that reads `CC` and `PATH`. They put `--record-env` in front of the command. The run is recorded as usual, and the record also holds all environment variables that the command was started with, together in one column. Later they look up the value of a variable in that run.

**Why this priority**: This is the request itself. Command, arguments, folder and commit are recorded already. The environment is the largest part of the starting conditions that is still missing.

**Independent Test**: Run a command that prints its environment, with the flag. Compare what it printed with what the record holds.

**Acceptance Scenarios**:

1. **Given** any environment, **When** a command is run with `logrun --record-env <command>`, **Then** output and outcome are those of a direct run, and one column of the record holds every variable that the command received, with its exact name and value.
2. **Given** such a record, **When** the user asks for one variable, **Then** a documented query returns its value, or shows that it was not set.
3. **Given** variables whose values contain line breaks, equals signs or bytes that are not valid text, **When** a command is run with the flag, **Then** the record holds them unaltered.
4. **Given** a command that cannot be started, for example because it is not in `PATH`, **When** it is run with the flag, **Then** the record of the failed attempt holds the environment as well.
5. **Given** a command that changes its own environment while it runs, **When** it has ended, **Then** the record shows the environment from its start.

---

### User Story 2 - Nothing is recorded without being asked for (Priority: P1)

Environment variables often contain passwords and access tokens. A developer who does not use the flag can rely on none of them being recorded. A developer who does use it learns beforehand what it means, and can remove an environment from the store again.

**Why this priority**: Spec 001 left the environment out for this reason. A secret that ends up in the store unnoticed does more harm than a missing variable.

**Independent Test**: Set a variable to a value that occurs nowhere else. Run commands without the flag, and search all files of the store for it. Repeat with the flag, then follow the documentation to remove the environment.

**Acceptance Scenarios**:

1. **Given** a variable with a secret value, **When** commands that do not print it are run without the flag, **Then** its value is in none of the files of the store.
2. **Given** a run with the flag, **When** the next command is run without it, **Then** the record of that command holds no environment.
3. **Given** a record without an environment, **When** the user looks at it, **Then** they can tell this from a run whose environment was recorded but empty.
4. **Given** a user who reads the help text, **When** they find the flag, **Then** the text there says that all variables are stored as they are, including passwords and tokens.
5. **Given** a record that holds an environment, **When** the user follows the documentation to remove it, **Then** the environment is gone from that record, and everything else in it is unchanged.

---

### User Story 3 - The flag fits in with the others (Priority: P2)

A developer combines the flag with `--no-git`, uses it in an alias, or runs commands that have an option of the same name. It always does what its position on the command line says, and every command line that worked before still means the same.

**Why this priority**: A wrongly read command line can run the wrong command. The rules exist already, and the new flag has to follow them.

**Independent Test**: Run a command that prints its arguments with both flags in every order and at different places, and compare what it receives and what is recorded.

**Acceptance Scenarios**:

1. **Given** a Git repository, **When** a command is run with `--record-env` and `--no-git` in either order, **Then** the record holds the environment, and no Git information.
2. **Given** a command with an option `--record-env` of its own, **When** it is run with `logrun <command> --record-env`, **Then** the command receives the option unchanged, and no environment is recorded.
3. **Given** a command whose name starts with a dash, **When** it is run with `logrun --record-env -- <command>`, **Then** exactly this command is run, and its environment is recorded.
4. **Given** an alias that always adds the flag, **When** the user calls it with `--help`, `--version` or the flag once more, **Then** it works as without the alias.
5. **Given** a misspelled flag such as `--record-evn`, **When** the user enters it before a command, **Then** nothing is started or recorded, the exit status is 125, and the message names the unknown option.

---

### User Story 4 - Earlier records stay usable (Priority: P2)

A developer installs the new version and goes on using their existing store. All earlier records are still there, and older versions of the tool can still record into it.

**Why this priority**: The layout of the store is extended. Losing records would cost more than the new information is worth.

**Independent Test**: Fill stores with each earlier version, run one command with the new version and the flag, and compare all earlier records. Then record with the earlier version again.

**Acceptance Scenarios**:

1. **Given** a store from before or after the introduction of Git information, **When** the new version records its first run with the flag, **Then** all earlier records are unchanged, and the new one holds its environment.
2. **Given** the new version is preparing the store for environments, **When** it is forcibly killed at any moment, **Then** the store opens normally, no record is lost, and a later run completes the preparation.
3. **Given** 100 runs started at the same moment with such a store, **When** all have finished, **Then** the store has been prepared once and holds 100 more complete records.
4. **Given** a store that contains environments, **When** an earlier version records a run or deletes old runs, **Then** that works as before, and no environment of a deleted run is left behind.

---

### User Story 5 - Find out what was different (Priority: P3)

A test passed yesterday and fails today on the same commit. The developer compares the environments of both runs and sees which variables were added, removed or changed. They can also list all runs in which a variable had a certain value.

**Why this priority**: This is what the information is for. It comes last because existing database clients make it possible as soon as the information is stored.

**Independent Test**: Record two runs whose environments differ in one added, one removed and one changed variable. Using only the documentation, list exactly these three.

**Acceptance Scenarios**:

1. **Given** two runs with recorded environments, **When** the user compares them, **Then** a documented query returns exactly the variables that differ, with both values.
2. **Given** many runs, some of them with a recorded environment, **When** the user asks for the runs in which a variable had a certain value, **Then** a documented query returns exactly these.

### Edge Cases

- **Environment without any variable**: its value would be empty, which is not the same as not recorded. In practice, such a run is not recorded at all, with the same warning as before: the tool learns from a variable, usually `HOME`, where the store is.
- **Same name twice, entry without a name, or entry without an equals sign**: the system allows all of these. They are recorded as the command received them, in the same order.
- **Shell functions that a shell passes on as variables**: they are recorded like any other variable, with all their lines.
- **Shell variables that are not exported**: the command does not receive them, so they are not recorded.
- **Very large environment**: whatever the system accepts for starting a command is recorded completely, up to about 6 MiB on Linux.
- **Environment cannot be saved, for example because the disk is full**: this is a storage failure as in spec 001, with its one warning. A part of an environment is never recorded as if it were all of it.
- **Command that changes the environment for another one, such as `sudo`, `env` or a shell script**: the record holds what the command itself received, not what it passed on. `logrun --record-env env CC=clang make` shows `CC=clang` among the arguments, but not in the environment.
- **Settings of the tool, such as `LOGRUN_STORE_PATH`**: the command inherits them, so they are recorded too.
- **Command that itself uses the tool**: the flag applies only to the run for which it was given. Passing it on would change the environment of the command, which spec 001 forbids (001/FR-002).
- **Flag without a command**: a mistake, as without the flag. Nothing is started, and the exit status is 125.
- **Flag with a value, such as `--record-env=PATH`**: an unknown option. The flag records all variables, and there is no way to choose some of them.
- **Program that is itself called `--record-env`**: it can be run with `logrun -- --record-env`.
- **Run that is not recorded at all**, for example because its output cannot be captured: its environment is not recorded either. The warning is the same as before.
- **Older version of the tool**: it does not know the flag and refuses it with status 125, without starting the command.
- **Copy of the store, for example attached to a bug report**: it contains all recorded environments. The documentation shows how to remove them first.

## Requirements *(mandatory)*

### Functional Requirements

**What is recorded**

- **FR-001**: With the flag `--record-env` before the command name, the record MUST contain all environment variables that the command received at its start.
- **FR-002**: The names and values MUST be recorded unaltered and in their order, including empty values, values of several lines, bytes that are not valid text, repeated names, and entries that do not have the usual form. If the stored value represents some characters in another way, it MUST be possible to restore the exact entries from it.
- **FR-003**: All variables of a run MUST be stored together in a single column of the store, with one value per run.
- **FR-004**: The environment MUST be recorded completely, whatever its size, up to the largest one with which the system starts a command. If it cannot be stored completely, this is a storage failure (001/FR-021), and no part of it MUST be recorded.
- **FR-005**: Each record MUST show whether the environment was recorded. An empty environment MUST NOT look like one that was not recorded, or the other way round.
- **FR-006**: The environment MUST also be recorded if the command cannot be started, and it MUST be there as soon as the record exists (001/FR-015).

**Only on request**

- **FR-007**: Without the flag, the tool MUST NOT write any environment variable to the store, not even for a moment. Arguments and output are still stored as they are, whatever they contain.
- **FR-008**: The flag MUST apply only to the run for which it was given. There MUST NOT be a setting that turns it on for others.
- **FR-009**: The tool MUST NOT show recorded variables in any of its messages.
- **FR-010**: The help text and the documentation MUST say, where they describe the flag, that it stores all variables as they are, including passwords and tokens. The statements that environment variables are not recorded MUST be corrected in the documentation and in spec 001.
- **FR-011**: The documentation MUST show how to remove the environment from one record and from all records, without changing anything else in them, and how to make sure that nothing of it is left in the files of the store.

**Command line**

- **FR-012**: The flag MUST NOT change the arguments, environment, output or outcome of the command, the messages, or any other part of the record.
- **FR-013**: `--record-env` and `--no-git` MUST work together in any order. `--help` and `--version` MUST also work after them, and giving a flag several times MUST have the same effect as giving it once.
- **FR-014**: Everything from the command name onward MUST reach the command unchanged, even if it looks like the flag (001/FR-001). `--` MUST end the options of the tool, also after the flags. Any other argument before the command name that starts with a dash MUST be rejected as before.
- **FR-015**: Every command line that was valid before MUST have the same meaning as before.

**Store**

- **FR-016**: The environment MUST be stored with the run in the same store, count towards its size limit (001/FR-026), and be deleted together with the run, also if an earlier version of the tool deletes it.
- **FR-017**: The new version MUST prepare stores of all earlier versions by itself, without losing or changing any record. The time for this MUST NOT depend on the number of runs in the store. If it is interrupted at any moment, the store MUST still be usable.
- **FR-018**: Earlier versions of the tool MUST be able to go on recording into the same store. The documentation MUST say that their records contain no environment.
- **FR-019**: The layout MUST be documented, with example queries for the value of one variable in a run, for the differences between two runs, and for all runs in which a variable had a certain value. They MUST work with the usual client on all systems of spec 002 and give the right answer for unusual entries too, or the documentation MUST say for which ones they do not.
- **FR-020**: The limits on memory and waiting of spec 001 (001/FR-022, FR-024) MUST also hold with the largest possible environment.

**Tests**

- **FR-021**: The system tests of spec 002 MUST cover this feature on every supported system: a run with the flag and unusual entries, a run without it, both flags together, the documented queries, and a store of an earlier version. The rules of spec 002 apply to them.

### Key Entities

- **Environment of a run**: all variables that the command received at its start, as one value. It is either there, possibly empty, or was not recorded. Belongs to exactly one run.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In a suite of at least 15 environments, covering all edge cases above that concern their contents, the entries restored from the record are byte for byte what the command received in 100% of the cases. The suite includes an empty environment, one of more than 5 MiB, and one with a single variable of the largest size that the system allows.
- **SC-002**: After 100 runs without the flag, the value of a marked variable is found 0 times in all files of the store. After the documented removal of a recorded environment, it is found 0 times as well.
- **SC-003**: The comparison suite of spec 001 (001/SC-001) passes completely with the flag.
- **SC-004**: With an environment of up to 64 KiB, a short command with the flag takes at most 1 millisecond longer (median) than without it. Without the flag, it takes at most 1 millisecond longer than with the previous version.
- **SC-005**: With the largest possible environment, memory use stays below 64 MiB, as spec 001 demands (001/SC-005).
- **SC-006**: In a suite of at least 20 command lines with both flags, `--` and similar arguments at different places, the command receives exactly the intended arguments in 100% of the cases, or the mistake is reported.
- **SC-007**: After the new version has used a store with 1,000 runs of an earlier version, all 1,000 records are unchanged. After a forced end during the preparation, the store is usable and complete in 50 out of 50 trials. The earlier version can record into the store afterwards. This holds for the versions before and after the introduction of Git information.
- **SC-008**: The documented queries, changed only in run number, variable name and value, give the right answer in 100% of at least 10 prepared cases on every test system.
- **SC-009**: The complete system tests pass on x86_64 with the new scenarios.

## Assumptions

**Defaults chosen for this specification**

- The flag is called `--record-env`. It says what the tool does with the environment. A shorter `--env` could be mistaken for the option of other tools that sets a variable, as in `docker run --env CC=clang`. There is no one-letter form.
- "All of them" in the request means that nothing is left out, shortened or made unreadable, not even variables whose names suggest a password. A list of such names would never be complete, and would give a false sense of safety. The protection is that recording happens only on request, and that only the owner can read the store.
- "Single column" means that a run has one value with all its variables, not one row per variable. Planning has chosen a JSON object, and the plain bytes for the rare environments that are not valid text ([research.md](./research.md), R3). The column is in a table of its own (R1).
- There is no setting for a whole session. Who wants the environment in every record can use an alias. Commands that use the tool themselves would inherit a setting unnoticed, together with all secrets.
- A record does not say whether the environment is missing because the flag was not given or because an earlier version made it. Both mean that it was not recorded.
- Out of scope: choosing or hiding single variables, encrypting them, the environment at the end of a run, variables that a command passes on to others, and other starting conditions such as resource limits or the user.
- This feature does not need another ten complete runs of the system tests. Those of 30 December 2026 have shown that the results do not depend on chance, and SC-009 asks for one complete run.

**Checked while writing this specification**

- The tool already passes the environment on unaltered. This was tried with repeated names, an entry without a name, one without an equals sign, an empty one, line breaks and invalid text, and with 5.5 MB in total.
- On the requester's computer, Linux starts commands with an environment of up to 2 MiB, or 6 MiB if the size of the stack is not limited. A single entry can have 128 KiB. The environments of 78 running programs had a median of 1.9 KB and a maximum of 8 KB.
- The database of the tool may use 8 MiB of memory (limits of spec 001). An environment of 6 MiB in a single value needs more, see [research.md](./research.md), R4.

**Dependencies**

- Spec 001 assumes that environment variables are not recorded, because they often contain secrets. This feature changes that to "only on request".
- The rules for flags, for preparing the store and for older versions come from spec 004 and are extended here.
- The feature is independent of spec 005, which is planned but not built. Both start from the state after spec 004, and spec 005 does not change the layout of the store. Whichever is built second has to be tested together with the first.
