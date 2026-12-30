import functools
import hashlib
import http.server
import os
import pathlib
import shutil
import subprocess
import tarfile
import threading

from runner import places
from self_tests.release import ReleaseTest

ADDRESS = "https://github.com/OWNER/logrun/releases/download"


class Silent(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


class CommandsTest(ReleaseTest):
    """The commands of the README, with small files from a server on this computer."""

    def setUp(self):
        super().setUp()
        shutil.copy(places.PROJECT / "README.md", self.project)
        self.name = f"logrun-0.1.0-linux-{os.uname().machine}"
        self.files = self.folder / "server" / "v0.1.0"
        self.files.mkdir(parents=True)
        program = self.folder / self.name / "logrun"
        program.parent.mkdir()
        program.write_text("#!/bin/sh\necho logrun 0.1.0\n")
        program.chmod(0o755)
        self.file = self.files / f"{self.name}.tar.gz"
        with tarfile.open(self.file, "w:gz") as archive:
            archive.add(program.parent, arcname=self.name)
        digits = hashlib.sha256(self.file.read_bytes()).hexdigest()
        other = f"{'0' * 64}  {self.name}-debug.tar.gz\n"
        (self.files / "SHA256SUMS").write_text(f"{other}{digits}  {self.name}.tar.gz\n")
        (self.files / "logrun-0.1.0.proof.jsonl").write_text("proof")
        self.answer("", "", 0)
        handler = functools.partial(Silent, directory=self.folder / "server")
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def follow(self, *options, status=0):
        """Runs the commands in an empty folder, as the job `download` does."""
        text = self.start("readme_commands", *options, status=0)
        self.assertIn(ADDRESS, text)
        commands = self.folder / "commands"
        commands.write_text(text.replace(ADDRESS, f"http://127.0.0.1:{self.server.server_port}"))
        self.place = self.folder / "place"
        shutil.rmtree(self.place, ignore_errors=True)
        self.place.mkdir()
        python = pathlib.Path(places.program("python3")).parent
        done = subprocess.run(["sh", "-eu", commands], cwd=self.place, text=True, timeout=60,
                              env={"PATH": f"{self.programs}:{python}:/usr/bin:/bin",
                                   "GH_CONFIG_DIR": str(self.place)},
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(done.returncode, status, done.stdout)
        return done.stdout

    def test_a_user_gets_the_program(self):
        """Goal: SC-007: the README is enough to get a finished program. Method: follow it."""
        self.assertIn("\nlogrun 0.1.0\n", self.follow())
        notes = self.calls.read_text()
        self.assertIn(f'"{self.name}.tar.gz", "--bundle", "logrun-0.1.0.proof.jsonl"', notes)
        self.assertIn('"--source-ref", "refs/tags/v0.1.0"', notes)

    def test_a_changed_file_is_never_started(self):
        """Goal: SC-007: one changed byte is noticed. Method: change one at the end of the file,
        where unpacking would still work. The program must not run, and nothing may hide it."""
        content = bytearray(self.file.read_bytes())
        content[-1] ^= 1
        self.file.write_bytes(content)
        for options in ([], ["--wget"] if shutil.which("wget") else []):
            output = self.follow(*options, status=1)
            self.assertIn(f"{self.name}.tar.gz: FAILED", output)
            self.assertNotIn("logrun 0.1.0", output)
            self.assertFalse((self.place / self.name).exists())
        self.assertEqual(self.calls.read_text(), "")

    def test_other_faults_are_failures(self):
        """Goal: no fault of a release is hidden. Method: a missing file, a program that does not
        run, and a proof that does not fit."""
        self.answer("", "Error: verifying with issuer failed", 1)
        self.assertIn("verifying with issuer failed", self.follow(status=1))
        (self.files / "SHA256SUMS").write_text("")
        self.follow(status=1)
        self.file.unlink()
        self.follow(status=1)

    def test_another_command_for_alpine(self):
        """Goal: the README also helps on a system without `curl`. Method: the same with `wget`,
        which this test pretends, so that it needs none."""
        self.pretend("wget", """
import pathlib, sys, urllib.request
for address in sys.argv[1:]:
    content = urllib.request.urlopen(address).read()
    pathlib.Path(address.rsplit("/", 1)[1]).write_bytes(content)
""")
        self.pretend("curl", "import sys; sys.exit(9)")
        self.assertIn("\nlogrun 0.1.0\n", f"\n{self.follow('--wget')}")
        self.assertEqual(self.calls.read_text(), "")

    def test_unpacking_for_the_system_tests(self):
        """Goal: 007/FR-009: the system tests get the programs from the files of the release, not
        the debug builds, and a damaged file never. Method: files for both platforms."""
        sums = ""
        for name in ("x86_64", "x86_64-debug", "aarch64", "aarch64-debug"):
            top = f"logrun-0.1.0-linux-{name}"
            (self.folder / name).mkdir()
            (self.folder / name / "logrun").write_text(name)
            with tarfile.open(self.files / f"{top}.tar.gz", "w:gz") as archive:
                archive.add(self.folder / name, arcname=top)
            digits = hashlib.sha256((self.files / f"{top}.tar.gz").read_bytes()).hexdigest()
            sums += f"{digits}  {top}.tar.gz\n"
        (self.files / "SHA256SUMS").write_text(sums)
        target = self.folder / "deep" / "programs"
        self.start("unpack", self.files, target, status=0)
        for platform in ("x86_64", "aarch64"):
            self.assertEqual((target / platform / "logrun").read_text(), platform)
        self.start("unpack", self.files, status=2)
        self.file.write_bytes(self.file.read_bytes() + b"x")
        shutil.rmtree(target)
        self.assertIn("FAILED", self.start("unpack", self.files, target, status=1))
        self.assertFalse(target.exists())

    def test_a_readme_without_commands_is_noticed(self):
        """Goal: the job `download` cannot pass without doing anything. Method: a README without
        the section, one without `wget`, and wrong usage."""
        self.replace("README.md", "wget ", "fetch ")
        self.assertIn("one command with `wget`", self.start("readme_commands", "--wget", status=1))
        self.replace("README.md", "## Install\n", "## Other\n")
        self.assertIn("has no commands", self.start("readme_commands", status=1))
        self.start("readme_commands", "--curl", status=2)
