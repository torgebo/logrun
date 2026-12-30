# Data Model: Transparent Command Capture

The exact layout is in [contracts/store.sql](./contracts/store.sql). This file explains what it
means and which rules apply.

## Entities

| Entity (spec) | Table | One row is |
|---------------|-------|------------|
| Run | `runs` | one use of the tool |
| Argument | `run_arguments` | one argument of a run |
| Output segment | `run_output` | up to 64 KiB of one stream |
| Store | the database file | identified by `application_id`, with its version in `user_version` |

A run has any number of arguments and segments. They are created after their run and deleted before
it.

### Text and bytes

`command`, `program_path`, `working_directory` and argument values are stored as text if they are
valid UTF-8 without zero bytes, and as a BLOB otherwise. That way `WHERE command = 'make'` works and
unusual values are still stored exactly. Output is always a BLOB.

### Git information

Each run has a row in `run_git` with the state of the repository in which it was started, unless a
version without this feature has recorded it. The row is written together with the run, before any
output is forwarded, and is not changed afterwards. Its states are described in
[the feature](../004-git-commit-history/data-model.md#states). It is deleted with its run.

### Environment variables

A run has a row in `run_environment` only if it was started with `--record-env`. It holds all variables
that the command received, as one value: a JSON object, or a BLOB if that is not possible. The row is
written together with the run, before any output is forwarded, and is not changed afterwards. Its forms
are described in [the feature](../006-record-environment/data-model.md#states). It is deleted with its
run.

### Output rules

- The bytes of a stream are its segments in `offset_bytes` order. Segments never overlap.
- `size = stored bytes + gap`, for each stream, as soon as `recording` is `complete` or `cut`.
- A gap is always one range: after the first part (64 MiB) and before the last part (1 MiB).
- `arrival_order` is exact within a stream and approximate between the two.
- `arrived_us` is precise to about 10 ms, and coarser after 8,192 segments.

## States

`recording` describes the record, `outcome` describes the command.

```text
unfinished ──► complete     everything was stored
           ├─► cut          everything required was stored, but a stream has a gap
           └─► incomplete   storage failed or was too slow
```

| `recording` | `outcome` | Meaning |
|-------------|-----------|---------|
| `unfinished` | NULL | The run is in progress, or the tool died or could not write the end of the record. |
| `complete`, `cut` | set | Final. |
| `incomplete` | set or NULL | Final. NULL if the end of the command could not be stored. |

If a run has a gap and a storage failure, it is `incomplete`. A run never returns to `unfinished`.

| `outcome` | Fields set |
|-----------|------------|
| `exited` | `exit_code` 0 to 255 |
| `killed` | `signal_number`, `signal_name` |
| `not_started` | `exit_code` 126 or 127, `start_error` |

## Life of a record

1. **Before any output is forwarded**: the run and its arguments are committed as `unfinished`.
2. **During the run**: segments are committed after 1 MiB or 250 ms, whichever comes first. A segment
   that is still being filled is saved too, and replaced as it grows.
3. **Once a stream passes its first part**: its last part is kept in memory, and changed blocks are
   saved twice per second, replacing older ones.
4. **At the end**: remaining segments, sizes, outcome and final state are committed together.
5. **Afterwards**: the oldest finished runs are deleted if the store has no room left for more.

## Deleting

- The size of the store is that of the database file and the files next to it with the endings
  `-wal`, `-shm` and `-lock`.
- Within the size limit, 1/8 (at most 256 MiB) is set aside for the log and 1/8 (at most 160 MiB) for
  the output of the next run. Runs are deleted as soon as output takes up more than the rest.
- Space of deleted runs is used again. The file only shrinks if it has become too large.
- The tool deletes whole runs in order of `run_id`: output, then arguments, then the run.
- A run is in progress if byte `run_id` of the `-lock` file is locked. The lock is taken before the
  record is committed. Such runs are never deleted.
- `run_id` values are never reused.

## Versions

- The layout version stays 1. It changes only if an older tool could no longer work with the store
  correctly. A later version of the tool then upgrades an older store in a single transaction.
- The tables `run_git` and `run_environment` have been added within version 1. If one is missing, the
  tool adds it before it records a run. That takes the same time for any number of runs. Tools that do
  not know the tables can go on using the store.
- A store with a newer version or a different `application_id` is never written to.
