import contextlib
import io
import unittest.mock

from runner import compare, exclusions, results, scenarios, systems, worker
from self_tests import RunnerTest

PROGRAM = worker.Program(None, "0" * 64, "0.0.0")


def passes(context):
    context.evidence("it occurred", True)


def fails(context):
    context.evidence("it occurred", True)
    context.expect("001/FR-017", "state", "complete", "unfinished")


class Guest:
    is_emulated = False
    remote = None


class WorkerTest(RunnerTest):
    def check(self, functions, *excluded):
        """Runs parts named `0`, `1` and so on, some of them excluded with or without a date."""
        parts = tuple(scenarios.Part(str(n), function) for n, function in enumerate(functions))
        scenario = scenarios.Scenario("C99", "example", ("001/FR-017",), parts)
        system = systems.read()[0]
        listed = tuple(exclusions.Exclusion("C99", part, system.full_name, "no quota", approved)
                       for part, approved in excluded)
        job = worker.Job(scenario, system, None, PROGRAM, None)
        context = compare.Context(scenario, Guest(), self.folder, "python3")
        silent = contextlib.redirect_stderr(io.StringIO())
        with silent, unittest.mock.patch.object(exclusions, "EXCLUSIONS", listed):
            return worker._check(job, context)

    def test_one_failed_part_is_enough(self):
        """Goal: no part can hide the failure of another. Method: the failure comes first, last
        and not at all. All parts run in each case."""
        self.assertEqual(self.check([passes, passes]).status, results.PASSED)
        for functions in ([passes, fails], [fails, passes]):
            result = self.check(functions)
            self.assertEqual((result.status, len(result.evidence)), (results.FAILED, 2))
            self.assertEqual(result.failures[0]["requirement"], "001/FR-017")

    def test_an_exclusion_needs_an_approval(self):
        """Goal: only the requester decides what is not tested (SC-001). Method: the same exclusion
        with and without a date."""
        self.assertEqual(self.check([fails], ("0", "2026-12-27")).status, results.EXCLUDED)
        result = self.check([fails], ("0", None))
        self.assertEqual(result.status, results.FAILED)
        self.assertEqual(result.failures[0]["actual"], "not approved")

    def test_an_exclusion_covers_only_its_part(self):
        """Goal: the rest of the scenario still counts. Method: exclude one of two parts."""
        result = self.check([fails, passes], ("0", "2026-12-27"))
        self.assertEqual(result.status, results.PASSED)
        self.assertIn("no quota", result.notes[0])
        self.assertEqual(self.check([fails, fails], ("0", "2026-12-27")).status, results.FAILED)

    def test_an_old_exclusion_is_noticed(self):
        """Goal: exclusions do not stay for ever. Method: exclude a part that passes."""
        result = self.check([passes], ("0", "2026-12-27"))
        self.assertEqual(result.status, results.EXCLUDED)
        self.assertIn("remove this exclusion", result.reason)
