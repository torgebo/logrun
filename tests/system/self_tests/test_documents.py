import re

from runner import places, systems
from self_tests import RunnerTest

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
