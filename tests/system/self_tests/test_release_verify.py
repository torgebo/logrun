from self_tests.release import NAME, ReleaseTest


class VerifyTest(ReleaseTest):
    """`release/verify`, which stops a release before anything is built."""

    def verify(self, *arguments, status=0, **changed):
        return self.start("verify", *arguments, status=status, **{**self.on_github, **changed})

    def refuse(self, *messages, tag="v0.1.0", **changed):
        """All of these problems have to be reported, and no other ones."""
        output = self.verify(tag, status=1, **changed)
        problems = [line for line in output.splitlines() if line.startswith("FAILED: ")]
        self.assertEqual(len(problems), len(messages), output)
        for message, problem in zip(messages, problems):
            self.assertIn(message, problem)

    def test_everything_fits(self):
        """Goal: the other tests fail for the right reason. Method: a project without mistakes,
        with and without a tag, on GitHub and on a developer's computer."""
        output = self.folder / "output"
        self.assertIn("0.1.0: all files", self.verify("v0.1.0", GITHUB_OUTPUT=str(output)))
        self.assertEqual(output.read_text(), "tag=v0.1.0\n")
        self.assertEqual(self.called(), [["api", f"repos/{NAME}/releases/tags/v0.1.0"]])
        self.assertIn("0.1.0", self.verify())
        self.start("verify", "v0.1.0", status=0)
        self.assertEqual(len(self.called()), 1)

    def test_the_tag_has_to_be_the_version(self):
        """Goal: FR-013: the message names both versions. Method: another tag, and another version
        in each of the two files of Cargo."""
        self.refuse("the tag v0.2.0 does not fit version 0.1.0 in Cargo.toml", tag="v0.2.0")
        self.replace("Cargo.lock", "0.1.0", "0.1.1")
        self.refuse("Cargo.lock contains version 0.1.1 instead of 0.1.0")

    def test_the_tag_has_to_be_a_version(self):
        """Goal: a tag such as `vacation` does not start a release. Method: tags close to a correct
        one."""
        for tag in ("0.1.0", "v0.1", "v0.1.0.", "v00.1.0", "v0.1.0-", "vacation", "v0.1.0 "):
            self.refuse(f"the tag {tag} is not `v` and a version", tag=tag)

    def test_the_change_log_is_needed(self):
        """Goal: FR-018. Method: no section for the version, an empty one, and one that says nothing
        about stores. The section of another version must not be taken instead."""
        text = (self.project / "CHANGELOG.md").read_text()
        for old, new, message in [
            ("## 0.1.0\n", "## 0.1.00\n", "CHANGELOG.md has no section `## 0.1.0`"),
            ("- Something for users. See the [README](README.md#use).\n", "",
             "the section for 0.1.0 in CHANGELOG.md does not say what has changed"),
            ("### Stores\n\nAll of them can be used.\n", "",
             "the section for 0.1.0 in CHANGELOG.md has no part `### Stores`"),
            ("All of them can be used.\n", "",
             "the section for 0.1.0 in CHANGELOG.md has no part `### Stores`"),
        ]:
            self.assertEqual(text.count(old), 1)
            self.write("CHANGELOG.md", text.replace(old, new))
            self.refuse(message)

    def test_the_readme_names_the_version(self):
        """Goal: users download the present version. Method: an older one in the README, which is
        allowed only for a trial version, and none at all."""
        self.replace("README.md", "version=0.1.0", "version=0.0.1")
        self.refuse("README.md names version 0.0.1 under \"Install\" instead of 0.1.0")
        self.replace("README.md", "version=0.0.1", "")
        self.refuse("README.md names no version under \"Install\"")
        self.describe("0.2.0-rc.1")
        self.replace("README.md", "version=0.2.0-rc.1", "version=0.1.0")
        self.verify("v0.2.0-rc.1")

    def test_the_readme_names_the_project(self):
        """Goal: the commands work for users (FR-028). Method: the placeholder is still there, once
        in each place, and nothing names the project."""
        for old in (f"github.com/{NAME}/releases", f"--repo {NAME}", f"--signer-workflow {NAME}"):
            self.describe("0.1.0")
            self.replace("README.md", old, old.replace("somebody", "OWNER"))
            self.refuse(f"README.md names the project OWNER/logrun instead of {NAME}")
        self.write("README.md", "\n## Install\n\nversion=0.1.0\n")
        self.refuse("README.md does not say where to download the program")
        self.start("verify", "v0.1.0", status=0)

    def test_a_published_release_stays_as_it_is(self):
        """Goal: FR-019: a tag that is pushed again is an error, and an unclear answer is not taken
        for a good one. Method: `gh` finds a release, and cannot reach GitHub."""
        self.answer("{}")
        self.refuse("the release v0.1.0 has been published already")
        self.answer("", "error connecting to api.github.com", 1)
        self.refuse("GitHub did not say whether the release v0.1.0 exists: error connecting")

    def test_all_problems_are_reported_at_once(self):
        """Goal: the maintainer does not need a new attempt for each mistake. Method: several."""
        self.answer("{}")
        self.replace("CHANGELOG.md", "## 0.1.0", "## 0.0.9")
        self.replace("README.md", "version=0.1.0", "version=0.0.1")
        self.refuse("the tag v0.3.0", "CHANGELOG.md has no section", "README.md names version",
                    "has been published already", tag="v0.3.0")

    def test_wrong_usage_is_refused(self):
        """Goal: a mistake in the workflow is noticed. Method: two tags."""
        self.assertIn("Usage: release/verify", self.verify("v0.1.0", "v0.2.0", status=2))
