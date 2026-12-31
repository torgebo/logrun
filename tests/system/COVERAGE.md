# System Tests: Requirements and Scenarios

Created by `tests/system/run --coverage`. Do not edit.

## Requirements

| Requirement | Checked by |
|-------------|------------|
| 001/FR-001 | C21 |
| 001/FR-002 | C13, C25, C27 |
| 001/FR-003 | C09, C18, C21, C25 |
| 001/FR-004 | C08, C09, C13, C14, C18, C25, C26 |
| 001/FR-005 | C13, C17, C19 |
| 001/FR-006 | C09, C10, C11 |
| 001/FR-007 | C13 |
| 001/FR-008 | Waiting for background output hardly depends on the system. Checked by `tests/signals.rs` and `tests/limits.rs`. |
| 001/FR-009 | C11, C12, C18 |
| 001/FR-010 | C25 |
| 001/FR-011 | Settings hardly depend on the system. Checked by the unit tests of `src/settings.rs`. |
| 001/FR-012 | C10, C17, C25 |
| 001/FR-013 | C20, C21, C25, C26 |
| 001/FR-014 | C21, C25 |
| 001/FR-015 | C08 |
| 001/FR-016 | Cutting long output hardly depends on the system. Checked by `tests/limits.rs`. |
| 001/FR-017 | C01, C03, C04, C05 |
| 001/FR-018 | C06, C15, C16 |
| 001/FR-019 | C15 |
| 001/FR-020 | C06, C07, C24, C30 |
| 001/FR-021 | C01, C02, C03, C16, C18, C19 |
| 001/FR-022 | C04, C28 |
| 001/FR-023 | C22, C23 |
| 001/FR-024 | C19, C24 |
| 001/FR-025 | C19 |
| 001/FR-026 | C28 |
| 003/FR-001 | C25, C27 |
| 003/FR-002 | C25 |
| 003/FR-003 | C05 |
| 003/FR-004 | C23, C25 |
| 003/FR-005 | A check of the build, not of the running program. `tests/portability.rs`. |
| 003/FR-006 | C26, C27 |
| 003/FR-007 | C26 |
| 003/FR-008 | C02, C03 |
| 003/FR-009 | The version with glibc was never published and does not start on several of the systems. Spec 003 has checked this with 202 runs. |
| 004/FR-001 | C29 |
| 004/FR-002 | C29 |
| 004/FR-003 | C29 |
| 004/FR-004 | The order of the steps does not depend on the system. `tests/git.rs`. |
| 004/FR-005 | C29, C31 |
| 004/FR-006 | What is recorded does not depend on the system. `tests/git.rs` searches the whole store. |
| 004/FR-007 | C29 |
| 004/FR-008 | C31 |
| 004/FR-009 | C29 |
| 004/FR-010 | C18, C29 |
| 004/FR-011 | Limits of the program itself. `tests/limits.rs` and `tests/performance.rs`. |
| 004/FR-012 | C22 |
| 004/FR-013 | C30 |
| 004/FR-014 | The store is the same file on all systems. `tests/shared_store.rs`. |
| 004/FR-015 | C29 |
| 004/FR-016 | C29 |
| 004/FR-017 | C29 |
| 004/FR-018 | Reading the arguments does not depend on the system. `src/invocation.rs` and `tests/forwarding.rs`. |
| 004/FR-019 | The same. `src/invocation.rs` and `tests/forwarding.rs`. |
| 004/FR-020 | The same. `src/invocation.rs` compares all short command lines. |
| 004/FR-021 | The documentation is the same for all systems. `tests/limits.rs` compares it with the program. |
| 006/FR-001 | C32 |
| 006/FR-002 | C32 |
| 006/FR-003 | The layout is the same on all systems. `tests/store_contract.rs`. |
| 006/FR-004 | Limits of the program itself. `tests/environment.rs` stores the largest environments, and `tests/storage_faults.rs` lets each step fail. |
| 006/FR-005 | C32 |
| 006/FR-006 | The order of the steps does not depend on the system. `tests/environment.rs`. |
| 006/FR-007 | C32 |
| 006/FR-008 | C32 |
| 006/FR-009 | Messages are the same on all systems. `tests/environment.rs` searches them. |
| 006/FR-010 | The documentation is the same for all systems. `src/invocation.rs` compares the help text with the contract. |
| 006/FR-011 | C22 |
| 006/FR-012 | C32 |
| 006/FR-013 | C32 |
| 006/FR-014 | Reading the arguments does not depend on the system. `src/invocation.rs` and `tests/forwarding.rs`. |
| 006/FR-015 | The same. `src/invocation.rs` compares all short command lines. |
| 006/FR-016 | The store is the same file on all systems. `tests/environment.rs` and `tests/shared_store.rs`. |
| 006/FR-017 | C30 |
| 006/FR-018 | The same. `tests/shared_store.rs`. |
| 006/FR-019 | C22 |
| 006/FR-020 | Limits of the program itself. `tests/limits.rs`. |
| 006/FR-021 | C32 |
| 008/FR-001 | C33 |
| 008/FR-002 | C33 |
| 008/FR-003 | C33 |
| 008/FR-004 | C11 |
| 008/FR-005 | C33 |
| 008/FR-006 | C11 |
| 008/FR-007 | Needs a fault in the tool. `tests/storage_faults.rs` causes them. |
| 008/FR-008 | The order of the steps does not depend on the system. `tests/signals.rs`. |
| 008/FR-009 | C33 |
| 008/FR-010 | Limits of the program itself. `tests/performance.rs` and `tests/limits.rs`. All other scenarios check that output and record stay the same. |
| 008/FR-011 | The documentation is the same for all systems. `tests/limits.rs` compares README and contract. |
| 008/FR-012 | The same. |
| 008/FR-013 | The documentation is the same for all systems. Checked by review. |
| 008/FR-014 | C33 |

Every scenario that compares a command with a direct run also checks 001/FR-003, 001/FR-004, 001/FR-010, 001/FR-012, 001/FR-013, 001/FR-014, 001/FR-017, 001/FR-021, 001/FR-023.

## Scenarios

| Scenario | Parts |
|----------|-------|
| C01 full disk | full disk, full quota |
| C02 store cannot be written | read-only disk, folder of the administrator |
| C03 disk errors | errors during a run |
| C04 disk hangs | for 2 seconds, for 15 seconds |
| C05 power failure | power failure during a run |
| C06 file systems | default file system, in memory |
| C07 100 runs at once | 100 runs |
| C08 out of memory | command is killed, tool is killed |
| C09 services | ends, status 3, stopped, stopped, only main process |
| C10 login is cut off | connection is cut |
| C11 terminals | remote login, terminal multiplexer, system console |
| C12 pager and editors | less, vi, nano |
| C13 shells | exit codes and pipelines, loop with Ctrl-C |
| C14 crash dumps | one dump |
| C15 two users | everything is readable by others |
| C16 other accounts | administrator for a user, account without a home |
| C17 program without permission | file system with noexec |
| C18 containers | podman, repository in podman, without devices |
| C19 limits | few open files, no more processes, little memory |
| C20 clock is changed | forward, back |
| C21 bytes that are not text | three language settings |
| C22 queries of the README | failed runs, output, arguments and deletion, runs of a commit, environments |
| C23 store from another system | there and back |
| C24 large pages | pages of 64 KiB |
| C25 basic scenario | standard installation, nothing but the tool |
| C26 every signal | signals 1 to 64, blocked signals |
| C27 preloaded library | library of the system |
| C28 very slow disk | store at its limit |
| C29 Git repositories | states, no repository, no Git, submodule, repository of another user, named programs, restricted service, flag --no-git |
| C30 store of an earlier version | 100 runs, one is killed |
| C31 repository on a stopped disk | disk stops before the run |
| C32 environment variables | as usual, unusual entries, bytes that are not text, without the flag, both flags |
| C33 signals from others | signals 1 to 64, from outside a container, ignored at the start |

## Exclusions

| Scenario | Part | System | Reason | Approved |
|----------|------|--------|--------|----------|
| C22 | failed runs | almalinux-8 | the supplier's sqlite3 3.26 cannot open the store. The README asks for 3.37 | 2026-12-28 |
| C22 | output, arguments and deletion | almalinux-8 | the supplier's sqlite3 3.26 cannot open the store. The README asks for 3.37 | 2026-12-28 |
| C22 | runs of a commit | almalinux-8 | the supplier's sqlite3 3.26 cannot open the store. The README asks for 3.37 | 2026-12-28 |
| C22 | environments | almalinux-8 | the supplier's sqlite3 3.26 cannot open the store. The README asks for 3.37 | 2026-12-30 |
