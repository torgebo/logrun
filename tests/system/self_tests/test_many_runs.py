import contextlib
import io

from runner import compare, records, scenarios
from runner.scenarios import repositories, storage
from self_tests import RunnerTest

COUNT = 4
LOCKED = b"logrun: warning: run not recorded: another program locked the store"
HELD_UP = (b"logrun: warning: record 3 is incomplete: "
           b"storage held the command up for more than 5000 ms")


class Guest:
    is_emulated = True
    remote = None


def run(number, output=None, recording="complete"):
    """The record of `echo run NUMBER`, which has the next higher number in the store."""
    text = b"run %d\n" % number if output is None else output
    return records.Run({"run_id": number + 1, "recording": recording},
                       ("sh", "-c", f"echo run {number}"), text, b"", None, None)


class ManyRunsTest(RunnerTest):
    def failures(self, found, warnings):
        scenario = scenarios.Scenario("C99", "example", ("001/FR-020",), ())
        context = compare.Context(scenario, Guest(), self.folder, "python3")

        def check(context):
            context.evidence("yes", True)
            storage.expect_complete_or_reported(context, found, warnings, COUNT)

        with contextlib.redirect_stderr(io.StringIO()):
            return context.run_part(scenarios.Part("example", check))

    def test_each_run_is_complete_or_reported(self):
        """Goal: in a slow system, runs may reach a time limit, but none gets lost silently.
        Method: all complete, two with a warning, and one that has both because its last save ended
        just as the tool gave up. Then one run too few, also hidden behind one that has both."""
        three = [run(0), run(1), run(2)]
        self.assertEqual(self.failures([*three, run(3)], []), [])
        self.assertEqual(self.failures([run(0), run(1), run(2, b"", "unfinished")],
                                       [HELD_UP, LOCKED + b" for more than 5000 ms"]), [])
        self.assertEqual(self.failures([*three, run(3)], [HELD_UP]), [])
        self.assertEqual(self.failures(three, [])[0].actual, "3")
        self.assertEqual(self.failures(three, [HELD_UP])[0].actual, "3")

    def test_only_time_limits_are_excused(self):
        """Goal: a real fault is not taken for slowness. Method: a warning with another reason,
        wrong output in a complete record, and no complete record at all."""
        three = [run(0), run(1), run(2)]
        damaged = b"logrun: warning: run not recorded: the store is damaged"
        self.assertIn("damaged", self.failures(three, [damaged])[0].actual)
        self.assertEqual(self.failures([*three, run(3, b"run 1\n")], [])[0].requirement,
                         "001/FR-017")
        self.assertEqual(len(self.failures([], [LOCKED] * COUNT)), 1)

    def test_late_information_has_to_be_right(self):
        """Goal: a slow system excuses unknown facts, but no wrong ones (004/FR-005). Method: the
        possible results of a lookup that took too long, then wrong facts and other reasons."""
        right = ("complete", None, "c1", False, False)
        late = ("incomplete", "the time limit was reached")
        for facts in ((None, None, None), ("c1", None, None), ("c1", False, None)):
            self.assertTrue(repositories.is_late((*late, *facts), right), facts)
        for facts in (("c2", None, None), ("c1", True, None), ("c1", None, True)):
            self.assertFalse(repositories.is_late((*late, *facts), right), facts)
        self.assertFalse(repositories.is_late(("incomplete", "damaged", "c1", None, None), right))
        self.assertFalse(repositories.is_late(("complete", None, None, None, None), right))
        self.assertFalse(repositories.is_late(None, right))
