"""C25: what everybody uses, on a standard installation and with nothing but the tool."""

from runner import machine, places, scenarios

# All byte values, 1 MiB in total.
INPUT = bytes(range(256)) * 4_096
COPY = ("sh", "-c", 'f=$(mktemp) && cat >"$f" && cat "$f" && cat "$f" >&2 && rm "$f"; exit 7')
TERMINATED = ("sh", "-c", "kill -TERM $$")
MISSING = ("no-such-command", "argument")
EMPTY_FOLDER = "/srv/empty"


def standard_installation(context):
    """Goal: the tool works on the system as its supplier ships it.
    Method: copy 1 MiB to both streams, end by a signal, and start a command that is missing."""
    context.evidence("no package was added", not context.scenario.packages)
    direct, _, _ = context.compare(COPY, data=INPUT)
    context.expect("001/FR-002", "end of the direct run", "exited 7", direct.end)
    context.expect("001/FR-002", "input arrives", INPUT, direct.stdout)
    _, tool, _ = context.compare(TERMINATED)
    context.expect("001/FR-004", "ended by SIGTERM", "killed 15", tool.end)
    _missing_command(context)


def _missing_command(context):
    direct = context.run(MISSING, tool=False)
    tool = context.run(MISSING, tool=True)
    context.expect("001/FR-004", "status of a missing command", direct.end, tool.end)
    context.expect("001/FR-010", "message about a missing command",
                   ("logrun: no-such-command: command not found",), tool.messages)
    run = context.records().runs[-1]
    context.expect("001/FR-012", "record of a missing command", ("not_started", 127, "complete"),
                   (run.outcome, run.exit_code, run.recording))


def nothing_but_the_tool(context):
    """Goal: the tool needs no library and no file of the system (003/FR-001, FR-002).
    Method: a folder with two programs is all that the tool can see."""
    data = places.static_busybox(context.is_emulated)
    program = f"{EMPTY_FOLDER}/busybox"
    context.remote.check(f"mkdir -p {EMPTY_FOLDER} && cat >{program} && chmod 755 {program} "
                         f"&& cp {machine.TOOL} {EMPTY_FOLDER}/logrun", data=data)
    files = context.remote.check(f"ls -A {EMPTY_FOLDER}").split()
    context.evidence("the folder contains nothing else", files == ["busybox", "logrun"], files)
    script = "/busybox cat >/copy; /busybox cat /copy; /busybox cat /copy >&2; exit 7"
    words = f"/busybox sh -c '{script}'"
    direct = context.remote.run(f"chroot {EMPTY_FOLDER} {words}", data=INPUT)
    line = f"LOGRUN_STORE_PATH=/logrun.db chroot {EMPTY_FOLDER} /logrun {words}"
    tool = context.remote.run(line, data=INPUT)
    for name in ("status", "stdout", "stderr"):
        expected = getattr(direct, name)
        context.expect("003/FR-001", f"{name} without any library", expected, getattr(tool, name))
    context.expect("003/FR-001", "status without any library", 7, tool.status)
    run = context.records(f"{EMPTY_FOLDER}/logrun.db").runs[-1]
    context.expect("003/FR-002", "record without any library", ("complete", 7, INPUT, INPUT),
                   (run.recording, run.exit_code, run.stdout, run.stderr))


SCENARIOS = (
    scenarios.Scenario(
        identifier="C25",
        name="basic scenario",
        checks=("001/FR-002", "001/FR-003", "001/FR-004", "001/FR-010", "001/FR-012",
                "001/FR-013", "001/FR-014", "003/FR-001", "003/FR-002",
                "003/FR-004"),  # Runs on both architectures.
        parts=(
            scenarios.Part("standard installation", standard_installation),
            scenarios.Part("nothing but the tool", nothing_but_the_tool),
        ),
        duration_s=35,
    ),
)
