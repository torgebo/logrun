"""Compares a command in a direct run with the same command through the tool."""

import dataclasses
import re
import shlex
import traceback

from runner import machine, places, prepare, records

# What `Context.compare` checks in every scenario, whatever else the scenario checks.
DEFAULT_CHECKS = (
    "001/FR-003", "001/FR-004", "001/FR-010", "001/FR-012", "001/FR-013", "001/FR-014",
    "001/FR-017", "001/FR-021", "001/FR-023",
)
_SHOWN_BYTES_MAX = 200
_MESSAGE = re.compile(rb"logrun: [^\n]*\n?")
_FAILURES_MAX = 20


@dataclasses.dataclass(frozen=True)
class Failure:
    requirement: str
    expectation: str
    expected: str
    actual: str


@dataclasses.dataclass(frozen=True)
class Outcome:
    """How a command ended and what it wrote."""

    end: str  # `exited 7` or `killed 15`.
    stdout: bytes
    stderr: bytes  # Without the messages of the tool.
    messages: tuple  # The tool's own lines.
    times: object  # The same as `remote.Watched`, for scenarios that measure.


def show(value):
    """A value for a report. Long data is described by its size and its ends."""
    if isinstance(value, bytes) and len(value) > _SHOWN_BYTES_MAX:
        half = _SHOWN_BYTES_MAX // 2
        return f"{len(value)} bytes, {value[:half]!r} ... {value[-half:]!r}"
    return str(value)


def until_exists(path):
    """Shell commands that wait for a file, at most five minutes. The runner creates it, so that a
    command runs as long as a scenario needs it, on a fast system and on a slow one."""
    return f"i=0; while [ ! -e {path} ] && [ $i -lt 3000 ]; do sleep 0.1; i=$((i+1)); done"


def outcome(answer):
    """Takes the messages of the tool and the line of `guest/outcome.py` out of an answer."""
    stderr, mark, end = answer.stderr.rpartition(b"\noutcome ")
    if not mark:
        raise RuntimeError(f"the command did not end normally: {answer.text[-500:]}")
    messages = tuple(line.decode(errors="replace").strip() for line in _MESSAGE.findall(stderr))
    return Outcome(end.decode(), answer.stdout, _MESSAGE.sub(b"", stderr), messages, answer)


class Context:
    """What a scenario works with. Differences are collected, so a report shows all of them."""

    def __init__(self, scenario, guest, folder, python):
        self.scenario, self.machine, self.folder = scenario, guest, folder
        self.remote, self.python = guest.remote, python
        self.is_emulated = guest.is_emulated
        self.failures, self.evidence_seen, self.notes = [], [], []
        self._runs_seen = {}
        self._helpers = set()
        self._part_has_evidence = False

    def on(self, guest):
        """The same scenario on its other machine. Differences are collected in one place."""
        if guest is self.machine:
            return self
        other = Context(self.scenario, guest, guest.folder, guest.python)
        other.failures = self.failures
        return other

    def run_part(self, part):
        """Runs one part. Returns its failures. Nothing that goes wrong can look like a success."""
        self.failures, self._part_has_evidence = [], False
        try:
            part.run(self)
            if not self._part_has_evidence:
                self.fail("002/FR-017", "evidence that the condition occurred", "some", "none")
        except Exception as error:  # Whatever it is, the part has failed.
            traceback.print_exc()
            text = f"{type(error).__name__}: {error}"
            self.fail("002/FR-005", f"part `{part.name}` runs to its end", "no error", text)
        return self.failures[:_FAILURES_MAX]

    def fail(self, requirement, expectation, expected, actual):
        known = (*self.scenario.checks, *DEFAULT_CHECKS)
        is_known = requirement.startswith("002/") or requirement in known
        assert is_known, f"{self.scenario.identifier} does not say that it checks {requirement}"
        self.failures.append(Failure(requirement, expectation, show(expected), show(actual)))

    def expect(self, requirement, expectation, expected, actual):
        if expected != actual:
            self.fail(requirement, expectation, expected, actual)

    def require(self, requirement, expectation, is_true, actual):
        """For expectations that are not a single value."""
        if not is_true:
            self.fail(requirement, expectation, "yes", actual)

    def require_time(self, requirement, expectation, is_true, actual):
        """For time limits. An emulated system is much slower, so there they are only noted
        (FR-013)."""
        if self.is_emulated:
            self.notes.append(f"not judged in emulation: {expectation}: {show(actual)}")
        else:
            self.require(requirement, expectation, is_true, actual)

    def evidence(self, text, is_true, actual=""):
        """Shows that the condition of a part really occurred (FR-017)."""
        self._part_has_evidence = True
        self.evidence_seen.append(f"{text}: {show(actual) or is_true}")
        if not is_true:
            self.fail("002/FR-017", text, "yes", actual or "no")

    def helper(self, name):
        """Copies a file from `guest/` into the system, once. Returns its path there."""
        path = f"{prepare.GUEST_FOLDER}/{name}"
        if name not in self._helpers:
            self.remote.check(f"cat >{path}", data=(places.GUEST / name).read_bytes())
            self._helpers.add(name)
        return path

    def line(self, words, *, tool=False, env=None, folder=None):
        """The command line that runs a command and reports how it ended."""
        helper = [self.python, f"{prepare.GUEST_FOLDER}/outcome.py"]
        settings = ["env", *(f"{name}={value}" for name, value in (env or {}).items())]
        line = shlex.join([*settings, *helper, *([machine.TOOL] if tool else []), *words])
        return f"cd {shlex.quote(folder)} && {line}" if folder else line

    def run(self, words, *, tool, user="tester", data=None, env=None, folder=None, limit_s=None):
        limit_s = limit_s or self.machine.limit("COMMAND")
        line = self.line(words, tool=tool, env=env, folder=folder)
        return outcome(self.remote.run(line, user, data, limit_s))

    def start(self, words, *, tool, user="tester", env=None):
        """Starts a command that something happens to while it runs. `outcome` takes the answer."""
        return self.remote.start(self.line(words, tool=tool, env=env), user)

    def records(self, store=None, user="tester"):
        store = store or records.default_store(user)
        path = records.copy(self.remote, store, self.folder / "store")
        found = records.read(path)
        if found.exists:
            self.expect("001/FR-023", "the store passes the integrity check", "ok", found.integrity)
        return found

    def compare(self, words, *, store=None, env=None, user="tester", **options):
        """Runs a command both ways and expects no difference, no message, and a full record."""
        env = {**(env or {}), **({"LOGRUN_STORE_PATH": store} if store else {})}
        direct = self.run(words, tool=False, user=user, env=env, **options)
        tool = self.run(words, tool=True, user=user, env=env, **options)
        self.expect_same(direct, tool)
        self.expect("001/FR-010", "messages of the tool", (), tool.messages)
        record = self.expect_record(words, direct, store=store, user=user)
        return direct, tool, record

    def expect_same(self, direct, tool):
        self.expect("001/FR-003", "stdout as in a direct run", direct.stdout, tool.stdout)
        self.expect("001/FR-003", "stderr as in a direct run", direct.stderr, tool.stderr)
        self.expect("001/FR-004", "end of the command", direct.end, tool.end)

    def expect_warning(self, tool, text):
        """Exactly one line of the tool, which is a warning with the given text."""
        is_right = len(tool.messages) == 1
        is_right = is_right and tool.messages[0].startswith("logrun: warning: ")
        is_right = is_right and text in tool.messages[0]
        self.require("001/FR-021", f"one warning with `{text}`", is_right, tool.messages)

    def expect_record(self, words, direct, *, store=None, user="tester"):
        """One new record that is complete and contains what the direct run showed."""
        found = self.records(store, user)
        place = store or records.default_store(user)
        seen = self._runs_seen.get(place, 0)
        self._runs_seen[place] = len(found.runs)
        self.expect("001/FR-012", "number of records", seen + 1, len(found.runs))
        if len(found.runs) <= seen:
            return None
        run = found.runs[-1]
        self.expect("001/FR-017", "state of the record", "complete", run.recording)
        self.expect("001/FR-013", "command and arguments", list(words),
                    [run.command, *run.arguments])
        kind, number = direct.end.split()
        column = {"exited": run.exit_code, "killed": run.signal_number}[kind]
        self.expect("001/FR-013", "outcome in the record", direct.end, f"{run.outcome} {column}")
        self.expect("001/FR-014", "stdout in the record", direct.stdout, run.stdout)
        self.expect("001/FR-014", "stderr in the record", direct.stderr, run.stderr)
        return run

    def forget_runs(self, count, store=None, user="tester"):
        """Tells `expect_record` how many records are there after runs that it has not seen."""
        self._runs_seen[store or records.default_store(user)] = count
