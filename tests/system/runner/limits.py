"""All limits of the system tests. The unit is at the end of each name."""

# Checks before the start. Afterwards the run ends with a message. Used by the self-tests, because
# the checks themselves are in the shell script `run`.
CHECKS_S_MAX = 10
# One file of the runner's own tests. The slowest one takes 20 seconds.
SELF_TESTS_S_MAX = 300

# Start of a system until its first answer. Afterwards the scenario is `not run`.
START_S_MAX = 90
START_EMULATED_S_MAX = 600

# First preparation of an image. Afterwards all scenarios of the system are `not run`.
PREPARATION_S_MAX = 600
PREPARATION_EMULATED_S_MAX = 3_600

# One scenario. Afterwards it has failed, and its machine is ended.
# Changing to another configuration of NixOS, or making another kernel the default.
INSTALLATION_S_MAX = 120
INSTALLATION_EMULATED_S_MAX = 900
# The emulator's connection to the internet is slow, and package managers load long lists.
PACKAGE_LIST_S_MAX = 1_800
SCENARIO_S_MAX = 180
SCENARIO_EMULATED_S_MAX = 1_800

# One command in a test system, unless the scenario says otherwise. Afterwards it has failed.
COMMAND_S_MAX = 60
COMMAND_EMULATED_S_MAX = 300

# Machines at once. The others wait. Emulated ones are fewer, because their processors are always
# busy: each needs one of the computer.
MACHINES_MAX = 16
FREE_MEMORY_PER_MACHINE_MIB = 1_792

# Memory and processors of a machine. The system in it runs out of memory.
MACHINE_MEMORY_MIB = 1_536
MACHINE_PROCESSORS = 2

# Store disk. It is full.
STORE_DISK_MIB = 1_024
SYSTEM_DISK_GIB_MIN = 10

# Recorded messages and output of one scenario. The middle is left out and marked.
RECORDED_BYTES_MAX = 16 * 1024 * 1024

# Folders of runs that are kept. The oldest is deleted.
KEPT_RUNS_MAX = 10

# Downloads. A stalled one is continued. After so many attempts in a row that brought almost
# nothing, the run ends with a message.
DOWNLOAD_ATTEMPTS_MAX = 8
DOWNLOAD_PROGRESS_BYTES_MIN = 1_000_000
DOWNLOAD_STALL_S_MAX = 60
DOWNLOAD_STALL_BYTES_PER_S = 1_000
DOWNLOAD_PAUSE_S = 5

# One answer of the control channels of the emulator and of the store disk. Afterwards the scenario
# has failed.
CONTROL_S_MAX = 20

# Ending a process that was told to end. Afterwards it is killed.
END_S_MAX = 10
SHUTDOWN_S_MAX = 90
SHUTDOWN_EMULATED_S_MAX = 600

# How often Return is pressed until a system answers, to skip its boot menu.
KEY_PAUSE_S = 0.2
# How long a program may take to show the expected text.
SCREEN_S_MAX = 20
SCREEN_EMULATED_S_MAX = 180

# One attempt to connect while a system starts, and the pause between two attempts.
CONNECTION_ATTEMPT_S_MAX = 3
CONNECTION_ATTEMPT_EMULATED_S_MAX = 20
POLL_PAUSE_S = 0.1
STILL_PAUSE_S = 0.4  # A screen without changes for so long is complete.

# Attempts to find a free port for a machine. Afterwards the scenario is `not run`.
PORT_ATTEMPTS_MAX = 5

# Messages of the console that a report shows.
CONSOLE_LINES_SHOWN_MAX = 40
CONSOLE_COLUMNS_SHOWN_MAX = 200

assert START_S_MAX < SCENARIO_S_MAX < PREPARATION_S_MAX
assert START_EMULATED_S_MAX < SCENARIO_EMULATED_S_MAX < PREPARATION_EMULATED_S_MAX
assert MACHINE_MEMORY_MIB < FREE_MEMORY_PER_MACHINE_MIB
assert SCREEN_S_MAX < COMMAND_S_MAX < SCENARIO_S_MAX
assert SCREEN_EMULATED_S_MAX < COMMAND_EMULATED_S_MAX < SCENARIO_EMULATED_S_MAX
