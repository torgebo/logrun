# Data Model: Environment Variables in Records

The table and the form of its value are defined in [contracts/environment.md](./contracts/environment.md).
The other tables stay as described in [spec 001](../001-command-capture/data-model.md) and
[spec 004](../004-git-commit-history/data-model.md).

## Entities

| Entity (spec) | Stored as |
|---------------|-----------|
| Environment of a run | One row of `run_environment`, with the same `run_id` as its run and all variables in the column `variables` |

A run has at most one row. It is created in the same transaction as the run, before any output is forwarded,
and the tool never changes it. It is deleted together with its run.

## States

| What happened | Row | `variables` |
|---------------|-----|-------------|
| Run with `--record-env` | yes | JSON object as text |
| The same, with bytes that are not valid text, or with JSON of more than 8 MiB | yes | BLOB with the unchanged entries |
| The same, without any variable. This cannot happen at present, because the tool learns from a variable where the store is | yes | `{}` |
| Run without the flag | no | – |
| Recorded by an earlier version | no | – |
| Environment was removed by the user | no | – |

The last three cannot be told apart, and the specification does not ask for it.

## Rules

- The value describes what the command received when it was started, including the settings of `logrun` and
  the variables that the shell adds, such as `_`.
- The entries can be restored from the value byte for byte and in their order.
- An environment is stored completely or not at all. If it cannot be stored, the run is not recorded either,
  and there is one warning.
- The value counts towards the size limit of the store like everything else.
- The flag itself is not recorded as an argument. Whether there is a row says enough.

## Life of the information

1. The tool reads its arguments and settings, finds the program, and looks up the Git information.
2. With the flag, it turns the list of variables into the value. Nothing else in the tool sees it.
3. It starts the command with the same list.
4. The storage thread creates the run, its arguments, the row of `run_git` and the row of
   `run_environment` in one transaction. Then it gives the memory for the value back.

## Versions

- The layout version stays 1, because earlier versions can go on using the store.
- When the tool opens a store without `run_git` or `run_environment`, it creates what is missing in one
  transaction. If several runs do this at the same time, the first one creates it, and the others find it
  there.
- When an earlier version deletes a run, SQLite deletes its environment as well.
