# Data Model: Slow and Failing Disks

The layout of the store does not change (FR-012). This page describes what exists beside it while the
tool runs, and for how long.

## Processes

| Process | Started by | When | Ends |
|---------|------------|------|------|
| Tool | user | always | when the command has ended and its output is forwarded, at most 5 seconds of waiting later |
| Storage process | tool, by `fork` | for each run that is recorded | after its work. If the tool has ended before: after the save in progress |
| Merging process `logrun-merge` | storage process, as a new program | if the log is larger than 4 MiB after a run or in a pause of its output | when the log is empty, after 1 hour, after a failure, or at once if another one is at work |

## States of a storage process

```text
opening ─► recording ─► completed ─► checking ─► tidying ─► ended
   │           │                        │
   └───────────┴──────► given up ◄──────┘
```

| State | Meaning | What the tool does |
|-------|---------|--------------------|
| opening | Opens the store and creates the record | Holds the output back, for at most 5 seconds |
| recording | Saves output, starts a merge if necessary | Forwards the output |
| completed | The record is `complete` or `cut` | – |
| checking | Syncs the log, if the run took at least 100 ms | Waits for at most a tenth of the duration of the run, at most 1 second |
| tidying | Deletes old runs, starts a merge if necessary | Waits within what is left of the 5 seconds |
| given up | Storage failed or took too long. Marks the record as `incomplete` | Shows one warning |

- The tool goes from every state to its own end without the consent of the storage process.
- If the tool has gone, no new state begins except `given up`, with a single attempt to mark the record.
  Exceptions: `tidying` is completed, because the store would otherwise stay above its limit.
- "The tool has gone" means: it has said so in the shared memory, or it is no longer the parent.

## Shared memory

| Content | Size | Written by |
|---------|------|------------|
| Queue for output | 8 MiB and 4,096 entries, as before | tool |
| Requests: finish, flush, stop | one of each | tool |
| Answers, such as `Recorded` and `Finished` | 8, as before | storage process |
| `Checked`, a new answer | – | storage process |
| Lock and wake-up call | – | both |

Rules:

- The lock is only held to copy at most one segment, as before. It reports the death of its holder.
- After such a report, nothing in the queue counts any more. The tool gives the recording up.
- Both processes assert the same limits for each entry, one before writing and one after reading.

## Locks in the lock file

| Byte | Held by | Meaning |
|------|---------|---------|
| 0 | the process that waits for the disk: `logrun-merge`, or a storage process while checking | At most one per store waits for the disk on purpose |
| run ID, from 1 | storage process of this run | The run is in progress, as before. Earlier versions see the same |

The system releases all of them, however their holder ends.

## Limits

| Constant | Value | When reached |
|----------|-------|--------------|
| `LOG_SIZE_BYTES_IDLE_MAX` | 4 MiB, as before | A merge is started |
| `LOG_SIZE_BYTES_BUSY_MAX` | 256 MiB, as before | Saving stops until the merge has caught up. This counts as waiting for storage |
| `LOG_SIZE_BYTES_EASY_MAX`, `LOG_MERGE_MS_PER_MIB` | dropped | – |
| `MERGE_STEP_BYTES_MIN`, `MERGE_STEP_BYTES_MAX` | 64 KiB, 8 MiB | The step does not get smaller or larger |
| `MERGE_STEP_MS_MIN`, `MERGE_STEP_MS_MAX` | 50, 200 | The next step is twice or half as long |
| `MERGE_REST_BYTES_MAX` | 1 MiB | With this or less, the log is emptied. Otherwise, another pass |
| `MERGE_DURATION_S_MAX` | 3,600 | The merge ends at the next step. The next run starts it again |
| `CHECK_RUN_MS_MIN` | 100 | Shorter runs are not checked |
| `CHECK_WAIT_SHARE`, `CHECK_WAIT_MS_MAX` | 1/10 of the run, 1,000 | The tool ends without knowing the answer |
| `TOOL_CHECK_INTERVAL_MS` | 1,000 | The storage process looks whether the tool is still there |
