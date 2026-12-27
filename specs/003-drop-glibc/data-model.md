# Data Model: Linux Support Without glibc

**Plan**: [plan.md](./plan.md)

The store does not change. Its tables, settings and rules stay as in spec 001
([data-model.md](../001-command-capture/data-model.md),
[store.sql](../001-command-capture/contracts/store.sql)). There is no conversion and no new version
number, because both variants contain the same SQLite and write the same format (FR-009).

This page describes values whose origin changes, so that they no longer depend on the C library.

## Values in the record

| Column of `runs` | Rule | Change |
|------------------|------|--------|
| `signal_number` | 1 to 64, as the kernel numbers them | None |
| `signal_name` | From the tool's own table: `SIGHUP` for 1 to `SIGSYS` for 31, `SIG32`, `SIG33`, `SIGRTMIN` for 34 to `SIGRTMAX` for 64 | None. The names follow glibc, although musl calls 35 `SIGRTMIN` (FR-007). |
| `start_error` | Text for people. `cannot be executed: ` is followed by a description or by `system error <number>` | The description may be worded differently (FR-008). Old records stay as they are. |

Queries should use `signal_number` and `outcome`, not `start_error`, because its wording can differ
between versions.

## Values inside the program

### Signal mask

The set of signals that a thread has blocked, as a `u64`. Bit `n - 1` stands for signal `n`.

- All 64 signals can be represented, including those that the C library reserves.
- The mask that the tool finds when it starts is read once, before the first signal handler is
  installed, and does not change afterwards.
- The command starts with exactly this mask. If the tool replaces itself with the command, the same
  applies.

### Error description

| System knows the number | Text |
|-------------------------|------|
| Yes | The description of the C library |
| No | `system error <number>` |

The number counts as unknown if its description is the same as that of 4095, which the kernel reserves
and does not use.

### State of the allocator

| State | Allocation in project code | Next state |
|-------|----------------------------|------------|
| Startup | Allowed | Running, once the command has started |
| Running | Stops the tool with a diagnostic | Stopping, if an assertion fails or memory is allocated |
| Stopping | Allowed | None: the tool ends |

New: a failed assertion leads to "Stopping" before its message is put together, not only afterwards
([research.md](./research.md), R6).
