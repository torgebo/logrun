# Contract: The Test Command

```text
tests/system/run [option...]
```

Without options, it builds the program file and runs all scenarios on all systems for the architecture
of the computer.

## Options

| Option | Meaning |
|--------|---------|
| `--system NAME` | Only this system. Can be repeated |
| `--scenario ID` | Only this scenario. Can be repeated |
| `--arch x86_64\|aarch64` | Systems of this architecture, emulated if the computer has another one |
| `--program PATH` | Test this program file instead of building one |
| `--other-program PATH` | The same for the other architecture. With `--program` and `--arch aarch64`, C23 needs it to exchange a store |
| `--jobs N` | At most N machines at once |
| `--open` | Start the one selected system and open a command line in it. With `--scenario`, after its preparation |
| `--prepare` | Only download and prepare the selected systems |
| `--list` | Show systems, scenarios and exclusions, and start nothing |
| `--self-test` | Check the runner itself, without virtual machines |
| `--help` | Show this list |

Unknown names are an error that lists the valid ones.

## Exit status

| Status | Meaning |
|--------|---------|
| 0 | Every selected scenario passed or is an approved exclusion |
| 1 | At least one scenario failed or was not run |
| 2 | Wrong usage |
| 3 | Something is missing on the computer. Nothing was started |
| 130 | Ended with Ctrl-C. All machines were stopped |

## Checks before the start

They run before anything is downloaded and take less than 10 seconds together (SC-009). All problems are
shown at once.

| Check | Message |
|-------|---------|
| Nix is installed | `Nix was not found. See "System tests" in the README.` |
| `/dev/kvm` exists, unless emulated | `This computer offers no hardware support for virtual machines. It may be switched off in the firmware.` |
| `/dev/kvm` can be opened | `Your account may not use /dev/kvm. Run: sudo usermod -aG kvm "$USER", then log in again.` |
| Free memory for one machine | `At least 2 GB of free memory are needed, and there are N.` |
| Free disk space for what is still missing | `About N GB are needed for downloads and test systems, and there are M.` |
| `cargo` is installed, unless `--program` is given | `cargo was not found. See "Develop" in the README.` |
| Program file fits | `PATH is not a program for x86_64`, or `PATH was built with fault_injection` |

If less than 16 GB of memory are free, fewer machines run at once, and the command says so.

## Downloads

What is missing is shown first, then one bar for each file (FR-022):

```text
3 of 11 images are missing, 1.9 GB
almalinux-10   [##################            ]  61 %   317 of 520 MB   3.1 MB/s   1 min left
```

- If the output is not a terminal, there is a line for each 10 % instead.
- An interrupted download continues where it stopped. A file with a wrong checksum is deleted and named.
- Images have one bar each. The packages of a system have one bar together.
- For the programs from the Nix cache, Nix shows its own bar.

## Output

One line for each finished scenario, then a summary:

```text
program 0.1.0, sha256 3f9a…, x86_64, hardware support
PASSED   C25 basic scenario             alpine-3.25              11 s
FAILED   C04 disk hangs                 debian-12                31 s
         001/FR-021: a warning for a record that is not complete
         expected 1 line on stderr, actual 0
         target/system-tests/results/20261227-191500/C04-debian-12
EXCLUDED C22 queries of the README      almalinux-8            `failed runs` is excluded: the supplier's …

              C01     C02     C03     C04     … C22
debian-12     ok      ok      ok      FAILED  … ok
almalinux-8   ok      ok      ok      ok      … excl.
296 of 297 scenarios without failure in 21 min 13 s
```

- Emulated results show `emulated` instead of `hardware support`, in each line too.
- `results.json` in the folder of the run contains the same in full
  ([data-model.md](../data-model.md#result)).

## Places

| Place | Contents |
|-------|----------|
| `target/system-tests/` | Prepared images, running machines, results. Can be deleted at any time |
| `/nix/store` | Downloads. Links in `target/system-tests/roots/` keep them from being deleted by Nix |

The command writes nowhere else. It removes all variables starting with `LOGRUN_` from the environment
of what it starts, and never opens the developer's own store.

## Maintenance

| Command | Purpose |
|---------|---------|
| `tests/system/update_packages NAME... [--arch ARCH]` | Creates the lists of packages of these systems again. The only command that gives a test system access to the internet |
| `tests/system/run --coverage` | Creates `COVERAGE.md` again |
| `tests/system/check_detection` | Tests the five broken versions of SC-003 |
