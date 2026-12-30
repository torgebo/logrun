import json

from self_tests.release import COMMIT, NAME, ReleaseTest

RUN = {"id": 7, "head_sha": COMMIT, "conclusion": "success", "event": "push",
       "html_url": f"https://github.com/{NAME}/actions/runs/7"}


class ChangedTest(ReleaseTest):
    """`release/changed` with a pretended GitHub that knows some runs of the release workflow."""

    def changed(self, status=0, **changed):
        return self.start("changed", status=status, **{**self.on_github, **changed})

    def test_a_tested_commit_is_not_tested_again(self):
        """Goal: FR-008: the weekly run does nothing if nothing has changed. Method: a successful
        run for the present commit."""
        self.answer(json.dumps({"total_count": 1, "workflow_runs": [RUN]}))
        output = self.changed()
        self.assertIn("\nis_unchanged=true\n", f"\n{output}")
        self.assertIn(RUN["html_url"], output)
        ((kind, address),) = self.called()
        self.assertEqual(kind, "api")
        self.assertTrue(address.startswith(f"repos/{NAME}/actions/workflows/release.yml/runs?"))
        self.assertIn(f"head_sha={COMMIT}", address)
        self.assertIn("status=success", address)

    def test_everything_else_is_tested(self):
        """Goal: FR-008: in doubt, the tests run. Method: no such run, an answer about another
        commit or a failed run, no answer, and one that is not understood."""
        for runs in ([], [{**RUN, "head_sha": "f" * 40}], [{**RUN, "conclusion": "failure"}]):
            self.answer(json.dumps({"total_count": len(runs), "workflow_runs": runs}))
            self.assertIn("the tests have to run", self.check_needed())
        self.answer("", "error connecting to api.github.com", 1)
        self.assertIn("error connecting", self.check_needed())
        for text in ("<html>", "[]", "{}"):
            self.answer(text)
            self.check_needed()

    def check_needed(self):
        output = self.changed()
        self.assertNotIn("is_unchanged", output)
        return output

    def test_only_on_github(self):
        """Goal: a wrong call is noticed. Method: without the variables of a run, and with a word
        too many."""
        self.changed(status=2, GITHUB_REPOSITORY="")
        self.changed(status=2, GITHUB_SHA="")
        self.start("changed", "x", status=2, **self.on_github)
        self.assertEqual(self.called(), [])
