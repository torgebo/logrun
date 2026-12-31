"""C08 to C10, C14, C26 and C33: how the system ends processes, and signals from it and others."""

import json
import re
import shlex
import time

from runner import compare, limits, scenarios, terminal
from runner.machine import TOOL

_STORE_OF_ROOT = "/root/.local/share/logrun/logrun.db"
SERVICE = "system-tests-example"
SERVICE_FILE = "/usr/local/lib/system-tests/service.sh"
# Appears in no other process, so that what is left of a service can be found.
LONG_SLEEP = "sleep 31415"
# Tells a service that it has been seen and may end.
SEEN = "/tmp/service-seen"
UNTIL_SEEN = compare.until_exists(SEEN)
SERVICES = {
    # Name, script, whether it is stopped, `KillMode`.
    "ends": (f"echo started; {UNTIL_SEEN}", False, "control-group"),
    "status 3": (f"echo started; {UNTIL_SEEN}; exit 3", False, "control-group"),
    "stopped": (f"echo started; exec {LONG_SLEEP}", True, "control-group"),
    "stopped, only main process": (f"echo started; exec {LONG_SLEEP}", True, "process"),
}


def _poll(context, command, expected, limit_s=None):
    """Repeats a command until its output matches. Returns the last output."""
    end = time.monotonic() + (limit_s or context.machine.limit("SCREEN"))
    while True:
        text = context.remote.run(command).stdout.decode(errors="replace").strip()
        if re.search(expected, text) or time.monotonic() > end:
            return text
        time.sleep(limits.POLL_PAUSE_S)


def _left_over(context):
    """Processes of the service that still exist. `[3]` keeps the search from finding itself."""
    command = "sleep 1; ps -ef 2>/dev/null | grep -E 'sleep [3]1415|servic[e].sh' || true"
    return context.remote.check(command)


def _systemd(context, words, is_stopped, kill_mode):
    """Runs a service to its end. Returns what the service manager says about it."""
    path = context.remote.check("echo $PATH")  # Services of NixOS find no programs otherwise.
    # Without the last limit, a command that does not react would take 90 seconds.
    unit = (f"[Service]\nUser=tester\nExecStart={words}\nKillMode={kill_mode}\n"
            "TimeoutStopSec=10\n"
            f"SyslogIdentifier={SERVICE}\nEnvironment=PATH={path}\n")
    path = f"/run/systemd/system/{SERVICE}.service"
    context.remote.check(f"mkdir -p {path.rpartition('/')[0]} && cat >{path} && "
                         "systemctl daemon-reload", data=unit.encode())
    since = context.remote.check("date '+%Y-%m-%d %H:%M:%S'; sleep 1")
    context.remote.check(f"systemctl start {SERVICE}")
    state = _poll(context, f"systemctl is-active {SERVICE}", "^active")
    context.evidence("the service manager says that it runs", state == "active", state)
    end = f"systemctl stop {SERVICE}" if is_stopped else f"touch {SEEN}"
    context.remote.check(end)
    _poll(context, f"systemctl is-active {SERVICE}", "^(inactive|failed)")
    fields = " ".join(f"-p {name}" for name in ("Result", "ExecMainCode", "ExecMainStatus",
                                                "ActiveState"))
    result = context.remote.check(f"systemctl show {SERVICE} {fields}")
    journal = f"journalctl -t {SERVICE} --since '{since}' -o cat --no-pager"
    output = _poll(context, journal, "started")
    context.remote.run(f"systemctl reset-failed {SERVICE}")
    return result, output, _left_over(context)


def _openrc(context, words, is_stopped, _):
    """The same with OpenRC, which does not keep the status of a service in the background."""
    command, _, arguments = words.partition(" ")
    script = (f"#!/sbin/openrc-run\ncommand={command}\ncommand_args='{arguments}'\n"
              "command_user=tester\ncommand_background=true\npidfile=/run/$RC_SVCNAME.pid\n"
              "output_log=/var/tmp/service.log\n")
    path = f"/etc/init.d/{SERVICE}"
    context.remote.check(f"cat >{path} && chmod 755 {path} && rm -f /var/tmp/service.log && "
                         "touch /var/tmp/service.log && chown tester /var/tmp/service.log",
                         data=script.encode())
    context.remote.check(f"rc-service {SERVICE} start </dev/null >/dev/null 2>&1")
    state = context.remote.run(f"rc-service {SERVICE} status").text.strip()
    context.evidence("the service manager says that it runs", "started" in state, state)
    end = f"rc-service {SERVICE} stop" if is_stopped else f"touch {SEEN}"
    context.remote.check(end)
    pattern = "stopped" if is_stopped else "crashed|stopped"
    result = _poll(context, f"rc-service {SERVICE} status 2>&1", pattern)
    output = context.remote.check("cat /var/tmp/service.log")
    context.remote.run(f"rc-service {SERVICE} zap")
    return result, output, _left_over(context)


def _service(name):
    script, is_stopped, kill_mode = SERVICES[name]

    def run(context):
        """Goal: a service behaves the same with the tool (001/FR-006), and nothing is left of it.
        Method: the same service with and without the tool. The service manager is the witness."""
        context.remote.check(f"cat >{SERVICE_FILE}", data=f"{script}\n".encode())
        is_systemd = context.machine.system.service_manager == "systemd"
        manager = _systemd if is_systemd else _openrc
        words = f"/bin/sh {SERVICE_FILE}"
        context.remote.check(f"rm -f {SEEN}")
        direct = manager(context, words, is_stopped, kill_mode)
        context.remote.check(f"rm -f {SEEN}")
        tool = manager(context, f"{TOOL} {words}", is_stopped, kill_mode)
        context.expect("001/FR-004", "result of the service", direct[0], tool[0])
        context.expect("001/FR-003", "output of the service", direct[1], tool[1])
        context.expect("001/FR-006", "processes that are left", "", tool[2])
        run = context.records().runs[-1]
        context.expect("001/FR-012", "record of the service", ("complete", b"started\n"),
                       (run.recording, run.stdout))

    return run


def connection_is_cut(context):
    """Goal: a command does not survive its login (001/FR-006), and the record says why it ended.
    Method: a login with a terminal, whose connection ends without any goodbye."""
    screen = terminal.login(context.machine, "tester")
    try:
        screen.wait_for_prompt()
        screen.type("echo shell-$$-\n")
        shell = re.search(r"shell-(\d+)-", screen.expect(r"shell-\d+-")).group(1)
        screen.wait_for_prompt()
        screen.type(f"{TOOL} {LONG_SLEEP}\n")
        started = _poll(context, f"pgrep -f '^{LONG_SLEEP}'", r"^\d+$")
        context.require("001/FR-006", "the command runs", started.isdigit(), started)
    finally:
        screen.close()
    gone = _poll(context, f"[ -e /proc/{shell} ] || echo gone", "gone")
    context.evidence("the login no longer exists", gone == "gone", gone)
    left = _poll(context, f"pgrep -f '{LONG_SLEEP[:-1]}[5]' || echo none", "none")
    context.expect("001/FR-006", "processes that are left", "none", left)
    run = context.records().runs[-1]
    context.expect("001/FR-012", "record", ("complete", "killed", "SIGHUP"),
                   (run.recording, run.outcome, run.signal_name))


# Prints a line, waits, and then takes memory until the kernel ends a process. It either offers
# itself as the victim or waits until a file shows that another one has been chosen.
_CHOSEN = "/tmp/victim-chosen"
_HOG = """
import os, sys, time
print("before", flush=True)
if sys.argv[1] == "victim":
    open("/proc/self/oom_score_adj", "w").write("1000")
for _ in range(3000):
    if sys.argv[1] == "victim" or os.path.exists(sys.argv[1]):
        break
    time.sleep(0.1)
time.sleep(2.5)
taken = []
while True:
    taken.append(bytearray(os.urandom(4096) * 2560))
"""


def _use_up_memory(context):
    # A service that ends whole sessions early, and memory on disk, would come before the kernel.
    # The last setting keeps the kernel from refusing memory instead, as that of AlmaLinux 8 does.
    context.remote.check("systemctl stop systemd-oomd.socket systemd-oomd 2>/dev/null; swapoff -a; "
                         "echo 1 >/proc/sys/vm/overcommit_memory")


def _killed_by_kernel(context):
    command = "dmesg | grep -oE 'Killed process [0-9]+ \\([^)]*\\)' | sed 's/.*(//; s/)//'"
    return context.remote.run(command).stdout.decode().split()


def command_out_of_memory(context):
    """Goal: a command that the kernel ends looks the same through the tool (001/FR-004).
    Method: the command takes all memory and offers itself as the victim."""
    _use_up_memory(context)
    before = len(_killed_by_kernel(context))
    words = (context.python, "-c", _HOG, "victim")
    direct, _, _ = context.compare(words)
    killed = _killed_by_kernel(context)[before:]
    context.evidence("processes that the kernel ended", len(killed) == 2 and "logrun" not in killed,
                     killed)
    context.expect("001/FR-004", "end of the direct run", "killed 9", direct.end)


def tool_out_of_memory(context):
    """Goal: a killed tool leaves a record that says so, with the output up to one second before
    (001/FR-015). Method: the same, but the administrator makes the tool the victim."""
    _use_up_memory(context)
    before = len(_killed_by_kernel(context))
    context.remote.check(f"rm -f {_CHOSEN}")
    running = context.start((context.python, "-c", _HOG, _CHOSEN), tool=True)
    running.wait_for_output()
    # Some versions of BusyBox compare the whole path.
    choose = ("for p in $(pgrep -x '(.*/)?logrun'); do "
              "echo 1000 >/proc/$p/oom_score_adj; echo $p; done")
    chosen = _poll(context, choose, r"^\d+")
    context.require("001/FR-015", "the tool runs", chosen, chosen)
    context.remote.check(f"touch {_CHOSEN}")
    tool = compare.outcome(running.wait())
    killed = _killed_by_kernel(context)[before:]
    context.evidence("the kernel ended the tool", "logrun" in killed, killed)
    context.expect("001/FR-015", "end of the tool", "killed 9", tool.end)
    found = context.records()
    run = found.runs[-1]
    context.expect("001/FR-015", "record", ("unfinished", b"before\n"), (run.recording, run.stdout))
    context.forget_runs(len(found.runs))
    context.compare(("sh", "-c", "echo afterwards; exit 4"))


_PLAIN_FOLDER = "/var/tmp/dumps"
_PLACES = {  # Part of `core_pattern`, and where the program that it names puts the dumps.
    "systemd-coredump": "/var/lib/systemd/coredump",
    "apport": "/var/crash",
}


def _crash(context, folder, *, tool):
    """Lets a command crash and returns the names of the new dumps."""
    context.remote.check(f"rm -rf {folder}/*")
    words = ("sh", "-c", "kill -SEGV $$")
    line = f"ulimit -c unlimited; cd {_PLAIN_FOLDER} && {context.line(words, tool=tool)}"
    result = compare.outcome(context.remote.run(line, "tester"))
    # Whatever collects the dumps needs a moment. A second one would come right after the first.
    _poll(context, f"ls {folder}", ".", limit_s=8)
    time.sleep(2)
    return result, sorted(context.remote.check(f"ls {folder}").split())


def crash_dumps(context):
    """Goal: a crash leaves one dump, that of the command, and not another one of the tool.
    Method: SIGSEGV while the system collects dumps. If it does not, the kernel writes files."""
    pattern = context.remote.check("cat /proc/sys/kernel/core_pattern")
    context.remote.check(f"mkdir -p {_PLAIN_FOLDER} && chmod 777 {_PLAIN_FOLDER}")
    folder = next((path for name, path in _PLACES.items() if name in pattern), None)
    direct, dumps = _crash(context, folder, tool=False) if folder else (None, [])
    if not dumps:
        context.notes.append(f"plain files, because the system collects nothing: {pattern[:60]}")
        folder = _PLAIN_FOLDER
        context.remote.check(f"echo '{folder}/core.%e.%p' >/proc/sys/kernel/core_pattern")
        direct, dumps = _crash(context, folder, tool=False)
    context.evidence("dumps of the direct run", len(dumps) == 1, dumps)
    tool, dumps_of_tool = _crash(context, folder, tool=True)
    context.expect_same(direct, tool)
    context.expect("001/FR-004", "number of dumps", 1, len(dumps_of_tool))
    context.require("001/FR-004", "the dump is that of the command",
                    not any("logrun" in name for name in dumps_of_tool), dumps_of_tool)


# 003/FR-006: the names do not depend on the C library.
_NAMES = ("HUP INT QUIT ILL TRAP ABRT BUS FPE KILL USR1 SEGV USR2 PIPE ALRM TERM STKFLT CHLD CONT "
          "STOP TSTP TTIN TTOU URG XCPU XFSZ VTALRM PROF WINCH IO PWR SYS 32 33 RTMIN").split()
_NAMES += [f"RTMIN+{number}" for number in range(1, 16)]
_NAMES += [f"RTMAX-{number}" for number in range(14, 0, -1)] + ["RTMAX"]


def every_signal(context):
    """Goal: each signal that can end a command ends the tool in the same way, and has the same
    number and name in the record on every system. Method: all signals from 1 to 64."""
    words = f"{context.python} {context.helper('signals.py')} {TOOL}"
    lines = context.remote.check(words, "tester")
    results = [tuple(map(int, line.split())) for line in lines.splitlines()]
    ended = [number for number, direct, _ in results if direct == -number]
    context.evidence("signals that ended the direct run", {15, 32, 33, 34, 64} <= set(ended), ended)
    different = [result for result in results if result[1] != result[2]]
    context.expect("001/FR-004", "signals with another result", [], different)
    runs = context.records().runs
    context.expect("001/FR-012", "number of records", len(results), len(runs))
    expected = [(number, f"SIG{_NAMES[number - 1]}") for number in ended]
    found = [(run.signal_number, run.signal_name) for run in runs if run.outcome == "killed"]
    context.expect("003/FR-006", "numbers and names in the records", expected, found)
    context.expect("001/FR-013", "states", {"complete"}, {run.recording for run in runs})


def blocked_signals(context):
    """Goal: the command inherits blocked signals, also those that C libraries reserve.
    Method: block 32 to 34 before the start, and let the command show its own mask."""
    helper = [context.python, context.helper("block_signals.py")]
    # Not a shell or `grep`, because those of some systems unblock some of the signals themselves.
    command = ["cat", "/proc/self/status"]
    direct, tool = [context.run([*helper, *prefix, *command], tool=False)
                    for prefix in ([], [TOOL])]
    direct, tool = [int(re.search(rb"SigBlk:\s*(\w+)", outcome.stdout).group(1), 16)
                    for outcome in (direct, tool)]
    context.evidence("blocked in the direct run", direct >> 31 & 0b111 == 0b111, hex(direct))
    context.expect("003/FR-007", "blocked signals", hex(direct), hex(tool))


def _signals_heard(context, mode, user, words):
    """What the command has received of the signals that `hear_signals.py` sends."""
    words = [context.python, context.helper("hear_signals.py"), mode, *words]
    return json.loads(context.remote.check(shlex.join(words), user))


def _signals(mode, requirement, user="tester"):
    """Goal: a command receives each signal that is sent to the tool alone exactly once. Method:
    compare it with a direct run, in one of the ways that `hear_signals.py` knows."""
    def run(context):
        direct, tool = [_signals_heard(context, mode, user, words) for words in ([], [TOOL])]
        arrived = [number for number, _ in direct["received"]]
        context.evidence("signals in the direct run", arrived == direct["sent"], arrived)
        if mode == "outside":
            senders = {sender for _, sender in direct["received"]}
            context.evidence("the sender has no number in the namespace", senders == {0}, senders)
        context.expect(requirement, "signals that the command receives", arrived,
                       [number for number, _ in tool["received"]])
        context.expect("008/FR-005", "result of the run", direct["result"], tool["result"])
        store = _STORE_OF_ROOT if user == "root" else None
        run = context.records(store, user).runs[-1]
        context.expect("001/FR-013", "record", ("complete", "exited", 0),
                       (run.recording, run.outcome, run.exit_code))
    return run


SCENARIOS = (
    scenarios.Scenario("C08", "out of memory", ("001/FR-004", "001/FR-015"), (
        scenarios.Part("command is killed", command_out_of_memory),
        scenarios.Part("tool is killed", tool_out_of_memory)), duration_s=50),
    scenarios.Scenario(
        "C09", "services", ("001/FR-003", "001/FR-004", "001/FR-006"),
        tuple(scenarios.Part(name, _service(name)) for name in SERVICES), duration_s=60),
    scenarios.Scenario("C10", "login is cut off", ("001/FR-006", "001/FR-012"), (
        scenarios.Part("connection is cut", connection_is_cut),)),
    scenarios.Scenario("C14", "crash dumps", ("001/FR-004",), (
        scenarios.Part("one dump", crash_dumps),)),
    scenarios.Scenario(
        "C26", "every signal", ("001/FR-004", "001/FR-013", "003/FR-006", "003/FR-007"), (
            scenarios.Part("signals 1 to 64", every_signal),
            scenarios.Part("blocked signals", blocked_signals))),
    scenarios.Scenario(
        "C33", "signals from others",
        ("008/FR-001", "008/FR-002", "008/FR-003", "008/FR-005", "008/FR-009", "008/FR-014"), (
            scenarios.Part("signals 1 to 64", _signals("each", "008/FR-001")),
            scenarios.Part("from outside a container",
                           _signals("outside", "008/FR-002", user="root")),
            scenarios.Part("ignored at the start", _signals("ignored", "008/FR-009")))),
)
