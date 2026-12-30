"""A small project and a pretended GitHub for the tests of the scripts in `release/`."""

import json
import pathlib
import shutil
import subprocess

from runner import places
from self_tests import RunnerTest

SCRIPTS = places.PROJECT / "release"
NAME = "somebody/logrun"
COMMIT = "0123456789abcdef0123456789abcdef01234567"
README = """\
# logrun

## Install

```sh
version={version}
address="https://github.com/{name}/releases/download/v$version"
gh attestation verify --repo {name} --signer-workflow {name}/.github/workflows/release.yml
```

## Use
"""
CHANGELOG = """\
# Changes

## {version}

- Something for users. See the [README](README.md#use).

### Stores

All of them can be used.

## 0.0.1

An older section.

### Stores

None.
"""


class ReleaseTest(RunnerTest):
    """Gives each test a project in which everything fits, and a `gh` that knows no release."""

    def setUp(self):
        super().setUp()
        self.project = self.folder / "project"
        shutil.copytree(SCRIPTS, self.project / "release")
        self.programs = self.folder / "programs"
        self.programs.mkdir()
        self.calls = self.folder / "calls"
        self.calls.touch()
        self.on_github = {
            "GITHUB_ACTIONS": "true", "GITHUB_REPOSITORY": NAME, "GITHUB_SHA": COMMIT,
            "GH_TOKEN": "pretended",
        }
        self.describe("0.1.0")
        self.answer("", "gh: Not Found (HTTP 404)", 1)

    def describe(self, version, name=NAME):
        """Writes the files that contain the version."""
        self.write("Cargo.toml", f'[package]\nname = "logrun"\nversion = "{version}"\n')
        self.write("Cargo.lock", f'[[package]]\nname = "logrun"\nversion = "{version}"\n')
        self.write("README.md", README.format(version=version, name=name))
        self.write("CHANGELOG.md", CHANGELOG.format(version=version))

    def write(self, name, text):
        path = self.project / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def replace(self, name, old, new):
        path = self.project / name
        self.assertIn(old, path.read_text())
        path.write_text(path.read_text().replace(old, new))

    def answer(self, output, error="", status=0):
        """What `gh` answers to every question. It also notes where it would find a login."""
        self.pretend("gh", f"""
import json, os, pathlib, sys
settings = pathlib.Path(os.environ["GH_CONFIG_DIR"])
note = {{"words": sys.argv[1:], "has_login": any(settings.iterdir())}}
with open({str(self.calls)!r}, "a") as calls:
    print(json.dumps(note), file=calls)
print({output!r}, end="")
print({error!r}, end="", file=sys.stderr)
sys.exit({status})
""")

    def pretend(self, name, code):
        program = self.programs / name
        program.write_text(f"#!/usr/bin/env python3\n{code}")
        program.chmod(0o755)

    def called(self):
        """The arguments of all calls of `gh`. None of them may use a developer's login."""
        notes = [json.loads(line) for line in self.calls.read_text().splitlines()]
        self.assertFalse([note for note in notes if note["has_login"]])
        return [note["words"] for note in notes]

    def start(self, script, *arguments, status, **changed):
        """Runs a script of the project as on a developer's computer, unless the variables of
        GitHub are among the changes."""
        home = self.folder / "home"
        (home / ".config" / "gh").mkdir(parents=True, exist_ok=True)
        (home / ".config" / "gh" / "hosts.yml").write_text("a login")
        python = pathlib.Path(places.program("python3")).parent
        environment = {"PATH": f"{self.programs}:{python}:/usr/bin:/bin", "HOME": str(home)}
        done = subprocess.run([self.project / "release" / script, *arguments], text=True,
                              env={**environment, **changed}, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, timeout=60, cwd=self.folder)
        self.assertEqual(done.returncode, status, done.stdout)
        self.assertFalse(list(self.project.rglob("__pycache__")))
        return done.stdout
