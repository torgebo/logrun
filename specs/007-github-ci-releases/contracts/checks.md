# Contract: Checks

## `tests/check`

Runs the checks for a change, on a developer's computer and on GitHub.

```text
Usage: tests/check [part...]

  style         Formatting, compiler and Clippy warnings with and without fault_injection
  tests         All tests that need no virtual machine, on this computer
  alpine        The same in a container with Alpine. Needs podman
  tools         The scripts and workflows, and the system tests' own tests. Needs Nix
  finished DIR  All tests with the finished files in DIR, for the platform of this computer
  speed DIR     Speed and memory with the finished program in DIR. Needs the computer for itself
```

- Without a part: `style`, `tests`, `alpine` and `tools`.
- Several parts run one after another. All of them run, even if one fails.
- At the end, there is one line for each part, with result and time, then the names of the failed tests.
- On GitHub, the same summary appears on the page of the run, with the processor and the versions of the
  system and of the programs that the tests start.
- `finished` and `speed` compare the files with `SHA256SUMS` in DIR first, and print the checksums.

| Status | Meaning |
|--------|---------|
| 0 | All passed |
| 1 | A check failed or could not run |
| 2 | Wrong usage |

Nothing is repeated, and nothing is left out silently. A missing program is a failure that names it.

## Workflow `check.yml`

Starts with every push to `develop` and `master`, and with every pull request. The release workflow uses
it too.

| Job | Machine | Command | Time limit |
|-----|---------|---------|------------|
| `style` | `ubuntu-24.04` | `tests/check style` | 10 min |
| `tests (x86_64)` | `ubuntu-24.04` | `tests/check tests` | 15 min |
| `tests (x86_64, Alpine)` | `ubuntu-24.04` | `tests/check alpine` | 20 min |
| `tests (aarch64)` | `ubuntu-24.04-arm` | `tests/check tests` | 15 min |
| `tools` | `ubuntu-24.04` | `tests/check tools` | 15 min |

- All jobs start at the same time and do not wait for each other. A failure does not stop the others.
- A newer change does not cancel the run of an earlier one.
- Rights: reading the project. No secrets.

## Rules for all workflows

- Every `uses:` names a full commit identifier, with the version as a comment.
- Every job has a time limit and a list of its rights.
- No step hides a failure (`continue-on-error`) or repeats a check.
- `pull_request_target` is never used: it would give changes from outside the rights of the project.
- Text from outside, such as names of branches, never becomes part of a command.
- `checkout` does not leave its access token in the folder.

`tests/style.rs` checks the first three, and `zizmor` the others.
