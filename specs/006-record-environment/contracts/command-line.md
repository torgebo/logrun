# Contract: Command Line

How `logrun` is called, with the flag that records environment variables. This will also be in
[cli.md](../../001-command-capture/contracts/cli.md) and in the README. The rules for `--no-git` are
those of [spec 004](../../004-git-commit-history/contracts/command-line.md). The help text here replaces
the one there.

## Usage

```text
logrun [--no-git] [--record-env] [--] <command> [argument...]
logrun --help
logrun --version
```

- Options of the tool come before the command name, in any order. Everything from the command name onward
  goes to the command unchanged.
- `--record-env` stores all environment variables that the command receives, see
  [environment.md](./environment.md). Given several times, it has the same effect as once.
- `--` ends the options of the tool. It is needed if the name of the command starts with a dash.
- `--help` and `--version` also work after the flags. What follows them is ignored, as before.
- Any other argument before the command name that starts with a dash is an error with status 125.

The flag applies to one run only. If the command uses `logrun` itself, those runs are not affected. There is
no setting that turns it on for all runs. An alias can do that: `alias logrun='logrun --record-env'`.

## Examples

| Command line | What runs | Environment | Git information |
|--------------|-----------|-------------|-----------------|
| `logrun make` | `make` | no | yes |
| `logrun --record-env make` | `make` | yes | yes |
| `logrun --record-env --record-env make` | `make` | yes | yes |
| `logrun --no-git --record-env make` | `make` | yes | no |
| `logrun --record-env --no-git make` | `make` | yes | no |
| `logrun --record-env --no-git --record-env make` | `make` | yes | no |
| `logrun make --record-env` | `make --record-env` | no | yes |
| `logrun --no-git make --record-env` | `make --record-env` | no | no |
| `logrun --record-env make --no-git` | `make --no-git` | yes | yes |
| `logrun --record-env -- make` | `make` | yes | yes |
| `logrun --record-env -- -tool x` | `-tool x` | yes | yes |
| `logrun --record-env -- --record-env` | the program `--record-env` | yes | yes |
| `logrun --record-env -- --no-git` | the program `--no-git` | yes | yes |
| `logrun -- --record-env make` | the program `--record-env` with the argument `make` | no | yes |
| `logrun --record-env PATH make` | the program `PATH` with the argument `make` | yes | yes |
| `logrun --record-env --help` | nothing, shows the help | – | – |
| `logrun --no-git --record-env --version` | nothing, shows the version | – | – |

## Mistakes

All of these end with status 125. Nothing is started or recorded.

| Command line | Message |
|--------------|---------|
| `logrun --record-env` | `logrun: no command given; see 'logrun --help'` |
| `logrun --record-env --` | `logrun: no command given; see 'logrun --help'` |
| `logrun --record-evn make` | `logrun: unknown option '--record-evn'; see 'logrun --help'` |
| `logrun --record-env=PATH make` | `logrun: unknown option '--record-env=PATH'; see 'logrun --help'` |
| `logrun --env make` | `logrun: unknown option '--env'; see 'logrun --help'` |
| `logrun --record-env -x make` | `logrun: unknown option '-x'; see 'logrun --help'` |

Versions without this feature report `--record-env` as an unknown option in the same way.

## Help text

The beginning becomes:

```text
Runs a command unchanged and records its output, outcome and timing.

Usage: logrun [--no-git] [--record-env] [--] <command> [argument...]
       logrun --help
       logrun --version

Options of logrun come before the command. Everything from the command name
onward goes to the command. Use -- if the name starts with a dash.

Options:
  --no-git                   leave out Git information for this run only. For a
                             whole session, and for commands that use logrun
                             themselves, set LOGRUN_GIT_WAIT_MS_MAX=0
  --record-env               record all environment variables of this run as they
                             are, including passwords and tokens
```
