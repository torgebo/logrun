import json

from runner import places, results
from self_tests import RunnerTest

FAILURE = {
    "requirement": "001/FR-021", "expectation": "one warning", "expected": "1", "actual": "0",
}


def result(status="passed", scenario="C01", system="example-1", **fields):
    reason = "" if status == "passed" else "because"
    failures = [FAILURE] if status == "failed" else []
    return results.Result(scenario, "name", system, status, reason, failures, **fields)


class ResultsTest(RunnerTest):
    def test_a_final_state_cannot_change(self):
        """Goal: a failure is never replaced by a later success. Method: try every state after
        every final one, and the way through all states."""
        for final in results.FINAL:
            for state in (*results.FINAL, "waiting", "starting", "checking"):
                progress = results.Progress()
                progress.state = final
                with self.assertRaises(ValueError):
                    progress.to(state)
        progress = results.Progress()
        for state in ("starting", "preparing", "checking", "passed"):
            progress.to(state)
        with self.assertRaises(ValueError):
            results.Progress().to("passed")

    def test_every_bad_result_has_a_reason(self):
        """Goal: a report always explains itself (FR-005). Method: leave out what is required."""
        for status in ("failed", "not run", "excluded"):
            with self.assertRaises(AssertionError):
                results.Result("C01", "name", "example-1", status)
        with self.assertRaises(AssertionError):
            results.Result("C01", "name", "example-1", "failed", "reason")

    def test_only_complete_success_gives_0(self):
        """Goal: a missing or bad result never looks like success (FR-005). Method: all kinds of
        results, one that is missing, and no scenario at all."""
        expected = [("C01", "example-1"), ("C01", "example-2")]
        for status, code in (("passed", 0), ("excluded", 0), ("failed", 1), ("not run", 1)):
            both = [result(), result(status, system="example-2")]
            self.assertEqual(results.exit_status(expected, both), code)
        self.assertEqual(results.exit_status(expected, [result()]), 1)
        self.assertEqual(results.exit_status([], []), 1)

    def test_a_failure_is_described_completely(self):
        """Goal: a developer sees system, scenario, requirement, expected and actual result, and
        the folder (FR-006). Method: a scenario that failed on purpose."""
        failed = result("failed", folder="target/x", duration_ms=31_000, is_emulated=True)
        text = "\n".join([results.line(failed), *results.details(failed)])
        for part in ("FAILED", "C01", "example-1", "31 s", "emulated", "001/FR-021", "expected 1",
                     "actual   0", "target/x"):
            self.assertIn(part, text)
        self.assertNotIn("emulated", results.line(result()))
        self.assertIn("because", results.line(result("excluded")))

    def test_the_table_shows_gaps(self):
        """Goal: what did not run is visible. Method: two systems with different scenarios."""
        rows = results.table([result(), result("failed", "C02"), result(system="example-2")])
        self.assertEqual([row.split() for row in rows],
                         [["C01", "C02"], ["example-1", "ok", "FAILED"], ["example-2", "ok", "-"]])

    def test_results_are_kept_for_ten_runs(self):
        """Goal: the folder does not grow without a limit (principle II). Method: 9 to 11 runs."""
        for count, left in ((9, 9), (10, 10), (11, 10)):
            folder = self.folder / str(count)
            for number in range(count):
                (folder / f"20260101-0000{number:02}").mkdir(parents=True)
            results.delete_old(folder)
            names = sorted(path.name for path in folder.iterdir())
            self.assertEqual(len(names), left)
            self.assertEqual(names[-1], f"20260101-0000{count - 1:02}")

    def test_the_file_contains_everything(self):
        """Goal: runs can be compared (SC-002). Method: write and read a file."""
        results.write(self.folder, {"version": "1"}, [result("failed")], is_complete=True)
        content = json.loads((self.folder / "results.json").read_text())
        self.assertTrue(content["is_complete"])
        self.assertEqual(content["results"][0]["failures"], [FAILURE])
        self.assertTrue(places.TARGET.is_relative_to(places.PROJECT / "target"))
