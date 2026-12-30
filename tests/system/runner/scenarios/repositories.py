"""C29 to C31: Git repositories, with the supplier's Git as the witness, and stores of the version
before Git information was recorded."""

import shlex
import sqlite3
import statistics

from runner import places, records, scenarios
from runner.machine import STORE_FOLDER, TOOL
from runner.scenarios import storage

SMALL = ("/bin/sh", "-c", "echo text; echo more >&2; exit 3")
# A busy or emulated system can need longer than usual. How long the tool waits is part of C31.
ENV = {"LOGRUN_GIT_WAIT_MS_MAX": "10000"}
IDENTITY = "-c user.name=Tester -c user.email=tester@example.invalid"
# For a submodule from a folder of the same computer.
TRUST = "-c protocol.file.allow=always"
TRACE = "/tmp/trace"
# What services are often restricted to. The program must not gain rights, and other calls fail.
RESTRICTIONS = ("SystemCallFilter=@system-service", "SystemCallErrorNumber=EPERM",
                "NoNewPrivileges=yes", "RestrictNamespaces=yes")
LIMIT_MS = 100  # The default.
TOLERANCE_MS = 10  # 004/SC-003
OUTSIDE = ("no_repository", None, None, None, None)


def in_folder(context, folder, script, user="tester"):
    return context.remote.check(f"cd {folder} && {script}", user)


def commit_all(context, folder, user="tester"):
    in_folder(context, folder, f"git add --all && git {IDENTITY} commit --quiet -m text", user)


def make_repository(context, name, user="tester", parent="/srv"):
    """A repository with two files and one commit. Returns its folder."""
    folder = f"{parent}/{name}"
    context.remote.check(f"mkdir -p {folder}/below && chown -R {user} {folder}")
    files = "echo one >a && echo two >below/b"
    in_folder(context, folder, f"{files} && git init --quiet 2>&1", user)
    commit_all(context, folder, user)
    return folder


def _contents(context, folder):
    """Changes with any file of the repository, also with those of Git, and with their times."""
    script = f"{context.python} {context.helper('fingerprint.py')}"
    return in_folder(context, folder, script, "root")


def _plain(context, folder):
    """What Git says without the tool: the commit, and whether files are modified or new."""
    script = "git rev-parse HEAD && git status --porcelain"
    commit, *lines = in_folder(context, folder, script).splitlines()
    new = [line for line in lines if line.startswith("?? ")]
    return commit, len(new) < len(lines), bool(new)


def _record(context, title, folder, top=None, env=None):
    """Runs a command in a folder, both ways. Returns the Git information in the record. The tool
    comes before plain Git, which would do some of its work."""
    before = _contents(context, top or folder)
    _, _, run = context.compare(SMALL, folder=folder, env={**ENV, **(env or {})})
    after = _contents(context, top or folder)
    context.expect("004/FR-009", f"files of the repository: {title}", before, after)
    return run.git


def _expect_state(context, title, modified, untracked, folder, top=None):
    """The record contains what plain Git says, and that is what the part has prepared."""
    found = _record(context, title, folder, top)
    commit, *state = _plain(context, folder)
    context.evidence(f"Git on `{title}`", state == [modified, untracked], state)
    expected = ("complete", None, commit, modified, untracked)
    context.expect("004/FR-003", title, expected, found)


def states(context):
    """Goal: commit and state are those that Git shows (004/FR-002, FR-003), and nothing in the
    repository changes (004/FR-009). Method: one change after the other."""
    context.notes.append(context.remote.check("git --version").strip())
    folder = make_repository(context, "states")
    _expect_state(context, "clean", False, False, folder)
    in_folder(context, folder, "touch -t 200101010000 a")
    before = _contents(context, folder)
    _expect_state(context, "only the time changed", False, False, folder)
    context.evidence("plain Git writes into the repository", before != _contents(context, folder))
    in_folder(context, folder, "echo more >>a")
    _expect_state(context, "modified", True, False, folder)
    _expect_state(context, "from a folder below", True, False, f"{folder}/below", folder)
    in_folder(context, folder, "echo new >c")
    _expect_state(context, "modified and untracked", True, True, folder)
    in_folder(context, folder, "git checkout --quiet a")
    _expect_state(context, "untracked", False, True, folder)
    in_folder(context, folder, "git add c")
    _expect_state(context, "added", True, False, folder)
    commit_all(context, folder)
    _expect_state(context, "the next commit", False, False, folder)


def without_repository_or_git(context):
    """Goal: a folder outside and a computer without Git are recorded as such (004/FR-005).
    Method: a folder of its own, and a `PATH` without programs."""
    folder, outside = make_repository(context, "without-git"), "/srv/outside"
    context.remote.check(f"mkdir -p {outside}")
    answer = context.remote.run(f"cd {outside} && git status", "tester")
    context.evidence("Git finds no repository", b"not a git repository" in answer.stderr,
                     answer.stderr)
    context.expect("004/FR-005", "outside", OUTSIDE, _record(context, "outside", outside))
    path = {"PATH": "/srv/no-programs"}
    answer = context.run(("/bin/sh", "-c", "command -v git"), tool=False, env=path)
    context.evidence("there is no Git in `PATH`", not answer.stdout and answer.end != "exited 0",
                     answer.end)
    expected = ("incomplete", "git is not installed", None, None, None)
    found = _record(context, "without Git", folder, env=path)
    context.expect("004/FR-005", "without Git", expected, found)
    found = _record(context, "outside, without Git", outside, env=path)
    context.expect("004/FR-005", "outside, without Git", OUTSIDE, found)


def submodule(context):
    """Goal: a change in a submodule counts, as with Git (004/FR-003).
    Method: a submodule that is clean, then has a new file, and then a modified one."""
    inner, folder = make_repository(context, "inner"), make_repository(context, "outer")
    in_folder(context, folder, f"git {TRUST} submodule --quiet add {inner} inner 2>&1")
    commit_all(context, folder)
    _expect_state(context, "clean submodule", False, False, folder)
    in_folder(context, folder, "echo new >inner/c")
    _expect_state(context, "new file in the submodule", True, False, folder)
    in_folder(context, folder, "rm inner/c && echo more >>inner/a")
    _expect_state(context, "modified file in the submodule", True, False, folder)
    _expect_state(context, "inside the submodule", True, False, f"{folder}/inner", folder)


def other_owner(context):
    """Goal: Git's protection against repositories of others holds, and its exceptions too
    (004/FR-001). Method: a repository of `second`, before and after `tester` trusts it."""
    folder = make_repository(context, "of-second", "second")
    found = _record(context, "other owner", folder)
    answer = context.remote.run(f"cd {folder} && git status", "tester")
    context.evidence("Git refuses the repository", answer.status == 128, answer.stderr)
    expected = ("incomplete", "the repository belongs to another user", None, None, None)
    context.expect("004/FR-005", "other owner", expected, found)
    context.remote.check(f"git config --global --add safe.directory {folder}", "tester")
    _expect_state(context, "trusted", False, False, folder)


def _expect_no_start(context, title, folder, expected):
    """The tool does not start the program that leaves the trace, but plain Git does."""
    context.remote.check(f"rm -f {TRACE}")
    found = _record(context, title, folder)
    trace = context.remote.run(f"cat {TRACE}").stdout
    context.expect("004/FR-010", f"starts of the program: {title}", b"", trace)
    commit, *_ = _plain(context, folder)
    trace = context.remote.run(f"cat {TRACE}").stdout
    context.evidence(f"plain Git starts the program: {title}", b"started" in trace, trace)
    lookup, problem, modified, untracked = expected
    context.expect("004/FR-010", title, (lookup, problem, commit, modified, untracked), found)


def named_programs(context):
    """Goal: no program is started that a repository names (004/FR-010). Method: a program that
    leaves a trace, once as a monitor for changes and once as a filter for a file."""
    program = "/usr/local/bin/leaves-a-trace"
    script = f"#!/bin/sh\necho started >>{TRACE}\n[ $# -gt 0 ] || tr a-y b-z\n"
    context.remote.check(f"cat >{program} && chmod 755 {program}", data=script.encode())
    folder = make_repository(context, "monitor")
    in_folder(context, folder, f"git config core.fsmonitor {program}")
    _expect_no_start(context, "monitor", folder, ("complete", None, False, False))
    folder = make_repository(context, "filter")
    in_folder(context, folder, f"git config filter.x.clean {program} && echo '/a filter=x' "
                         ">.gitattributes && touch a")
    commit_all(context, folder)
    in_folder(context, folder, "touch -t 200101010000 a")
    unknown = ("incomplete", "an external program is needed", None, False)
    _expect_no_start(context, "filter", folder, unknown)


def restricted_service(context):
    """Goal: the lookup works in a service whose system calls are restricted (004/FR-007).
    Method: the same command with and without the tool, in a repository with a change."""
    manager = context.machine.system.service_manager
    if manager != "systemd":
        context.evidence("this service manager cannot restrict system calls", manager == "openrc",
                         manager)
        return
    folder = make_repository(context, "service")
    in_folder(context, folder, "echo more >>a")
    path = context.remote.check("echo $PATH", "tester").strip()
    options = [f"--setenv={name}={value}" for name, value in {**ENV, "PATH": path}.items()]
    for setting in ("User=tester", f"WorkingDirectory={folder}", *RESTRICTIONS):
        options += ["-p", setting]
    start = f"systemd-run --wait --pipe --quiet --collect {shlex.join(options)}"
    script = "grep Seccomp: /proc/self/status; echo more >&2; exit 3"
    before = _contents(context, folder)
    direct, tool = [context.remote.run(f"{start} {program} /bin/sh -c {shlex.quote(script)}")
                    for program in ("", TOOL)]
    context.evidence("system calls are filtered", direct.stdout == b"Seccomp:\t2\n", direct.stdout)
    for name in ("status", "stdout", "stderr"):
        context.expect("004/FR-007", f"{name} of the service", getattr(direct, name),
                       getattr(tool, name))
    context.expect("004/FR-007", "status of the service", 3, tool.status)
    context.expect("004/FR-009", "files of the repository", before, _contents(context, folder))
    commit, *_ = _plain(context, folder)
    runs = context.records().runs
    context.expect("004/FR-003", "record of the service", ("complete", None, commit, True, False),
                   runs[-1].git)
    context.forget_runs(len(runs))  # The next part counts from here.


def without_git_information(context):
    """Goal: with `--no-git`, nobody looks, and the next run has the information again (004/FR-016,
    FR-017). Method: a repository with a change, and a `git` that leaves a trace."""
    folder, programs = make_repository(context, "flag"), "/srv/flag-programs"
    in_folder(context, folder, "echo more >>a")
    path = context.remote.check("echo $PATH", "tester").strip()
    script = f"#!/bin/sh\necho started >>{TRACE}\nPATH='{path}' exec git \"$@\"\n"
    context.remote.check(f"rm -f {TRACE}; mkdir -p {programs}; cat >{programs}/git; "
                         f"chmod 755 {programs}/git", data=script.encode())
    env = {**ENV, "PATH": f"{programs}:{path}"}
    before = _contents(context, folder)
    direct = context.run(SMALL, tool=False, folder=folder, env=env)
    tool = context.run(("--no-git", *SMALL), tool=True, folder=folder, env=env)
    context.expect_same(direct, tool)
    context.expect("001/FR-010", "messages of the tool", (), tool.messages)
    run = context.expect_record(SMALL, direct)
    context.expect("004/FR-016", "record with the flag", ("off", None, None, None, None), run.git)
    context.expect("004/FR-009", "files of the repository", before, _contents(context, folder))
    trace = context.remote.run(f"cat {TRACE}").stdout
    context.expect("004/FR-016", "starts of Git with the flag", b"", trace)
    found = _record(context, "next run without the flag", folder, env=env)
    trace = context.remote.run(f"cat {TRACE}").stdout
    context.evidence("without the flag, this Git is started", b"started" in trace, trace)
    commit, *_ = _plain(context, folder)
    context.expect("004/FR-017", "next run without the flag",
                   ("complete", None, commit, True, False), found)


EARLIER_RUNS = 1_000
# Runs with an argument and output, as the first version has recorded them.
_FILL = f"""
WITH RECURSIVE numbers (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers
    WHERE n < {EARLIER_RUNS})
INSERT INTO runs (command, started_at_us, duration_us, recording, outcome, exit_code,
    stdout_size_bytes)
SELECT 'command', n, n, 'complete', 'exited', n % 256, 6 FROM numbers;
INSERT INTO run_arguments (run_id, position, value) SELECT run_id, 1, 'argument' FROM runs;
INSERT INTO run_output (run_id, stream, offset_bytes, arrival_order, arrived_us, bytes)
SELECT run_id, 1, 0, 0, 1, CAST('output' AS BLOB) FROM runs;
"""


def _earlier_store(folder):
    """The file of a store that the first version has created, before there were Git information and
    environments. It is made here, because the SQLite of some systems is too old for it."""
    layout, mark, later = (places.PROJECT / "src" / "store.sql").read_text().partition(
        "-- The tables from here on")
    assert mark and "run_git" in later and "run_environment" in later
    path = folder / "earlier.db"
    path.unlink(missing_ok=True)
    database = sqlite3.connect(path)
    database.executescript(f"{layout}{_FILL}PRAGMA journal_mode = WAL;")
    found = database.execute("SELECT count(*) FROM sqlite_schema "
                             "WHERE name IN ('run_git', 'run_environment')")
    [count] = found.fetchone()
    database.close()
    return path.read_bytes(), count


def is_late(git, right):
    """Whether the time limit for the lookup was reached, and everything that is known is right."""
    if git is None or git[:2] != ("incomplete", "the time limit was reached"):
        return False
    return all(fact in (None, known) for fact, known in zip(git[2:], right[2:]))


def _expect_environments(context, new):
    """Exactly the runs with the flag have an environment."""
    with_flag, with_environment = [], []
    for run in new:
        number = int(run.arguments[-1].rpartition(" ")[2])
        if number % 2 == 1:
            with_flag.append(number)
        if run.environment is not None:
            with_environment.append(number)
            context.require("006/FR-017", "the environment is that of the run",
                            b"LOGRUN_GIT_WAIT_MS_MAX=10000\0" in run.environment[0], number)
    context.expect("006/FR-017", "runs with an environment", with_flag, with_environment)
    if not context.is_emulated:
        context.expect("006/FR-017", "their number", 50, len(with_environment))


def earlier_store(context):
    """Goal: many first runs of this version prepare an earlier store together, even if one of them
    is killed, and nothing in it gets lost (001/FR-020, 004/FR-013, 006/FR-017). Method: a store
    with 1,000 runs, then 100 runs in a repository that wait for each other, every second of them
    with an environment, and one more that is killed."""
    folder, store = make_repository(context, "for-many"), records.default_store()
    data, tables = _earlier_store(context.folder)
    context.remote.check(f"umask 077; mkdir -p {store.rpartition('/')[0]} && cat >{store}",
                         "tester", data=data)
    before = context.records().runs
    context.evidence("earlier runs, and tables for Git information and environments",
                     (len(before), tables) == (EARLIER_RUNS, 0), (len(before), tables))
    killed = f"{TOOL} true & sleep 0.005; kill -KILL $!"
    script = f"cd {folder}; export LOGRUN_GIT_WAIT_MS_MAX=10000; {killed}\n"
    answer = context.remote.run(script + storage.at_once(100, None, "--record-env"), "tester")
    lines = [line for line in answer.stderr.splitlines() if b"Killed" not in line]
    context.evidence("runs at the same time", lines[-1:] == [b"100"], answer.stderr)
    expected = [b"run %d" % number for number in range(100)]
    context.expect("001/FR-003", "output of all runs", sorted(expected),
                   sorted(answer.stdout.splitlines()))
    after = context.records().runs
    context.require("004/FR-013", "earlier records are unchanged", after[:EARLIER_RUNS] == before,
                    "a difference")
    new = [run for run in after[EARLIER_RUNS:] if run.command == "sh"]
    commit, *_ = _plain(context, folder)
    right = ("complete", None, commit, False, False)
    if context.is_emulated:
        storage.expect_complete_or_reported(context, new, lines[:-1], 100)
        late = [run.git for run in new if run.git != right]
        context.expect("004/FR-013", "Git information in the new records", [],
                       [git for git in late if not is_late(git, right)])
    else:
        context.expect("001/FR-020", "messages of the tool", [], lines[:-1])
        context.expect("001/FR-020", "output in the new records", sorted(expected),
                       sorted(run.stdout.strip() for run in new if run.recording == "complete"))
        context.expect("004/FR-013", "Git information in the new records", {right},
                       {run.git for run in new})
    _expect_environments(context, new)
    context.require("001/FR-020", "at most the killed one in addition",
                    len(after) <= EARLIER_RUNS + 101, len(after))
    context.evidence_seen.append(f"records in total: {len(after)}")


def stopped_disk(context):
    """Goal: a repository on a disk that does not answer delays the command by no more than the
    time limit (004/FR-008). Method: a program that is already in the repository starts commands
    there while the disk stands still, in turns with and without the lookup."""
    guest, remote = context.machine, context.remote
    folder = make_repository(context, "repository", parent=STORE_FOLDER)
    helper, begin = context.helper("start_delay.py"), "/tmp/begin"
    words = f"{TOOL} /bin/sh -c 'echo started; exit 3'"
    line = f"cd {folder} && {context.python} {helper}"
    running = remote.start(f"echo ready; {line} {begin} {words}", "tester")
    try:
        running.wait_for_output()
        running.sleep_until(running.elapsed_s() + 1)  # Now it has changed to the folder.
        remote.check("sync; echo 3 >/proc/sys/vm/drop_caches")
        guest.disk.pause()
        remote.check(f"touch {begin}")
        found = running.wait().stdout.decode().split("\n")[1:-1]
    finally:
        guest.disk.resume()
    state, denied_ms = found[-1].split()
    context.evidence("another program waits for the disk (D)", state == "D", state)
    runs = [entry.split() for entry in found[:-1]]
    context.expect("004/FR-008", "status of each command", [["3", "3"]] * 10,
                   [run[1::2] for run in runs])
    without_ms, with_ms = [statistics.median(float(run[column]) for run in runs)
                           for column in (0, 2)]
    delay_ms = with_ms - without_ms
    context.require_time("004/FR-008", f"delay of at most {LIMIT_MS + TOLERANCE_MS} ms",
                         delay_ms <= LIMIT_MS + TOLERANCE_MS, f"{delay_ms:.1f} ms")
    context.notes.append(f"start after {with_ms:.1f} ms, {without_ms:.1f} ms without the lookup, "
                         f"processor denied for {denied_ms} ms")
    unknown = ("incomplete", "the time limit was reached", None, None, None)
    off = ("off", None, None, None, None)
    context.expect("004/FR-005", "records", [("complete", off), ("complete", unknown)] * 10,
                   [(run.recording, run.git) for run in context.records().runs])
    left = remote.run("for i in $(seq 100); do pgrep '^(git|logrun)$' >/dev/null || exit 0; "
                      "sleep 0.1; done; pgrep -l '^(git|logrun)$'").text
    context.expect("004/FR-008", "processes that are left once the disk is back", "", left)


SCENARIOS = (
    scenarios.Scenario(
        "C29", "Git repositories",
        ("004/FR-001", "004/FR-002", "004/FR-003", "004/FR-005", "004/FR-007", "004/FR-009",
         "004/FR-010", "004/FR-015", "004/FR-016", "004/FR-017"),
        (scenarios.Part("states", states),
         scenarios.Part("no repository, no Git", without_repository_or_git),
         scenarios.Part("submodule", submodule),
         scenarios.Part("repository of another user", other_owner),
         scenarios.Part("named programs", named_programs),
         scenarios.Part("restricted service", restricted_service),
         scenarios.Part("flag --no-git", without_git_information)),
        packages=("git",), duration_s=60),
    scenarios.Scenario(
        "C30", "store of an earlier version", ("001/FR-020", "004/FR-013", "006/FR-017"),
        (scenarios.Part("100 runs, one is killed", earlier_store),), packages=("git",)),
    scenarios.Scenario(
        "C31", "repository on a stopped disk", ("004/FR-005", "004/FR-008"),
        (scenarios.Part("disk stops before the run", stopped_disk),),
        store_disk=True, packages=("git",), depends_on_time=True, needs_quiet=True,
        duration_s=30),
)
