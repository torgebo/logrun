from runner import coverage, exclusions, scenarios
from self_tests import RunnerTest


def example(identifier, *checks):
    return scenarios.Scenario(identifier, "example", checks, ())


class CoverageTest(RunnerTest):
    def test_the_overview_is_up_to_date(self):
        """Goal: `COVERAGE.md` shows what the scenarios really check (FR-016). Method: create it
        again and compare."""
        expected = coverage.text(scenarios.everything())
        actual = coverage.FILE.read_text() if coverage.FILE.exists() else ""
        self.assertEqual(expected, actual, "run: tests/system/run --coverage")

    def test_every_requirement_has_its_place(self):
        """Goal: each requirement is checked or has a reason (SC-006). Method: the real scenarios
        and all specifications."""
        required = coverage.requirements()
        self.assertIn("001/FR-026", required)
        self.assertIn("003/FR-009", required)
        self.assertNotIn("003/FR-010", required)
        self.assertEqual(required[-1], "004/FR-021")
        found = coverage.problems(scenarios.everything(), required, coverage.NOT_CHECKED)
        self.assertEqual(found, [])

    def test_mistakes_are_found(self):
        """Goal: the check above cannot pass by accident. Method: one mistake of each kind."""
        required = ["001/FR-008", "003/FR-005", "001/FR-900"]
        entries = [example("C98", "001/FR-008", "001/FR-901"), example("C25")]
        found = coverage.problems(entries, required, {"001/FR-008": "reason"})
        self.assertIn("unknown requirement 001/FR-901", found)
        self.assertIn("001/FR-008 is checked and also listed as not checked", found)
        self.assertIn("001/FR-900 is neither checked nor listed with a reason", found)
        self.assertIn("C25 does not check 003/FR-001", found)

    def test_the_table_of_corner_cases_is_understood(self):
        """Goal: scenarios check what the specification says. Method: rows of each kind."""
        table = coverage.specified()
        self.assertEqual(len(table), 31)
        self.assertEqual(table["C25"][:3], ("001/FR-002", "001/FR-003", "001/FR-004"))
        self.assertEqual(table["C25"][-2:], ("003/FR-001", "003/FR-002"))
        self.assertEqual(table["C07"], ("001/FR-020",))


class ExclusionsTest(RunnerTest):
    def test_exclusions_are_exact(self):
        """Goal: an exclusion never hides more than intended. Method: change each of its three
        fields, and list one twice."""
        entry = exclusions.Exclusion("C22", "part", "example-1", "reason", None)
        self.assertIs(exclusions.find("C22", "part", "example-1", [entry]), entry)
        for other in (("C21", "part", "example-1"), ("C22", "other", "example-1"),
                      ("C22", "part", "example-10")):
            self.assertIsNone(exclusions.find(*other, [entry]))
        with self.assertRaises(ValueError):
            exclusions.find("C22", "part", "example-1", [entry, entry])

    def test_exclusions_name_existing_parts(self):
        """Goal: an exclusion does not stay when its part is renamed. Method: look up each one."""
        parts = {(s.identifier, part.name) for s in scenarios.everything() for part in s.parts}
        for entry in exclusions.EXCLUSIONS:
            self.assertIn((entry.scenario, entry.part), parts)
            self.assertTrue(entry.reason)
