import os
import shutil
import subprocess

from runner import places
from self_tests import RunnerTest

SCRIPT = places.PROJECT / "specs" / "007-github-ci-releases" / "prepare_history"
OLD, NEW = "private@example.org", "1234567+example@users.noreply.github.com"


class PrepareHistoryTest(RunnerTest):
    """`prepare_history` with a small project of three commits on `develop`, one of them a merge.
    Files name the first commit completely and by its first digits."""

    def setUp(self):
        super().setUp()
        self.project, self.copy = self.folder / "project", self.folder / "copy"
        folder = self.project / "specs" / "007-github-ci-releases"
        folder.mkdir(parents=True)
        shutil.copy(SCRIPT, folder)
        self.clock = 1_700_000_000
        self.git("init", "-q", "-b", "master")
        self.commit("first", readme="nothing\n")
        self.first = self.git("rev-parse", "HEAD").strip()
        self.git("switch", "-q", "-c", "develop")
        self.git("switch", "-q", "-c", "side")
        self.commit("side", other="deadbeef is no commit\n")
        self.git("switch", "-q", "develop")
        self.text = f"See {self.first}, {self.first[:7]} and x{self.first[:7]}.\n"
        self.commit("second\n\nMore text: Grüße\n", readme=self.text)
        self.git("merge", "-q", "--no-ff", "-m", "merge", "side")

    def git(self, *words, folder=None, email=OLD):
        self.clock += 100
        date = f"{self.clock} +0130"
        settings = {"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
                    "PATH": "/usr/bin:/bin", "HOME": str(self.folder)}
        person = {f"GIT_{role}_{what}": value for role in ("AUTHOR", "COMMITTER")
                  for what, value in (("NAME", "Zoë Example"), ("EMAIL", email), ("DATE", date))}
        done = subprocess.run(["git", "-C", folder or self.project, *words], text=True,
                              errors="replace", env={**settings, **person}, capture_output=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def commit(self, message, email=OLD, **files):
        for name, text in files.items():
            (self.project / name).write_text(text)
        self.git("add", "--all")
        self.git("commit", "-q", "-m", message, email=email)

    def prepare(self, *words, status=0):
        script = self.project / "specs" / "007-github-ci-releases" / "prepare_history"
        environment = {"PATH": "/usr/bin:/bin", "HOME": str(self.folder),
                       "GIT_CONFIG_NOSYSTEM": "1", "TMPDIR": str(self.folder)}
        done = subprocess.run([script, *words], env=environment, text=True, cwd=self.folder,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        self.assertEqual(done.returncode, status, done.stdout)
        return done.stdout

    def everything(self, folder, branch, layout):
        return self.git("log", "--topo-order", "--reverse", f"--format={layout}", branch,
                        folder=folder)

    def test_only_the_address_changes(self):
        """Goal: 007/FR-031: the private address is gone and nothing else has changed. Method:
        compare all parts of all commits, and search every object of the copy for the address."""
        before = self.git("for-each-ref")
        self.prepare(NEW, "copy")
        for branch in ("develop", "master"):
            for layout in ("%T%n%an%n%cn%n%aI%n%cI%n%B", "%s %p"):
                old = self.everything(self.project, branch, layout).splitlines()
                new = self.everything(self.copy, branch, layout).splitlines()
                if layout == "%s %p":  # The parents have other names, but there are as many.
                    old, new = ([len(line.split()) for line in lines] for lines in (old, new))
                self.assertEqual(new[:len(old)], old)
                self.assertEqual(len(new) > len(old), branch == "develop")
        found = self.git("log", "--all", "--format=%ae%n%ce", folder=self.copy).split()
        self.assertEqual(set(found), {NEW})
        objects = self.git("cat-file", "--batch-all-objects", "--batch", folder=self.copy)
        self.assertIn(NEW, objects)
        self.assertNotIn(OLD, objects)
        self.assertEqual(self.git("for-each-ref"), before)
        self.assertEqual(self.git("status", "--short"), "")

    def test_files_name_the_new_identifiers(self):
        """Goal: 007/FR-031: names of commits in files stay correct. Method: a complete one, its
        first digits, a word that only contains them, and a word that is no commit."""
        self.prepare(NEW, self.copy)
        first = self.git("rev-list", "--max-parents=0", "develop", folder=self.copy).strip()
        self.assertNotEqual(first, self.first)
        self.assertEqual((self.copy / "readme").read_text(),
                         f"See {first}, {first[:7]} and x{self.first[:7]}.\n")
        self.assertEqual((self.copy / "other").read_text(), "deadbeef is no commit\n")
        extra = self.git("log", "-1", "--format=%an", "--name-only", "develop", folder=self.copy)
        self.assertEqual(extra.split("\n\n"), ["Zoë Example", "readme\n"])

    def test_the_copy_is_ready_for_work(self):
        """Goal: later commits have the right address too, and nothing can be sent anywhere by
        mistake. Method: look at the settings, the branches and the folder."""
        self.git("tag", "old")
        output = self.prepare(NEW, self.copy)
        self.assertIn(str(self.copy), output)
        self.assertNotIn(OLD, output)
        self.assertEqual(self.git("config", "user.email", folder=self.copy), f"{NEW}\n")
        self.assertEqual(self.git("remote", folder=self.copy), "")
        self.assertEqual(self.git("tag", folder=self.copy), "")
        branches = self.git("branch", "--all", "--format=%(refname)", folder=self.copy)
        self.assertEqual(branches.split(), ["refs/heads/develop", "refs/heads/master"])
        self.assertEqual(self.git("status", "--short", "--branch", folder=self.copy),
                         "## develop\n")
        self.assertEqual(sorted(path.name for path in self.folder.iterdir()), ["copy", "project"])

    def test_wrong_calls_change_nothing(self):
        """Goal: a mistake leaves no half-finished copy. Method: words that are no address, an
        existing folder, and changes without a commit."""
        for word in ("example", "a b@example.org", "@example.org", "a@b", "a@b.c\n"):
            self.assertIn("is not an address", self.prepare(word, self.copy, status=1))
        self.prepare(NEW, status=2)
        self.copy.mkdir()
        self.assertIn("exists already", self.prepare(NEW, self.copy, status=1))
        self.assertEqual(list(self.copy.iterdir()), [])
        self.copy.rmdir()
        (self.project / "readme").write_text("changed\n")
        self.assertIn("not committed", self.prepare(NEW, self.copy, status=1))
        self.assertFalse(self.copy.exists())

    def test_addresses_in_other_places_are_reported(self):
        """Goal: the private address is nowhere in the copy. Method: an old state of a file that
        contains it, a message that does, and a commit by somebody else."""
        for change, message in (
            (lambda: self.commit("file", readme=f"{OLD}\n"), "in a file"),
            (lambda: self.commit(f"by {OLD}", readme="x\n"), "in a message"),
            (lambda: self.commit("other", email="other@example.org", readme="x\n"),
             "more than one address"),
        ):
            before = self.git("rev-parse", "develop").strip()
            change()
            self.commit("later", readme="without\n")
            output = self.prepare(NEW, self.copy, status=1)
            self.assertIn(message, output)
            self.assertFalse(self.copy.exists())
            self.git("reset", "-q", "--hard", before)
        self.assertNotIn("GIT_DIR", os.environ)
