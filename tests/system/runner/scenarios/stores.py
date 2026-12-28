"""C22 to C24: stores are read with the supplier's database client, move between systems, and are
used on a kernel with large pages."""

import re
import shlex

from runner import places, records, scenarios
from runner.scenarios import basic, repositories, storage

STORE = records.default_store()
CLIENT_MIN = (3, 37)  # Older versions cannot open the store, because its tables are strict.


def queries(text):
    """The queries of the README, in the order: failed runs, stdout, arguments, runs of a commit,
    runs on unchanged code, deletion."""
    section = text.partition("\n## Look up runs\n")[2].partition("\n## ")[0]
    found = re.findall(r"```sql\n(.*?)```", section, re.DOTALL)
    if len(found) != 6:
        raise ValueError(f"6 queries expected in the README, but it has {len(found)}")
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
    query = _read_readme(context)[0]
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
    _, output, arguments, _, _, deletion = _read_readme(context)
    older = context.records().runs
    context.forget_runs(len(older))
    script = "printf 'first\\nsecond: gr\\303\\274n\\n'; sleep 0.1; printf '\\377\\000\\n'"
    context.compare(("sh", "-c", "echo stays"))
    _, tool, run = context.compare(("sh", "-c", script, "a name", ""))
    number = str(run.run_id)
    output, arguments, deletion = [query.replace("run_id = 42", f"run_id = {number}")
                                   for query in (output, arguments, deletion)]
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
    of_commit, unchanged = _read_readme(context)[3:5]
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
    scenarios.Scenario("C22", "queries of the README", ("001/FR-023", "004/FR-012"), (
        scenarios.Part("failed runs", failed_runs),
        scenarios.Part("output, arguments and deletion", output_and_arguments),
        scenarios.Part("runs of a commit", runs_of_a_commit)),
        packages=("sqlite3", "git")),
    scenarios.Scenario("C23", "store from another system", ("001/FR-023", "003/FR-004"), (
        scenarios.Part("there and back", moved_store),), machines=2, origin=_origin),
    scenarios.Scenario("C24", "large pages", ("001/FR-020", "001/FR-024"), (
        scenarios.Part("pages of 64 KiB", large_pages),), store_disk=True,
        packages=("kernel-64k",), does_not_concern=_needs_large_pages),
)
