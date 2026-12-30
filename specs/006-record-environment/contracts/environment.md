# Contract: Environment Variables

What users of `logrun` can rely on. The table will also be in
[store.sql](../../001-command-capture/contracts/store.sql), and the limit in
[cli.md](../../001-command-capture/contracts/cli.md) and in the README. The flag is described in
[command-line.md](./command-line.md).

## Table

```sql
CREATE TABLE IF NOT EXISTS run_environment (
    run_id    INTEGER PRIMARY KEY REFERENCES runs (run_id) ON DELETE CASCADE,
    variables ANY NOT NULL -- All of them, as a JSON object, or as a BLOB if they are not text.
) STRICT;
```

`PRAGMA user_version` stays 1. A run without a row was started without `--record-env`, or by a version
without this feature.

## Value

**As a rule, a JSON object**, stored as text. It has one member for each variable, in the order in which the
command received them:

```json
{"SHELL":"/bin/bash","CC":"clang","EMPTY":"","PROMPT":"two\nlines"}
```

- There are no spaces or line breaks between the members.
- `"`, `\`, line feed, carriage return and tab are written as `\"`, `\\`, `\n`, `\r` and `\t`, other control
  characters as `\u001b`. Everything else is written as it is, in UTF-8.
- An entry without `=` has the value `null`. An entry that begins with `=` has an empty name. If a name
  occurs twice, the object contains it twice. Most programs then use the first one.
- Without any variable, the value would be `{}`. At present, such a run is not recorded, because the tool
  learns from a variable, usually `HOME`, where the store is.

**Otherwise a BLOB**, with the entries as they are, for example `CC=clang`, each followed by a zero byte.
This is the format of `/proc/PID/environ` and of `env -0`. It is used only in these cases:

- An entry contains bytes that are not valid UTF-8.
- The JSON object would have more than 8 MiB.

## Behaviour

- Without the flag, no variable is written to the store, not even for a moment. Arguments and output are
  stored as before, whatever they contain.
- Nothing is left out or hidden. **Passwords and tokens are stored as they are.** Only your user can read
  the store.
- The environment is that of the command itself at its start. What the command changes, or passes on to
  other programs, is not recorded.
- It is also recorded if the command could not be started.
- Output, exit status and environment of the command stay the same, and there are no additional messages.

## Limit

| Limit | Value | When reached |
|-------|-------|--------------|
| Environment variables of a run | 8 MiB, or 1,000,000 variables | JSON that is longer is replaced by the plain bytes. If those are longer too, the run is not recorded, with a warning. Linux accepts at most 6 MiB. |

The message is `logrun: warning: run not recorded: the environment is too large`.

The memory of the database, usually at most 8 MiB, can grow by the size of the value while it is being
stored.

## Queries for the README

**A variable** of run 42. Without the last condition, you see all of them. No line means that it was not
set:

```sql
SELECT key, value
FROM run_environment, json_each(variables)
WHERE run_id = 42 AND key = 'CC';
```

**What differs** between the environments of runs 41 and 42:

```sql
SELECT key, max(CASE run_id WHEN 41 THEN value END) AS run_41,
       max(CASE run_id WHEN 42 THEN value END) AS run_42
FROM run_environment, json_each(variables)
WHERE run_id IN (41, 42)
GROUP BY key
HAVING run_41 IS NOT run_42;
```

A variable that was not set is NULL. `sqlite3` shows NULL and an empty value in the same way, unless you
enter `.nullvalue NULL` first.

**Runs in which `CC` was `clang`**:

```sql
SELECT run_id, command, outcome, exit_code
FROM runs JOIN run_environment USING (run_id)
WHERE iif(typeof(variables) = 'text', json_extract(variables, '$."CC"'), NULL) = 'clang'
ORDER BY run_id;
```

What they do not cover:

- "malformed JSON" in the first two means that the environment contains bytes that are not text, or is
  unusually large. To see it, save it to a file and replace the zero bytes:
  `SELECT writefile('environment', variables) FROM run_environment WHERE run_id = 42;`, then
  `tr '\0' '\n' <environment`. This file can contain secrets too, so it has to be deleted afterwards. The
  third query skips such runs.
- If a name occurs twice in an environment, the first query shows both, the second compares only the larger
  value, and the third uses the first.
- An entry without `=` looks like a variable that was not set in the second and third query.

## Removing environments

From one run, or from all if you leave out the condition. Everything else in the record stays:

```sql
DELETE FROM run_environment WHERE run_id = 42;
```

Deleted values can remain in the files until something else is written there. To make sure that nothing is
left, for example before you pass the store on, run this while no `logrun` is running:

```sql
VACUUM;
PRAGMA wal_checkpoint(TRUNCATE);
```

The answer has to be `0|0|0`. This writes the whole store again and needs up to twice its size as free
space.

If you delete a run yourself, `DELETE FROM run_environment WHERE run_id = 42;` is added to the documented
commands.
