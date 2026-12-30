import re
import runpy

from runner import places, systems
from runner.scenarios import stores
from self_tests import RunnerTest, release

README = places.PROJECT / "README.md"
CONTRACT = places.PROJECT / "specs" / "001-command-capture" / "contracts" / "cli.md"
_ROW = re.compile(r"^\| ([^|]+) \| ([^|]+) \| ([^|]+) \|$", re.MULTILINE)


def section(text, title):
    """The text below a heading, up to the next heading of any level."""
    start = text.index(f"\n{title}\n") + len(title) + 2
    end = re.compile(r"^#", re.MULTILINE).search(text, start)
    return text[start:end.start() if end else len(text)]


class DocumentsTest(RunnerTest):
    def test_the_readme_lists_the_tested_systems(self):
        """Goal: users see what was really tested (FR-021). Method: compare the table with the
        systems of the runner, in both directions."""
        rows = _ROW.findall(section(README.read_text(), "### Tested systems"))[1:]
        listed = {(name.lower().replace(" ", "-"), kernel, architecture)
                  for name, kernel, architectures in rows
                  for architecture in architectures.split(", ")}
        self.assertEqual(listed, {(s.name, s.kernel, s.architecture) for s in systems.read()})

    def test_the_commands_for_users_are_those_of_the_contract(self):
        """Goal: 007/FR-028: what the release workflow tries is what users do. Method: compare the
        commands. Apart from them, only `cargo` may follow, below a heading of its own."""
        contract = places.PROJECT / "specs/007-github-ci-releases/contracts/release.md"
        block = re.compile(r"^```sh\n(.*?)^```$", re.MULTILINE | re.DOTALL)
        found = block.findall(section(README.read_text(), "## Install"))
        expected = block.findall(section(contract.read_text(), "## Commands for users"))
        self.assertEqual(found, expected)
        self.assertEqual(len(found), 2)

    def test_the_readme_names_the_debug_builds(self):
        """Goal: 007/US5: users find the debug build of their version. Method: put version and
        platform into the name in the README, and compare it with the files of a release."""
        text = section(README.read_text(), "### Faults in `logrun` itself")
        name = re.search(r"`(logrun-\S+-debug\.tar\.gz)`", text)[1]
        found = {name.replace("VERSION", "1.2.3").replace("ARCHITECTURE", architecture)
                 for architecture in systems.ARCHITECTURES}
        files = runpy.run_path(release.SCRIPTS / "shared.py")["file_names"]("1.2.3")
        self.assertEqual(found, {name for name in files if "-debug" in name})
        self.assertEqual(len(found), 2)

    def test_the_release_workflow_tests_all_systems(self):
        """Goal: 007/FR-008: no system is forgotten. Method: compare the lists in the workflow with
        the systems of the runner."""
        text = (places.PROJECT / ".github/workflows/release.yml").read_text()
        for architecture in systems.ARCHITECTURES:
            job = text[text.index(f"\n  system-tests-{architecture}:\n"):]
            listed = re.search(r"\n        system:\n((?:          - \S+\n)+)", job)[1]
            expected = [s.name for s in systems.read() if s.architecture == architecture]
            self.assertEqual(listed.split()[1::2], expected)

    def test_the_statements_of_the_readme_are_found(self):
        """Goal: C22 tries every statement and mixes none up. Method: the README itself, then with
        a statement that C22 does not know, and without one of them."""
        text = README.read_text()
        found = stores.queries(text)
        self.assertEqual(found.keys(), stores.STATEMENTS.keys())
        self.assertEqual(len(set(found.values())), len(found))
        self.assertTrue(found["deletion"].startswith("BEGIN;"))
        self.assertEqual(found["removal"], "DELETE FROM run_environment WHERE run_id = 42;\n")
        more = text.replace("\n## Settings\n", "\n```sql\nSELECT 1;\n```\n\n## Settings\n")
        for other in (more, text.replace("VACUUM", "")):
            self.assertNotEqual(other, text)
            with self.assertRaises(ValueError):
                stores.queries(other)

    def test_the_readme_describes_the_setup(self):
        """Goal: a new developer needs nothing but the README (SC-007). Method: look for every
        command that the setup needs."""
        text = section(README.read_text(), "### System tests")
        for word in ("nixos.org", "usermod -aG kvm", "--prepare", "--open", "--program",
                     "nix-collect-garbage"):
            self.assertIn(word, text)

    def test_the_limit_on_hanging_disks_is_documented(self):
        """Goal: what C04 and C28 accept is known to users. Method: the same entry in the README
        and in the contract."""
        entry = re.compile(r"^- If the disk of the store hangs, .*?(?=^\S|\Z)", re.M | re.S)
        found = [entry.findall(path.read_text()) for path in (README, CONTRACT)]
        self.assertEqual(len(found[0]), 1)
        self.assertEqual(found[0], found[1])
        self.assertIn("only when the save in progress is finished", " ".join(found[0][0].split()))
