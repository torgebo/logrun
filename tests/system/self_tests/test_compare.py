import contextlib
import io
import pathlib
import sqlite3

from runner import compare, places, records, remote, scenarios
from self_tests import RunnerTest

CHECKS = ("001/FR-017",)


def answer(stderr=b"", stdout=b"", end="exited 0"):
    text = stderr + b"\noutcome " + end.encode()
    return compare.outcome(remote.Watched(0, stdout, text, (), (), 0.0))


class Guest:
    """Stands in for a machine. The outcome of each run comes from a list."""

    is_emulated = False
    remote = None


class CompareTest(RunnerTest):
    def setUp(self):
        super().setUp()
        scenario = scenarios.Scenario("C99", "example", CHECKS, ())
        self.context = compare.Context(scenario, Guest(), self.folder, "python3")

    def failures(self, function):
        with contextlib.redirect_stderr(io.StringIO()):
            return self.context.run_part(scenarios.Part("example", function))

    def test_a_part_without_evidence_fails(self):
        """Goal: nothing passes without having tested anything (FR-017). Method: a part that does
        nothing, one whose condition did not occur, and one whose condition occurred."""
        self.assertEqual(self.failures(lambda _: None)[0].requirement, "002/FR-017")
        self.assertEqual(len(self.failures(lambda c: c.evidence("disk is full", False))), 1)
        self.assertEqual(self.failures(lambda c: c.evidence("disk is full", True)), [])

    def test_errors_in_a_scenario_are_failures(self):
        """Goal: a mistake in a scenario is noticed. Method: errors before and after evidence."""
        def broken(context):
            context.evidence("disk is full", True)
            raise remote.ConnectionFailed("gone")

        with self.assertRaises(SystemExit):
            self.failures(lambda _: exit(0))
        self.assertIn("ConnectionFailed: gone", self.failures(broken)[0].actual)

    def test_requirements_have_to_be_declared(self):
        """Goal: the overview of requirements is right (FR-016). Method: check another one."""
        def check(requirement):
            self.context.evidence("yes", True)
            self.context.expect(requirement, "value", 1, 2)

        self.assertEqual(self.failures(lambda _: check("001/FR-017"))[0].expected, "1")
        self.assertIn("does not say", self.failures(lambda _: check("001/FR-026"))[0].actual)

    def test_each_difference_is_found(self):
        """Goal: nothing the tool changes goes unnoticed (FR-015). Method: one change at a time,
        among them an exit code that looks like a signal in a shell."""
        direct = answer(b"err", b"out", "killed 15")
        same = answer(b"err", b"out", "killed 15")
        changed = [answer(b"err", b"out", "exited 143"), answer(b"err", b"oUt", "killed 15"),
                   answer(b"er", b"out", "killed 15"), answer(b"out", b"err", "killed 15")]
        self.context.expect_same(direct, same)
        self.assertEqual(self.context.failures, [])
        for number, tool in enumerate(changed):
            self.context.failures = []
            self.context.expect_same(direct, tool)
            self.assertEqual(len(self.context.failures), [1, 1, 1, 2][number])

    def test_messages_of_the_tool_are_told_apart(self):
        """Goal: a warning is exactly one line of the tool. Method: none, one, two and another."""
        warning = b"logrun: warning: record 2 is incomplete: the disk is full\n"
        tool = answer(b"text without an end" + warning)
        self.assertEqual(tool.stderr, b"text without an end")
        self.context.expect_warning(tool, "the disk is full")
        self.assertEqual(self.context.failures, [])
        wrong = (answer(), answer(warning * 2), answer(b"logrun: x: the disk is full\n"),
                 answer(b"logrun: warning: run not recorded: other\n"))
        for number, tool in enumerate(wrong, 1):
            self.context.expect_warning(tool, "the disk is full")
            self.assertEqual(len(self.context.failures), number)

    def test_a_command_without_an_outcome_is_an_error(self):
        """Goal: a helper that was killed is no result. Method: an answer without its last line."""
        with self.assertRaisesRegex(RuntimeError, "did not end normally"):
            compare.outcome(remote.Watched(0, b"", b"text", (), (), 0.0))


class RecordsTest(RunnerTest):
    def make_store(self):
        path = self.folder / "source" / "logrun.db"
        path.parent.mkdir()
        database = sqlite3.connect(path)
        database.executescript((places.PROJECT / "src" / "store.sql").read_text())
        database.execute("INSERT INTO runs (command, started_at_us, recording, outcome, exit_code)"
                         " VALUES (?, 1, 'complete', 'exited', 7)", (b"\xff",))
        database.execute("INSERT INTO run_arguments VALUES (1, 1, 'a'), (1, 2, 'b')")
        rows = [(1, 1, 5, b"later"), (1, 1, 0, b"first"), (1, 2, 0, b"\x00")]
        for row in rows:
            database.execute("INSERT INTO run_output (run_id, stream, offset_bytes, arrival_order,"
                             " arrived_us, bytes) VALUES (?, ?, ?, 1, 1, ?)", row)
        database.commit()
        return path, database

    def local(self):
        words = ["/bin/sh", "-c"]
        return remote.Remote(lambda user: words, remote.Log(self.folder / "log"))

    def test_a_copied_store_is_read_completely(self):
        """Goal: the check of records does not depend on the tool. Method: a store from the
        documented layout, whose data is still in its write-ahead log."""
        source, database = self.make_store()
        path = records.copy(self.local(), str(source), self.folder / "copy")
        database.close()
        found = records.read(path)
        self.assertEqual((found.exists, found.integrity, len(found.runs)), (True, "ok", 1))
        run = found.runs[0]
        self.assertEqual((run.command, run.arguments), ("\udcff", ("a", "b")))
        self.assertEqual((run.stdout, run.stderr), (b"firstlater", b"\x00"))
        self.assertEqual((run.outcome, run.exit_code), ("exited", 7))
        self.assertIsNone(run.git)
        with self.assertRaises(AttributeError):
            run.unknown

    def test_git_information_is_read(self):
        """Goal: unknown is not taken for "no". Method: a row with each value, and a store of an
        earlier version, which has no such table."""
        path, database = self.make_store()
        database.execute("INSERT INTO run_git VALUES (1, 'incomplete', 'x', 'c', NULL, 0)")
        database.commit()
        [run] = records.read(path).runs
        self.assertEqual(run.git, ("incomplete", "x", "c", None, False))
        database.execute("DROP TABLE run_git")
        database.commit()
        [run] = records.read(path).runs
        self.assertIsNone(run.git)
        database.close()

    def test_a_missing_store_is_not_an_error(self):
        """Goal: scenarios can expect that there is no store. Method: a folder without one."""
        path = records.copy(self.local(), str(pathlib.Path("/none/logrun.db")), self.folder)
        found = records.read(path)
        self.assertEqual((found.exists, found.runs), (False, ()))
