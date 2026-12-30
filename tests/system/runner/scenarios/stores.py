"""C22 to C24: stores are read with the supplier's database client, move between systems, and are
used on a kernel with large pages."""

import dataclasses
import re
import shlex

from runner import places, records, scenarios
from runner.machine import TOOL
from runner.scenarios import basic, repositories, restricted, storage

STORE = records.default_store()
CLIENT_MIN = (3, 37)  # Older versions cannot open the store, because its tables are strict.


# For each statement of the README, a part that is in no other one.
STATEMENTS = {
    "failed runs": "(outcome <> 'exited' OR exit_code <> 0)",
    "stdout": "group_concat",
    "arguments": "SELECT position, value",
    "runs of a commit": "4a4afad",
    "unchanged code": "modified = 0",
    "variable": "key = 'CC'",
    "differences": "run_id IN (41, 42)",
    "runs with a value": "json_extract",
    "deletion": "DELETE FROM runs ",
    "removal": "DELETE FROM run_environment",
    "nothing is left": "VACUUM",
}


def queries(text):
    """The statements of the README by their names in `STATEMENTS`."""
    section = text.partition("\n## Look up runs\n")[2].partition("\n## ")[0]
    listed = re.findall(r"```sql\n(.*?)```", section, re.DOTALL)
    found = {}
    for name, part in STATEMENTS.items():
        # The deletion of a run also deletes its environment, but it is found first.
        fitting = [sql for sql in listed if part in sql and sql not in found.values()]
        if len(fitting) != 1:
            raise ValueError(f"{len(fitting)} statements in the README contain '{part}'")
        found[name] = fitting[0]
    if len(listed) != len(found):
        raise ValueError(f"the README has {len(listed)} statements, and {len(found)} are known")
    return found


def _query(context, sql):
    answer = context.remote.run(f"sqlite3 {STORE}", "tester", sql.encode())
    context.expect("001/FR-023", "the client reports no error", (0, b""),
                   (answer.status, answer.stderr))
    return answer.stdout


def _read_readme(context):
    version = context.remote.check("sqlite3 --version").split()[0]
    is_new = tuple(map(int, version.split(".")[:2])) >= CLIENT_MIN
    context.evidence("version of the supplier's client", is_new, version)
    return queries((places.PROJECT / "README.md").read_text())


def _path_with_make(context):
    """Installs a `make` that ends with the status it is given. Returns the value of `PATH`."""
    context.remote.check("mkdir -p /tmp/programs; cat >/tmp/programs/make; "
                         "chmod -R 755 /tmp/programs", data=b"#!/bin/sh\nexit $1\n")
    return f"/tmp/programs:{context.remote.check('echo $PATH', 'tester')}"


def failed_runs(context):
    """Goal: the README's query for failed runs works with the supplier's client (001/FR-023).
    Method: three runs, of which one is a failed `make`."""
    query = _read_readme(context)["failed runs"]
    path = _path_with_make(context)
    for words in (("make", "0"), ("make", "2"), ("sh", "-c", "exit 2")):
        context.run(words, tool=True, env={"PATH": path})
    lines = _query(context, query).decode().splitlines()
    row = r"2\|\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\|\d+\|exited\|2\|"
    context.require("001/FR-023", "only the failed `make`",
                    len(lines) == 1 and re.fullmatch(row, lines[0]) is not None, lines)


def output_and_arguments(context):
    """Goal and method: the same for output, arguments and deletion, with a run in between that
    must stay."""
    documented = _read_readme(context)
    older = context.records().runs
    context.forget_runs(len(older))
    script = "printf 'first\\nsecond: gr\\303\\274n\\n'; sleep 0.1; printf '\\377\\000\\n'"
    context.compare(("sh", "-c", "echo stays"))
    _, tool, run = context.compare(("sh", "-c", script, "a name", ""))
    number = str(run.run_id)
    output, arguments, deletion = [
        documented[name].replace("run_id = 42", f"run_id = {number}")
        for name in ("stdout", "arguments", "deletion")]
    context.require("001/FR-023", "the output is shown",
                    _query(context, output).startswith("first\nsecond: grün\n".encode()), "other")
    changed = re.sub(r"CAST\(group_concat.* AS BLOB\)", r"writefile('/tmp/stdout.bin', \g<0>)",
                     output)
    context.expect("001/FR-023", "size of the written file", f"{len(tool.stdout)}\n".encode(),
                   _query(context, changed))
    context.expect("001/FR-023", "the written file", tool.stdout,
                   context.remote.run("cat /tmp/stdout.bin").stdout)
    expected = "".join(f"{position}|{value}\n" for position, value in enumerate(run.arguments, 1))
    context.expect("001/FR-023", "arguments", expected.encode(), _query(context, arguments))
    _query(context, deletion)
    left = [found.stdout for found in context.records().runs[len(older):]]
    context.expect("001/FR-023", "runs after the deletion", [b"stays\n"], left)


def runs_of_a_commit(context):
    """Goal: the README's queries for runs of a commit and on unchanged code work with the
    supplier's client (004/FR-012). Method: `make` on two commits, once with a changed file."""
    documented = _read_readme(context)
    of_commit, unchanged = documented["runs of a commit"], documented["unchanged code"]
    env = {**repositories.ENV, "PATH": _path_with_make(context)}
    folder = repositories.make_repository(context, "for-queries")
    commits = []
    for status, change in (("0", "true"), ("2", "echo more >>a"), ("2", None)):
        if change is None:
            repositories.commit_all(context, folder)
        else:
            repositories.in_folder(context, folder, change)
        context.run(("make", status), tool=True, folder=folder, env=env)
        commits.append(repositories.in_folder(context, folder, "git rev-parse HEAD").strip())
    context.evidence("three runs on two commits", commits[0] == commits[1] != commits[2], commits)
    first, second, third = [run.run_id for run in context.records().runs[-3:]]
    lines = _query(context, of_commit.replace("4a4afad", commits[0][:7])).decode().splitlines()
    rows = [line.split("|") for line in lines]
    expected = [[str(first), "make", "0", "0", "exited", "0"],
                [str(second), "make", "1", "0", "exited", "2"]]
    context.expect("004/FR-012", "runs of the first commit", expected,
                   [row[:1] + row[2:] for row in rows])
    expected = f"{first}|{commits[0]}|exited|0\n{third}|{commits[2]}|exited|2\n"
    context.expect("004/FR-012", "runs on unchanged code", expected.encode(),
                   _query(context, unchanged))


def _runs_with_environments(context):
    """Runs that differ in every way: two logins with the flag, one without it, one with unusual
    entries, and one with bytes that are not text. Returns the numbers of the runs."""
    older = len(context.records().runs)
    env = {"CC": "gcc", "OLD": "1", "SAME": "x", "EMPTIED": "full", "LINES": "a\nb"}
    later = {"CC": "clang", "NEW": "1", "SAME": "x", "EMPTIED": "", "LINES": "a\nb"}
    record = restricted.RECORD
    context.run((record, "true"), tool=True, env=env)
    context.run((record, "true"), tool=True, env=later)
    context.run(("true",), tool=True, env=later)
    data = []
    for entries in (restricted.UNUSUAL, (*restricted.UNUSUAL, b"BYTES=\xff")):
        words = (TOOL, record, "/bin/sh", "-c", "exit 0")
        sent, tool = restricted.unusual_environment(context, entries, words)
        context.expect("001/FR-010", "messages of the tool", (), tool.messages)
        data.append(sent)
    runs = context.records().runs[older:]
    recorded = [run.environment for run in runs[-2:]]
    is_right = recorded == [(data[0], True), (data[1], False)]
    context.evidence("unusual entries are recorded", is_right,
                     f"{len(restricted.UNUSUAL)} entries")
    context.expect("001/FR-012", "new records", 5, len(runs))
    return [run.run_id for run in runs], data[1]


def _without_login(text):
    """Two logins differ in the variables that describe them."""
    return [line for line in text.splitlines() if not line.startswith(("SSH_", "XDG_"))]


def environments(context):
    """Goal: the README's statements about environments work with the supplier's client and give the
    right answers, also for unusual entries (006/FR-011, FR-019). Method: five different runs."""
    documented = _read_readme(context)
    (first, second, without, unusual, not_text), data = _runs_with_environments(context)

    def ask(name, *changes):
        sql = documented[name]
        for old, new in changes:
            assert old in sql, f"'{old}' is not in the statement"
            sql = sql.replace(old, str(new))
        return _query(context, f".nullvalue NULL\n{sql}").decode()

    def variable(run_id, name):
        return ask("variable", ("42", run_id), ("'CC'", f"'{name}'"))

    def with_value(name, value):
        return ask("runs with a value", ('"CC"', f'"{name}"'), ("'clang'", value))

    cases = (
        ("a variable", "CC|clang\n", variable(second, "CC")),
        ("a variable that is not set", "", variable(second, "OLD")),
        ("a run without the flag", "", variable(without, "CC")),
        ("an empty value", "EMPTIED|\n", variable(second, "EMPTIED")),
        ("a value of several lines", "LINES|a\nb\n", variable(first, "LINES")),
        ("a repeated name", "TWICE|1\nTWICE|2\n", variable(unusual, "TWICE")),
        ("an entry without an equals sign", "no-equals-sign|NULL\n",
         variable(unusual, "no-equals-sign")),
        ("a shell function", "BASH_FUNC_f%%|() {  echo\n}\n", variable(unusual, "BASH_FUNC_f%%")),
        ("differences", ["CC|gcc|clang", "EMPTIED|full|", "NEW|NULL|1", "OLD|1|NULL"],
         _without_login(ask("differences", ("41", first), ("42", second)))),
        ("no differences", [], _without_login(ask("differences", ("41", first), ("42", first)))),
        ("runs with a value", f"{second}|true|exited|0\n", with_value("CC", "'clang'")),
        ("runs with an empty value", f"{unusual}|/bin/sh|exited|0\n", with_value("EMPTY", "''")),
        ("runs with a special name", f"{unusual}|/bin/sh|exited|0\n",
         with_value("BASH_FUNC_f%%", "'() {  echo' || char(10) || '}'")),
        ("runs with a value that none has", "", with_value("CC", "'icc'")),
    )
    for name, expected, actual in cases:
        context.expect("006/FR-019", name, expected, actual)
    _read_bytes(context, documented["variable"], not_text, data)
    _remove(context, ask, (first, second, unusual, not_text))


def _read_bytes(context, query, number, data):
    """What the README says about an environment that is not stored as text."""
    sql = query.replace("42", str(number)).encode()
    answer = context.remote.run(f"sqlite3 {STORE}", "tester", sql)
    context.require("006/FR-019", "the documented error for bytes that are not text",
                    b"malformed JSON" in answer.stderr, answer.text)
    text = (places.PROJECT / "README.md").read_text()
    [write] = re.findall(r"`(SELECT writefile\([^`]*;)`", text)
    [show] = re.findall(r"`(tr [^`]*)`", text)
    size = _query(context, write.replace("42", str(number))
                  .replace("'environment'", "'/tmp/environment'"))
    context.expect("006/FR-019", "size of the written file", f"{len(data)}\n".encode(), size)
    shown = context.remote.run(f"cd /tmp && {show}", "tester").stdout
    context.expect("006/FR-019", "the written file", data.replace(b"\0", b"\n"), shown)


def _files_with(context, data):
    return records.files_with(context.remote, STORE, context.folder / "searched", data)


def _remove(context, ask, numbers):
    """Removes the environment of one run and then all, and searches the files."""
    first, *others = numbers
    name = b"BASH_FUNC_f"
    context.evidence("the search finds a variable before", _files_with(context, name) != [])
    before = [dataclasses.replace(run, environment=None) for run in context.records().runs]
    context.expect("006/FR-011", "answer to the removal", "", ask("removal", ("42", first)))
    left = [run.run_id for run in context.records().runs if run.environment is not None]
    context.expect("006/FR-011", "runs with an environment", others, left)
    context.expect("006/FR-011", "answer to the removal of all", "",
                   ask("removal", (" WHERE run_id = 42", "")))
    context.expect("006/FR-011", "answer that nothing is left", "0|0|0\n", ask("nothing is left"))
    context.expect("006/FR-011", "files that still contain a variable", [],
                   _files_with(context, name))
    context.expect("006/FR-011", "the rest of the records", before, list(context.records().runs))


def _origin(system):
    """Alpine has another C library and other tools than the rest."""
    return "debian-13" if system.full_name.startswith("alpine") else "alpine-3.25"


def _move(source, target, folder):
    """Copies a store from one system to another, as a user would do with its files."""
    path = records.copy(source.remote, STORE, folder)
    place = shlex.quote(STORE.rpartition("/")[0])
    target.remote.check(f"rm -rf {place}; umask 077; mkdir -p {place}", "tester")
    for file in sorted(path.parent.glob("logrun.db*")):
        target.remote.check(f"umask 077; cat >{place}/{file.name}", "tester", file.read_bytes())


def moved_store(context):
    """Goal: a store works on another system and after its return (001/FR-023, 003/FR-004).
    Method: a second machine with another system makes it, and both continue it in turn."""
    here = context.machine
    who = ("sh", "-c", "uname -m; cat /etc/os-release")
    count = 0
    with context.other_machine() as there:
        for machine, other in ((there, here), (here, there), (there, None)):
            direct = context.on(machine).run(who, tool=False)
            tool = context.on(machine).run(who, tool=True)
            context.expect_same(direct, tool)
            context.expect("001/FR-010", "messages of the tool", (), tool.messages)
            count += 1
            before = None if count == 1 else runs
            runs = context.on(machine).records().runs
            context.expect("001/FR-012", "number of records", count, len(runs))
            context.expect("001/FR-014", "output of the new record", direct.stdout,
                           runs[-1].stdout)
            if before is not None:
                context.expect("001/FR-023", "older records", before, runs[:-1])
            if other is not None:
                _move(machine, other, context.folder / f"moved-{count}")
        origins = [run.stdout.decode() for run in runs[:2]]
        names = [(text.split()[0], re.search(r'PRETTY_NAME="?([^"\n]*)', text).group(1))
                 for text in origins]
        expected = [machine.system.architecture for machine in (there, here)]
        is_right = names[0] != names[1] and [name[0] for name in names] == expected
        context.evidence("origin of the first and second record", is_right, names)


LARGE_PAGE_BYTES = 65_536
MEMORY_KIB_MAX = 64 * 1_024


def _needs_large_pages(system):
    if system.full_name == "almalinux-10-aarch64":
        return None
    return "its supplier has no kernel with pages of 64 KiB for this architecture"


def large_pages(context):
    """Goal: the tool does not rely on pages of 4 KiB (001/FR-024). Method: the supplier's kernel
    with pages of 64 KiB, with the basic scenario, 100 runs at once, and 32 MiB of output."""
    guest = context.machine
    context.remote.check("grubby --set-default=$(ls /boot/vmlinuz-*64k*)",
                         limit_s=guest.limit("INSTALLATION"))
    guest.shut_down()
    guest.start()
    guest.wait_ready()
    size = int(context.remote.check("getconf PAGESIZE"))
    context.evidence("size of a page", size == LARGE_PAGE_BYTES, size)
    context.compare(basic.COPY, data=basic.INPUT)
    guest.mount_store_disk()
    storage.hundred_runs(context)
    # The command itself reads the largest memory of the tool, which is its parent.
    script = "head -c 33554432 /dev/zero; sleep 1; cat /proc/$PPID/comm /proc/$PPID/status >&2"
    tool = context.run(("sh", "-c", script), tool=True)
    name, _, status = tool.stderr.decode().partition("\n")
    context.evidence("parent of the command", name == "logrun", name)
    used_kib = int(re.search(r"VmHWM:\s*(\d+) kB", status).group(1))
    context.require("001/FR-024", "less than 64 MiB of memory", 0 < used_kib < MEMORY_KIB_MAX,
                    f"{used_kib} KiB")
    context.expect("001/FR-003", "size of the output", 33_554_432, len(tool.stdout))
    context.expect("001/FR-004", "end", "exited 0", tool.end)


SCENARIOS = (
    scenarios.Scenario("C22", "queries of the README", (
        "001/FR-023", "004/FR-012", "006/FR-011", "006/FR-019"), (
        scenarios.Part("failed runs", failed_runs),
        scenarios.Part("output, arguments and deletion", output_and_arguments),
        scenarios.Part("runs of a commit", runs_of_a_commit),
        scenarios.Part("environments", environments)),
        packages=("sqlite3", "git")),
    scenarios.Scenario("C23", "store from another system", ("001/FR-023", "003/FR-004"), (
        scenarios.Part("there and back", moved_store),), machines=2, origin=_origin),
    scenarios.Scenario("C24", "large pages", ("001/FR-020", "001/FR-024"), (
        scenarios.Part("pages of 64 KiB", large_pages),), store_disk=True,
        packages=("kernel-64k",), does_not_concern=_needs_large_pages),
)
