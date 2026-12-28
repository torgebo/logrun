# Contract: Command Line

How `logrun` is called once it can leave out Git information. When this feature is finished, this is also in
[cli.md](../../001-command-capture/contracts/cli.md) and in the README.

## Usage

```text
logrun [--no-git] [--] <command> [argument...]
logrun --help
logrun --version
```

- Options of the tool come before the command name. Everything from the command name onward goes to the
  command unchanged.
- `--no-git` leaves out the Git information for this run. Nothing is looked up, and the record says
  `off`. Given several times, it has the same effect as once.
- `--` ends the options of the tool. It is needed if the name of the command starts with a dash.
- `--help` and `--version` also work after `--no-git`. What follows them is ignored, as before.
- Any other argument before the command name that starts with a dash is an error with status 125.

The flag applies to one run only. If the command uses `logrun` itself, those runs are not affected. For
them, or for a whole session, there is the setting `LOGRUN_GIT_WAIT_MS_MAX=0`, which the command inherits.

## Examples

| Command line | What runs | Git information |
|--------------|-----------|-----------------|
| `logrun make` | `make` | yes |
| `logrun --no-git make` | `make` | no |
| `logrun --no-git --no-git make` | `make` | no |
| `logrun make --no-git` | `make --no-git` | yes |
| `logrun -- make` | `make` | yes |
| `logrun --no-git -- -tool x` | `-tool x` | no |
| `logrun --no-git -- --no-git` | the program `--no-git` | no |
| `logrun -- --no-git make` | the program `--no-git` with the argument `make` | yes |
| `logrun --no-git --help` | nothing, shows the help | – |
| `logrun --no-git --version` | nothing, shows the version | – |

## Mistakes

All of these end with status 125. Nothing is started or recorded.

| Command line | Message |
|--------------|---------|
| `logrun --no-git` | `logrun: no command given; see 'logrun --help'` |
| `logrun --no-git --` | `logrun: no command given; see 'logrun --help'` |
| `logrun --no-gti make` | `logrun: unknown option '--no-gti'; see 'logrun --help'` |
| `logrun --no-git=1 make` | `logrun: unknown option '--no-git=1'; see 'logrun --help'` |
| `logrun --no-git -x make` | `logrun: unknown option '-x'; see 'logrun --help'` |

Versions without this feature report `--no-git` as an unknown option in the same way.

## Help text

The beginning becomes:

```text
Runs a command unchanged and records its output, outcome and timing.

Usage: logrun [--no-git] [--] <command> [argument...]
       logrun --help
       logrun --version

Options of logrun come before the command. Everything from the command name
onward goes to the command. Use -- if the name starts with a dash.

Options:
  --no-git                   leave out Git information for this run only. For a
                             whole session, and for commands that use logrun
                             themselves, set LOGRUN_GIT_WAIT_MS_MAX=0
```
