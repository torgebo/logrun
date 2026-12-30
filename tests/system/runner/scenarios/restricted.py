"""C15 to C21, C27 and C32: other users, containers, limits, the clock, unusual settings, and
recorded environments."""

import re
import shlex

from runner import compare, places, prepare, records, scenarios, terminal
from runner.machine import TOOL

SMALL = ("sh", "-c", "echo text; echo more >&2; exit 3")
NOT_RECORDED = "run not recorded"


def _with_tool(context, line, user="root"):
    return compare.outcome(context.remote.run(line, user))


def two_users(context):
    """Goal: nobody reads the records of another user, however careless the settings are
    (001/FR-018, FR-019). Method: two users who let others read all their new files."""
    # The systems protect home folders by themselves, and that would hide a mistake of the tool.
    context.remote.check(f"chmod 755 {' '.join(f'/home/{user}' for user in prepare.USERS)}")
    for user in prepare.USERS:
        mode = f"umask 000; echo >/tmp/of-{user}; ls -l /tmp/of-{user}"
        mode = context.remote.check(mode, user).split()[0]
        context.evidence(f"another new file of `{user}`", mode.startswith("-rw-rw-rw-"), mode)
        direct = context.run(SMALL, tool=False, user=user)
        tool = _with_tool(context, f"umask 000; {context.line(SMALL, tool=True)}", user)
        context.expect_same(direct, tool)
        context.expect("001/FR-010", "messages of the tool", (), tool.messages)
        context.expect_record(SMALL, direct, user=user)
    for user, other in (prepare.USERS, prepare.USERS[::-1]):
        store = records.default_store(other)
        answer = context.remote.run(f"cat {store}", user)
        context.require("001/FR-019", f"`{user}` cannot read the store of `{other}`",
                        answer.status != 0 and not answer.stdout, answer.text[:100])
        folder = store.rpartition("/")[0]
        modes = context.remote.check(f"ls -ld {folder} {folder}/*")
        context.require("001/FR-019", f"only `{other}` has access",
                        all(line[4:10] == "------" for line in modes.splitlines()), modes)
        above = context.remote.check(f"ls -ld /home/{other}/.local /home/{other}/.local/share")
        context.require("001/FR-019", f"only `{other}` can replace the folder",
                        all(line[8] == "-" for line in above.splitlines()), above)


def on_behalf_of_a_user(context):
    """Goal: a run on behalf of a user is recorded for that user (001/FR-018).
    Method: the administrator uses `su`, and `sudo` where the system has it."""
    words = ("sh", "-c", "id -un; exit 3")
    ways = ["su -s /bin/sh tester -c"]
    if context.remote.run("command -v sudo").status == 0:
        ways.append("sudo -u tester sh -c")
    for way in ways:
        lines = [f"cd / && {way} {shlex.quote(context.line(words, tool=tool))}"
                 for tool in (False, True)]
        direct, tool = [_with_tool(context, line) for line in lines]
        context.evidence(f"user with `{way.split()[0]}`", direct.stdout == b"tester\n",
                         direct.stdout)
        context.expect_same(direct, tool)
        context.expect("001/FR-010", "messages of the tool", (), tool.messages)
        context.expect_record(words, direct)
    owners = context.remote.check(f"ls -l {records.default_store().rpartition('/')[0]}")
    owners = {line.split()[2] for line in owners.splitlines() if not line.startswith("total")}
    context.expect("001/FR-018", "owner of the store", {"tester"}, owners)


def without_a_home(context):
    """Goal: without a place for the store, the command runs as usual (001/FR-021).
    Method: a system account whose home folder does not exist."""
    context.remote.check(
        "echo 'nohome:x:54321:54321::/nonexistent:/bin/sh' >>/etc/passwd; "
        "echo 'nohome:x:54321:' >>/etc/group; echo 'nohome:!:19000::::::' >>/etc/shadow")
    as_account = "cd / && su -s /bin/sh nohome -c"
    who = context.remote.run(f"{as_account} 'id -un; echo $HOME; ls -d $HOME'").stdout.split()
    context.evidence("account and its missing folder", who == [b"nohome", b"/nonexistent"], who)
    lines = [shlex.quote(context.line(SMALL, tool=tool)) for tool in (False, True)]
    direct, tool = [_with_tool(context, f"{as_account} {line}") for line in lines]
    context.expect_same(direct, tool)
    context.expect_warning(tool, NOT_RECORDED)


def program_without_permission(context):
    """Goal: a program that the system refuses to run gives the same status, and is recorded as
    not started (001/FR-005). Method: a file system that is mounted with `noexec`."""
    context.remote.check("mkdir -p /mnt/noexec && mount -t tmpfs -o noexec tmpfs /mnt/noexec && "
                         "printf '#!/bin/sh\\necho ran; exit 3\\n' >/mnt/noexec/program && "
                         "chmod 755 /mnt/noexec /mnt/noexec/program")
    words = ("/mnt/noexec/program",)
    direct, tool = context.run(words, tool=False), context.run(words, tool=True)
    context.evidence("end of the direct run", direct.end == "exited 126", direct.end)
    context.expect("001/FR-005", "end with the tool", direct.end, tool.end)
    text = r"logrun: /mnt/noexec/program: .*Permission denied"
    is_right = len(tool.messages) == 1 and re.fullmatch(text, tool.messages[0]) is not None
    context.require("001/FR-005", "one message with the reason", is_right, tool.messages)
    found = context.records().runs
    context.expect("001/FR-013", "outcomes in the records", ["not_started"],
                   [run.outcome for run in found])
    context.forget_runs(len(found))
    context.compare(("sh", "/mnt/noexec/program"))


def _make_root(context, root):
    """A folder with a small system: `busybox`, which needs no other files, and the tool."""
    busybox = places.static_busybox(context.is_emulated)
    context.remote.check(f"mkdir -p {root}/bin {root}/store {root}/tmp && "
                         f"cat >{root}/bin/busybox && cp {TOOL} {root}/bin/logrun && "
                         f"chmod -R 755 {root} && cd {root}/bin && "
                         "for name in sh cat grep ls; do ln -sf busybox $name; done", data=busybox)


def _make_container(context, root):
    """The same, prepared for `podman`. Returns the beginning of its command line."""
    _make_root(context, root)
    context.remote.check("rc-service cgroups start >/dev/null 2>&1; "
                         "if [ -d /sys/fs/selinux ] && command -v chcon >/dev/null; "
                         f"then chcon -R -t container_file_t {root}; fi")
    return "podman run --rm --network none --env LOGRUN_STORE_PATH=/store/logrun.db"


def container(context):
    """Goal: the tool works in a container with the supplier's rules. Method: `podman` with the
    system's default settings, without a terminal and without a network."""
    root = "/srv/container"
    podman = _make_container(context, root)
    script = (f"[ -e {root} ] || echo inside; grep Seccomp: /proc/self/status; echo more >&2; "
              "exit 3")
    start = f"{podman} --rootfs {root}"
    lines = [f"{start} {tool} sh -c {shlex.quote(script)}" for tool in ("", "/bin/logrun")]
    direct, tool = [context.remote.run(line) for line in lines]
    is_inside = direct.stdout == b"inside\nSeccomp:\t2\n"
    context.evidence("the command runs in a container with filtered system calls", is_inside,
                     direct.stdout + direct.stderr)
    context.expect("001/FR-003", "stdout", direct.stdout, tool.stdout)
    context.expect("001/FR-003", "stderr", direct.stderr, tool.stderr)
    context.expect("001/FR-004", "status", direct.status, tool.status)
    runs = context.records(f"{root}/store/logrun.db").runs
    context.expect("001/FR-013", "record", [("complete", 3, b"more\n")],
                   [(run.recording, run.exit_code, run.stderr) for run in runs])


def repository_in_a_container(context):
    """Goal: the rule that keeps Git from starting programs can be set up inside a container
    (004/FR-010). Method: a script that answers like Git, because the container has nothing but
    `busybox`. It cannot start `true`, which it can without the tool."""
    root, commit = "/srv/container-repository", "1" * 40
    podman = _make_container(context, root)
    script = ("#!/bin/sh\ncase \"$*\" in *rev-parse*) echo " + commit + ";;\n"
              "*status*) printf '# branch.oid " + commit + "\\0? new\\0'\n"
              "/bin/busybox true && echo started >>/tmp/started;;\nesac\n")
    context.remote.check(f"mkdir -p {root}/repository/.git && cat >{root}/bin/git && "
                         f"chmod 755 {root}/bin/git", data=script.encode())
    start = f"{podman} --env LOGRUN_GIT_WAIT_MS_MAX=10000 --workdir /repository --rootfs {root}"
    tool = context.remote.run(f"{start} /bin/logrun sh -c 'echo text; exit 3'")
    context.expect("001/FR-003", "output in the container", (3, b"text\n", b""),
                   (tool.status, tool.stdout, tool.stderr))
    started = context.remote.run(f"cat {root}/tmp/started").stdout
    context.expect("004/FR-010", "programs that were started", b"", started)
    [run] = context.records(f"{root}/store/logrun.db").runs
    context.expect("004/FR-010", "record", ("incomplete", "git failed", commit, None, None),
                   run.git)
    context.remote.check(f"{start} git status")
    started = context.remote.run(f"cat {root}/tmp/started").stdout
    context.evidence("without the tool, the script starts a program", started == b"started\n",
                     started)


def without_devices(context):
    """Goal: the tool works in a folder without `/dev/pts` and `/proc`. If it needs a terminal of
    its own there, it warns and runs the command (001/FR-021). Method: `chroot`, with and without
    a terminal."""
    root = "/srv/changed-root"
    _make_root(context, root)
    missing = context.remote.run(f"ls -d {root}/dev/pts {root}/proc")
    context.evidence("the folders are missing", missing.status != 0 and not missing.stdout, "yes")
    start = f"env LOGRUN_STORE_PATH=/store/logrun.db chroot {root}"
    lines = [f"{start} {tool} /bin/sh -c 'echo text; exit 3'" for tool in ("", "/bin/logrun")]
    direct, tool = [context.remote.run(line) for line in lines]
    context.expect("001/FR-003", "output without a terminal", (direct.stdout, direct.stderr),
                   (tool.stdout, tool.stderr))
    context.expect("001/FR-004", "status without a terminal", (3, 3), (direct.status, tool.status))
    context.expect("001/FR-012", "records", 1, len(context.records(f"{root}/store/logrun.db").runs))
    screen = terminal.login(context.machine, "root", columns=200)
    try:
        screen.wait_for_prompt()
        screen.type(f"{start} /bin/logrun /bin/sh -c 'echo text-$((40+2)); exit 3'; "
                    "echo status-$?-\n")
        text = screen.expect(r"status-\d+-")
    finally:
        screen.close()
    context.require("001/FR-009", "output at a terminal", "text-42" in text, text)
    context.require("001/FR-004", "status at a terminal", "status-3-" in text, text)
    warnings = re.findall(r"logrun: .*", text)
    context.require("001/FR-021", "one warning at a terminal",
                    len(warnings) == 1 and NOT_RECORDED in warnings[0], text)


# Sets a limit for itself and then becomes the command.
_LIMIT = """
import os, resource, shutil, sys
path = shutil.which(sys.argv[3])
resource.setrlimit(getattr(resource, sys.argv[1]), (int(sys.argv[2]),) * 2)
os.execv(path, sys.argv[3:])
"""


def _limited(context, name, value, words, *, tool=False):
    words = (context.python, "-c", _LIMIT, name, str(value), *([TOOL] if tool else []), *words)
    return context.run(words, tool=False)


def _expect_same_or_warning(context, direct, tool, limit):
    """Returns whether the run should be recorded."""
    context.expect("001/FR-004", f"end with {limit}", direct.end, tool.end)
    context.expect("001/FR-003", f"stdout with {limit}", direct.stdout, tool.stdout)
    if tool.messages:
        context.expect_warning(tool, NOT_RECORDED)
    return not tool.messages


def few_files(context):
    """Goal: too few open files never end the tool, only the recording (001/FR-021, FR-025).
    Method: every limit from 3 to 12."""
    reader = _limited(context, "RLIMIT_NOFILE", 3, ("cat", "/etc/passwd"))
    is_reached = reader.end != "exited 0" and b"Traceback" not in reader.stderr
    context.evidence("another program fails because of the limit", is_reached, reader.stderr)
    recorded = {}
    for files in range(3, 13):
        direct = _limited(context, "RLIMIT_NOFILE", files, SMALL)
        tool = _limited(context, "RLIMIT_NOFILE", files, SMALL, tool=True)
        recorded[files] = _expect_same_or_warning(context, direct, tool, f"{files} files")
    context.notes.append(f"recorded with {[files for files in recorded if recorded[files]]} files")
    context.expect("001/FR-012", "number of records", sum(recorded.values()),
                   len(context.records().runs))


def no_more_processes(context):
    """Goal: if the tool can start neither a thread nor a process, the command still runs, without
    a record (001/FR-021, FR-025). Method: a limit that the user has already reached."""
    pipeline = ("sh", "-c", "cat /etc/passwd | cat")
    other = _limited(context, "RLIMIT_NPROC", 1, pipeline)
    context.evidence("another program fails because of the limit",
                     other.end != "exited 0" and b"fork" in other.stderr, other.stderr)
    direct = _limited(context, "RLIMIT_NPROC", 1, SMALL)
    tool = _limited(context, "RLIMIT_NPROC", 1, SMALL, tool=True)
    is_recorded = _expect_same_or_warning(context, direct, tool, "no more processes")
    context.expect("001/FR-021", "a warning, because there is no record", False, is_recorded)


def little_memory(context):
    """Goal: the tool needs little memory, or does without the record (001/FR-021, FR-025).
    Method: 64 MiB of address space, which is not enough for another program."""
    size = 64 * 1024 * 1024
    other = _limited(context, "RLIMIT_AS", size, (context.python, "-c", "bytearray(10**8)"))
    context.evidence("another program fails because of the limit", b"MemoryError" in other.stderr,
                     other.stderr[-60:])
    direct = _limited(context, "RLIMIT_AS", size, SMALL)
    tool = _limited(context, "RLIMIT_AS", size, SMALL, tool=True)
    is_recorded = _expect_same_or_warning(context, direct, tool, "64 MiB")
    context.require("001/FR-024", "no internal error", not re.search("internal error", str(tool)),
                    tool.messages)
    context.notes.append(f"recorded: {is_recorded}")


_CLOCK_CHANGED = "/tmp/clock-changed"


def _clock(change_s):
    def run(context):
        """Goal: the duration in the record does not depend on the clock (001/FR-013). Method: the
        administrator changes the clock by one hour during a run. This computer's own clock tells
        how long the run took."""
        script = f"echo started; {compare.until_exists(_CLOCK_CHANGED)}; sleep 2"
        context.remote.check(f"rm -f {_CLOCK_CHANGED}")
        running = context.start(("sh", "-c", script), tool=True)
        running.wait_for_output()
        times = context.remote.check(f"date +%s; date -s @$(($(date +%s) + {change_s})) >/dev/null;"
                                     f" date +%s; touch {_CLOCK_CHANGED}").split()
        tool = compare.outcome(running.wait())
        before, after = map(int, times)
        context.evidence("change of the clock", abs(after - before - change_s) <= 1, after - before)
        context.expect("001/FR-004", "end", "exited 0", tool.end)
        run = context.records().runs[-1]
        # A mistake would be an hour, so this can be judged in emulation as well.
        longest_s = tool.times.end_s
        shortest_s = longest_s - tool.times.stdout_arrivals[0][0] - 1
        duration_s = run.duration_us / 1_000_000
        context.require("001/FR-013", f"a duration of {shortest_s:.1f} to {longest_s:.1f} seconds",
                        max(2, shortest_s) <= duration_s <= longest_s, duration_s)

    return run


_BYTES = r"""
folder=$(printf '/tmp/f-\377\n-\001')
argument=$(printf 'a-\200\n \303\050-\033[1m')
mkdir -p "$folder"
cd "$folder"
exec "$@" sh -c 'printf "%s|" "$@"; pwd; printf "\377\001" >&2; exit 3' name "$argument" "" -x
"""


def bytes_that_are_not_text(context):
    """Goal: no byte is changed, whatever the language settings are (001/FR-003, FR-013, FR-014).
    Method: arguments, folder and output that are no valid text, with three settings."""
    context.remote.check("cat >/tmp/bytes.sh", data=_BYTES.encode())
    argument = b"a-\200\n \303\050-\033[1m".decode(errors="surrogateescape")
    script = 'printf "%s|" "$@"; pwd; printf "\\377\\001" >&2; exit 3'
    words = ("sh", "-c", script, "name", argument, "", "-x")
    for setting in ("LC_ALL=C", "LC_ALL=C.UTF-8", "-u LC_ALL"):
        start = f"env {setting} sh /tmp/bytes.sh {context.line(())}"
        direct, tool = [_with_tool(context, f"{start} {name}", "tester") for name in ("", TOOL)]
        is_kept = b"\200" in direct.stdout and b"\377" in direct.stdout + direct.stderr
        context.evidence(f"bytes in the direct run with {setting}", is_kept, direct.stdout)
        context.expect_same(direct, tool)
        context.expect("001/FR-010", "messages of the tool", (), tool.messages)
        run = context.expect_record(words, direct)
        folder = run and run.working_directory.encode(errors="surrogateescape")
        context.expect("001/FR-013", "folder in the record", b"/tmp/f-\377\n-\001", folder)


def preloaded_library(context):
    """Goal: a library that the user loads into every program reaches the command but not the tool,
    which needs no library of the system (003/FR-001). Method: look at the memory of both."""
    find = "import zlib; print([l.split()[-1] for l in open('/proc/self/maps') if 'libz' in l][0])"
    library = context.remote.check(f"{context.python} -c {shlex.quote(find)}")
    name = library.rpartition("/")[2]
    script = "echo of-command; cat /proc/$$/maps; echo of-parent; cat /proc/$PPID/maps; exit 3"
    words = ("env", f"LD_PRELOAD={library}", TOOL, "sh", "-c", script)
    tool = context.run(words, tool=False)
    of_command, _, of_tool = tool.stdout.decode().partition("of-parent")
    context.evidence(f"`{name}` is in the memory of the command", name in of_command, "yes")
    context.require("001/FR-002", "the command has the variable", name in of_command, of_command)
    context.require("003/FR-006", "the other process is the tool", TOOL in of_tool, of_tool)
    context.require("003/FR-001", f"`{name}` is not in the memory of the tool",
                    name not in of_tool, of_tool)
    context.expect("001/FR-004", "end", "exited 3", tool.end)
    context.expect("001/FR-010", "messages of the tool", (), tool.messages)
    context.expect("001/FR-012", "records", 1, len(context.records().runs))


RECORD = "--record-env"
_HOME = b"HOME=/home/tester"  # Without it, the tool does not know a place for the store.
UNUSUAL = (
    _HOME, b"CC=gcc", b"EMPTY=", b"LINES=a\nb\n", b"EQUALS=a=b=c", b"no-equals-sign", b"TWICE=1",
    b"TWICE=2", b"BASH_FUNC_f%%=() {  echo\n}", b"QUOTES=\"\\/'", b"CONTROL=\x01\x1b[1m\x7f",
    "GRÜN=ü€😀".encode(), b"=name-is-empty", b"")


def unusual_environment(context, entries, words):
    """Runs words with exactly these entries, which no shell passes on."""
    helper = context.helper("unusual_environment.py")
    data = b"".join(entry + b"\0" for entry in entries)
    return data, context.run((context.python, helper, "usual", *words), tool=False, data=data)


def _show(context):
    """A command that prints what the kernel has given to it. It is found without `PATH`."""
    return context.remote.check("command -v cat", "tester").strip(), "/proc/self/environ"


def _expect_environment(context, words, tool, is_text=True):
    """The newest record contains exactly what the command has printed."""
    context.expect("001/FR-004", "end", "exited 0", tool.end)
    context.expect("001/FR-010", "messages of the tool", (), tool.messages)
    run = context.expect_record(words, tool)
    recorded, form = run and run.environment or (None, None)
    context.expect("006/FR-001", "environment in the record", tool.stdout, recorded)
    context.expect("006/FR-002", "it is stored as text", is_text, form)
    return run


def usual_environment(context):
    """Goal: the record contains the environment that the command received (006/FR-001). Method: a
    login of a user with one more variable, whose command prints its environment."""
    words = _show(context)
    tool = context.run((RECORD, *words), tool=True, env={"MARK": "as usual"})
    entries = tool.stdout.split(b"\0")
    context.evidence("the command has the variable", b"MARK=as usual" in entries,
                     f"{len(entries) - 1} variables")
    _expect_environment(context, words, tool)


def _unusual(entries, is_text):
    def run(context):
        """Goal: every entry can be restored exactly, and the command gets it as without the tool
        (006/FR-002, FR-012). Method: a program that asks the system directly gives the entries to
        the command, once without the tool and once with it."""
        words = _show(context)
        data, direct = unusual_environment(context, entries, words)
        context.evidence("the command has the unusual entries", direct.stdout == data,
                         direct.stdout)
        _, tool = unusual_environment(context, entries, (TOOL, RECORD, *words))
        context.expect("006/FR-012", "environment of the command", direct.stdout, tool.stdout)
        _expect_environment(context, words, tool, is_text)
    return run


def _files_with(context, text):
    store, folder = records.default_store(), context.folder / "searched"
    return records.files_with(context.remote, store, folder, text.encode())


def without_the_flag(context):
    """Goal: without the flag, no variable gets into the store, also right after a run with it
    (006/FR-007, FR-008). Method: a value that the command has but does not print. A run with the
    flag shows that the search would have found it."""
    value = "marker-7c41f09b"  # In no other part, because all of them use the same store.
    words, env = ("sh", "-c", "echo ${#MARK}"), {"MARK": value}
    number = 0
    for flags in ((), (RECORD,), ()):
        tool = context.run((*flags, *words), tool=True, env=env)
        context.evidence(f"the command has the variable, flags: {len(flags)}",
                         tool.stdout == b"%d\n" % len(value), tool.stdout)
        run = context.expect_record(words, tool)
        number += 1
        if flags:
            found = _files_with(context, value)
            context.evidence("with the flag, the search finds the value", found != [], found)
            context.expect("006/FR-005", "it is known that it was recorded", True,
                           run is not None and run.environment is not None)
            continue
        context.expect("006/FR-007", f"environment in record {number}", None,
                       run and run.environment)
        if number == 1:
            context.expect("006/FR-007", "files of the store with the value", [],
                           _files_with(context, value))
    with_environment = [run.environment is not None for run in context.records().runs[-3:]]
    context.expect("006/FR-008", "runs with an environment", [False, True, False],
                   with_environment)


def both_flags(context):
    """Goal: both flags work together in any order (006/FR-013). Method: both orders, and one flag
    twice. Without the flags, the same place gives another answer about Git."""
    words = _show(context)
    context.compare(("sh", "-c", "exit 0"))
    git = context.records().runs[-1].git
    context.evidence("without the flags", git is not None and git[0] != "off", git)
    for flags in (("--no-git", RECORD), (RECORD, "--no-git"), (RECORD, "--no-git", RECORD)):
        tool = context.run((*flags, *words), tool=True)
        run = _expect_environment(context, words, tool)
        context.expect("006/FR-013", f"Git information with {' '.join(flags)}",
                       ("off", None, None, None, None), run and run.git)


SCENARIOS = (
    scenarios.Scenario("C15", "two users", ("001/FR-018", "001/FR-019"), (
        scenarios.Part("everything is readable by others", two_users),)),
    scenarios.Scenario("C16", "other accounts", ("001/FR-018", "001/FR-021"), (
        scenarios.Part("administrator for a user", on_behalf_of_a_user),
        scenarios.Part("account without a home", without_a_home))),
    scenarios.Scenario("C17", "program without permission", ("001/FR-005", "001/FR-012"), (
        scenarios.Part("file system with noexec", program_without_permission),)),
    scenarios.Scenario(
        "C18", "containers", ("001/FR-003", "001/FR-004", "001/FR-009", "001/FR-021",
                              "004/FR-010"), (
            scenarios.Part("podman", container),
            scenarios.Part("repository in podman", repository_in_a_container),
            scenarios.Part("without devices", without_devices)), packages=("podman",)),
    scenarios.Scenario("C19", "limits", (
        "001/FR-005", "001/FR-021", "001/FR-024", "001/FR-025"), (
        scenarios.Part("few open files", few_files),
        scenarios.Part("no more processes", no_more_processes),
        scenarios.Part("little memory", little_memory))),
    scenarios.Scenario("C20", "clock is changed", ("001/FR-013",), (
        scenarios.Part("forward", _clock(3_600)), scenarios.Part("back", _clock(-3_600)))),
    scenarios.Scenario(
        "C21", "bytes that are not text", ("001/FR-001", "001/FR-003", "001/FR-013", "001/FR-014"),
        (scenarios.Part("three language settings", bytes_that_are_not_text),)),
    scenarios.Scenario(
        "C27", "preloaded library", ("001/FR-002", "003/FR-001", "003/FR-006"),
        (scenarios.Part("library of the system", preloaded_library),)),
    scenarios.Scenario(
        "C32", "environment variables",
        ("006/FR-001", "006/FR-002", "006/FR-005", "006/FR-007", "006/FR-008", "006/FR-012",
         "006/FR-013", "006/FR-021"),
        (scenarios.Part("as usual", usual_environment),
         scenarios.Part("unusual entries", _unusual(UNUSUAL, True)),
         scenarios.Part("bytes that are not text", _unusual((*UNUSUAL, b"BYTES=\xff\xfe"), False)),
         scenarios.Part("without the flag", without_the_flag),
         scenarios.Part("both flags", both_flags))),
)
