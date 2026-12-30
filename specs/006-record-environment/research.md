# Research: Environment Variables in Records

All measurements were made on 30 December 2026 on the requester's computer (x86_64, SSD, Linux 7.0). The
prototype is the present program with about 200 changed lines. It is not part of the project.

## R1: A table of its own with a single column for the variables

**Decision**: A new table `run_environment` with one row for each run that was started with `--record-env`.
Besides `run_id`, it has the single column `variables`, which holds all variables as one value. A run
without a row has no recorded environment. The layout version stays 1.

**Rationale**:

- A new column in `runs` makes SQLite check the whole table, as already seen for spec 004 (004/R6):

  | Store with a million runs | Time |
  |---------------------------|------|
  | One new column in `runs` | 1.3 s |
  | New table `run_environment` | 2 ms |

  The time would grow with the store, which FR-017 forbids.
- "No row" and "empty value" cannot be confused (FR-005), and runs without the flag cost nothing.
- Queries on `runs` do not have to read past values of several kilobytes.

**Tried with the prototype**:

- Stores of both earlier versions, without and with `run_git`. 100 first runs at the same time prepared each
  of them once. All 101 runs were there afterwards, 100 of them with an environment.
- The version before used a store with environments. It recorded as usual and deleted the oldest 59 runs. Of
  their environments, none was left (`ON DELETE CASCADE`).

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| A column in `runs` | See above |
| A column in `run_git` | The same check, though faster. The environment has nothing to do with Git |
| One row for each variable | The request asks for a single column. It would also be about 90 rows per run |

## R2: How the table gets into stores that exist

**Decision**: Both tables that were added later are created with `CREATE TABLE IF NOT EXISTS`. When the tool
opens a store that lacks one of them, it runs the end of `store.sql`, from `run_git` on, in one transaction.

**Rationale**: One procedure covers stores of both earlier versions, and also one in which somebody
deleted a table. SQLite does not keep the words `IF NOT EXISTS`, so the layout is the same in new and in
prepared stores. This was compared. Both tables are looked for with one query, as before, so each run
pays nothing more.

The table is created whether or not the flag is used. Otherwise the documented queries would fail with "no
such table" in a store without any environment.

## R3: JSON, and the plain bytes if that is not possible

**Decision**: `variables` holds a JSON object as text: `{"PATH":"/usr/bin","CC":"clang"}`. The names are in
the order in which the command received them. In two cases the value is a BLOB with the unchanged entries
instead, each followed by a zero byte, as in `/proc/PID/environ`:

- An entry contains bytes that are not valid UTF-8. JSON cannot express them.
- The JSON would be longer than 8 MiB (R4).

| Entry | In the JSON object |
|-------|--------------------|
| `NAME=value` | `"NAME":"value"`, split at the first `=` |
| `NAME=` | `"NAME":""` |
| The same name twice | Both, in their order |
| `text` without `=` | `"text":null` |
| `=value` | `"":"value"` |
| An empty entry | `"":null` |

**Rationale**:

- The value can be read as it is, in any client. The functions for JSON are part of SQLite, so each
  documented query is short.
- Nothing gets lost: the entries can be restored from the value byte for byte. With the prototype, this was
  the case for 12 unusual entries, for 131,072 bytes in one entry, for 390,000 entries, and for 5.9 MB in
  total.
- "Text if possible, otherwise a BLOB" is the rule that the store already follows for arguments and folders.

**Tried on all test systems** with their own `sqlite3`, versions 3.37 to 3.54: the queries of
[environment.md](./contracts/environment.md#queries-for-the-readme) gave the right answers on 10 of 11
systems, with unusual entries too. On AlmaLinux 8, version 3.26 cannot open the store at all. That is the
reason why C22 is already excluded there.

**Alternatives considered**:

| Alternative | Why not |
|-------------|---------|
| Always the plain bytes | Simplest to write, but `sqlite3` shows only the first variable, and each query has to take the value apart |
| One line for each variable, as `env` prints them | Not clear for values of several lines |
| JSON, with other bytes as `\udcff` and the like | One form for everything. Some programs reject the whole value then, and 6 MiB could become 36 MiB |
| A list of texts such as `["CC=clang"]` | Names and values would have to be taken apart in each query |
| A view that shows one row for each variable | SQLite would work through all environments for each query, because it cannot limit such a view to one run |

**Consequences**:

- `json_extract` and `json_each` fail with "malformed JSON" for a BLOB. Queries over many runs therefore
  check the type first. For a single run, the documentation says what the message means.
- If a name occurs twice, most programs use the first value, but some JSON readers use the last. Shells
  do not create such environments. The documentation mentions it.
- `->>` needs SQLite 3.38, and Ubuntu 22.04 has 3.37. The documentation uses `json_extract`.

## R4: Memory for large environments

**Decision**: The value may have at most 8 MiB. While the tool stores it, SQLite may use that much memory
in addition to its usual 8 MiB. Afterwards, the usual limit applies again, and the tool gives the memory
for the value back.

**Rationale**: Linux accepts at most 6 MiB of arguments and environment, including 8 bytes for each entry.

- Plain bytes therefore always fit, and so does JSON if it does not get longer than that. It only does if
  the environment consists mainly of quotation marks or control characters. The plain bytes are used
  then.
- SQLite needs a second copy of the value and about 2 MB for its cache. Without more memory, a value of
  5.5 MB still worked. With 8.0 MB, the run was not recorded, because "the database reached its memory
  limit".

**Measured** (largest memory use of the tool):

| Environment | Version before | Without the flag | With the flag | Later in the run |
|-------------|----------------|------------------|---------------|------------------|
| 80 variables, 5 KB | 2.9 MiB | 3.0 MiB | 3.1 MiB | 3.1 MiB |
| 5,900 variables, 5.6 MiB | 8.6 MiB | 8.7 MiB | 21.8 MiB | 10.8 MiB |
| 390,000 variables of a few bytes | 8.4 MiB | 8.5 MiB | 18.4 MiB | 10.6 MiB |
| 3,900 variables, 7.4 MiB as JSON | 6.7 MiB | 6.8 MiB | 21.7 MiB | 7.2 MiB |

With 40 MiB of output on each stream and the largest last parts, a development build used up to 52 MiB.

The value exists only until the record has been created. The memory for the last part of the output is
needed only after that. Both together therefore stay far below 64 MiB.

**If the limit is reached all the same**, for example because a later kernel accepts more, this is a storage
failure: the run is not recorded, and there is one warning (FR-004).

**Alternatives considered**: Writing the value in pieces (`sqlite3_blob_write`) needs no additional
memory, but only works for a BLOB. JSON would not be possible.

## R5: What is recorded, and when

**Decision**: The tool reads the list of variables that it passes on to the command, before it starts the
command, and prepares the value then. The storage thread writes it in the transaction that creates the run.

**Rationale**:

- It is the same list in memory, and nothing in the tool changes it, so record and command cannot differ.
- The function of the standard library leaves out entries without `=`, so it cannot be used.
- After the start of the command, the tool may not allocate memory (Principle III).
- Run and environment exist together or not at all, before any output is forwarded (FR-004, FR-006).

**Measured** for the whole run of `true` (median, 600 runs in turns, 30 for the last row):

| Environment | Version before | Without the flag | With the flag |
|-------------|----------------|------------------|---------------|
| 5 KB | 2.37 ms | 2.33 ms | 2.37 ms |
| 64 KiB | 3.19 ms | 3.16 ms | 3.55 ms |
| 1.5 MiB | – | 21.4 ms | 30.3 ms |

SC-004 allows 1 ms. Differences of less than 0.1 ms are within the usual variation.

## R6: Reading the command line

**Decision**: The arguments before the command are read from left to right as long as they are one of the
two flags. Order and number do not matter. What follows is read as before (004/R10).

**Rationale**: It is the present rule with a second word. All command lines without `--record-env` keep
their meaning (FR-015). The test that compares all short command lines with an independent statement of
the rule gets the new word.

**The flag in other places**:

- After the command name, it belongs to the command.
- `--record-env=PATH` is an unknown option.
- `--record-env PATH make` starts a program called `PATH`. That cannot be told apart from a real name.
  The run usually ends with status 127, and the message names `PATH`.

## R7: Removing an environment

**Decision**: The documentation shows two steps:

1. `DELETE FROM run_environment WHERE run_id = 42;`, or without a condition for all runs. This is quick and
   enough for queries.
2. `VACUUM; PRAGMA wal_checkpoint(TRUNCATE);` while no `logrun` is running, if nothing may be left in the
   files.

**Rationale**: SQLite does not always overwrite what it deletes, and it moves rows around while a store
is in use. A search for a marked value in the files showed:

| After | Found in the files |
|-------|--------------------|
| Deletion alone | Still there |
| Deletion with `PRAGMA secure_delete = ON`, then emptying the log | One copy left in 2 of 3 stores that had been in use for a while |
| `VACUUM`, then emptying the log | Never |

`VACUUM` writes the whole store again. With a large store, this takes a while and needs up to twice its size
as free space.

**Alternatives considered**: Turning on `secure_delete` in the tool costs time in each run that deletes
output, and it still leaves older copies.

## R8: Tests

**Decision**:

- `tests/environment.rs` is new. Unusual entries need a small Python script that starts the tool, because
  the standard library of Rust cannot pass them on. Python is already needed for other tests.
- One new scenario, C32, records unusual entries on every system.
- C22 gets a part with the new queries. C30 gets the flag for half of its 100 runs.

**Exclusion**, approved by the requester on 30 December 2026: The new part of C22 does not run on AlmaLinux 8,
for the same reason as the other three (R3). C32 does not need the supplier's client and runs there.

One complete run on x86_64 is enough (SC-009).

**Result** on 30 December 2026: The complete run on x86_64 took 26 minutes. 340 of 341 passed, and one is
the approved exclusion of C22 on AlmaLinux 8. C22, C30 and C32 passed on both emulated aarch64 systems. In
C30, about 80 of the 100 runs at once reached a time limit of the tool there, as before this feature, and
reported it. `tests/system/check_detection` found all eight broken versions.
