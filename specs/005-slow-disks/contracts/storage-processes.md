# Contract: What Users Notice

This page lists everything that changes for users. When the feature is implemented, it is carried over to
[cli.md](../../001-command-capture/contracts/cli.md) and the README, which remain the only full
description.

## Processes

| Name in the list of processes | What it is | How long |
|-------------------------------|------------|----------|
| `logrun COMMAND…` | The tool | As long as the command |
| `logrun COMMAND…`, a second one | Saves the output of this run | Usually ends with the tool. On a slow disk, until the save in progress is finished |
| `logrun-merge STORE` | Brings saved output to its final place in the store. At most one per store | Usually less than a second. On a slow disk, as long as the disk needs, at most 1 hour |

- After the prompt has come back, none of them has a connection to the terminal, to the input or output
  of the command, or to its working directory. None of them shows a message.
- They may be ended at any time, also with SIGKILL. The store stays usable. The next run continues the
  work.
- If a disk does not answer at all, not even SIGKILL ends them before the disk is back. That is a rule of
  the operating system.
- A service manager or container that ends all processes of a service also ends these.
- `logrun-merge` is the same program file. The name is reserved: started under this name, the program
  only merges the store that is given as its argument.

## Time

| Promise | Before | Now |
|---------|--------|-----|
| All waiting for storage is at most `LOGRUN_STORAGE_WAIT_MS_MAX` (default 5 seconds) | Not on a slow or hanging disk | Always |
| Looking for a failed disk at the end of a run | Only if the log happened to be merged | For runs of at least 0.1 seconds. Adds at most a tenth of the duration, at most 1 second, and usually a few milliseconds |

## Messages

Two existing messages appear where they were missing or came late, and there is one new reason:

| Message | When |
|---------|------|
| `logrun: warning: record N is incomplete: the disk failed to save data` | Now on all systems if the disk has failed during the run, also after little output |
| `logrun: warning: record N is incomplete: storage held the command up for more than 5000 ms` | As before, but the tool ends at the same time |
| `logrun: warning: record N is incomplete: the process that saves has ended` | New. The storage process was ended by force during the run |

## Known limits

Removed:

- "If the disk of the store hangs, or is so slow that saving takes longer than the 5 seconds for storage,
  the tool ends only when the save in progress is finished. …"
- "When several commands in a row print a lot without a pause in between, the end of one of them can take
  a few seconds longer, because the log has to be merged."
- "If the disk of the store fails during a run, there may be no warning, and the record can be lost. …" What
  is left of it is the second point below.

New or changed:

- On a very slow disk, a run may not be recorded although it prints little, because the operating system
  makes it wait for the data of other runs. There is a warning.
- If the disk fails so late that the operating system does not know of it at the end of a run, or if the
  run takes less than 0.1 seconds, this run shows no warning. If the store cannot be used any more, the
  next one does.
- If the disk is so slow that there is no time for cleaning up, the store can be larger than its limit
  until the work has been completed in the background.
