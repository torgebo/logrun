import hashlib
import os
import shutil
import subprocess
import tarfile

from runner import places
from self_tests import RunnerTest

BUILD = places.PROJECT / "release" / "build"
NAMES = [f"logrun-0.1.0-linux-{platform}{kind}.tar.gz"
         for platform in ("aarch64", "x86_64") for kind in ("-debug", "")]
CONTENT = ["LICENSE-APACHE", "LICENSE-MIT", "README.md", "THIRD-PARTY-LICENSES.md", "logrun"]
# Stands for the program. The first line makes it start, the rest is what the checks look for.
PROGRAM = "#!/bin/sh\necho logrun 0.1.0\n# {more}\n"
CARGO = """#!/bin/sh
echo "$PWD: cargo $*" >>'{calls}'
env >>'{calls}.environment'
case "$*" in
    *--release*) profile=release ;;
    *) profile=debug-build ;;
esac
platform="$(echo "$*" | sed 's/.*--target \\([a-z0-9_]*\\)-.*/\\1/')"
target="$(echo "$*" | sed 's/.*--target-dir \\([^ ]*\\).*/\\1/')"
{action}
mkdir -p "$target/$platform-unknown-linux-musl/$profile"
cp '{program}' "$target/$platform-unknown-linux-musl/$profile/logrun"
"""
# Prints what the script looks for, in the way of the real program.
READELF = """#!/bin/sh
case "$*" in *aarch64*) echo '  Machine: AArch64' ;; *) echo '  Machine: X86-64' ;; esac
sed -n 's/^# library/ NEEDED/p' "$3"
"""


class BuildTest(RunnerTest):
    """`release/build` in a small project with a pretended Cargo, so nothing is compiled."""

    def setUp(self):
        super().setUp()
        self.project = self.folder / "project"
        self.tools, self.home = self.folder / "tools", self.folder / "home"
        for folder in (self.tools / "bin", self.home, self.project / "release",
                       self.project / "tests/system"):
            folder.mkdir(parents=True)
        shutil.copy(BUILD, self.project / "release")
        for name in CONTENT[:-1]:
            (self.project / name).write_text(f"{name}\n")
        (self.project / ".gitignore").write_text("/target/\n")
        (self.project / "Cargo.toml").write_text('[package]\nname = "logrun"\nversion = "0.1.0"\n')
        self.executable(self.project / "tests/system/provide", f"#!/bin/sh\necho '{self.tools}'\n")
        (self.tools / "settings").write_text("export CC_x86_64_unknown_linux_musl=pretended\n")
        for name in ("tar", "gzip"):
            (self.tools / "bin" / name).symlink_to(shutil.which(name, path="/usr/bin:/bin"))
        self.executable(self.tools / "bin/readelf", READELF)
        self.calls = self.folder / "calls"
        self.program()
        self.cargo()
        self.git("init", "-q")
        self.commit()

    def executable(self, path, text):
        path.write_text(text)
        path.chmod(0o755)

    def cargo(self, action=":"):
        text = CARGO.format(calls=self.calls, program=self.folder / "program", action=action)
        self.executable(self.tools / "bin/cargo", text)

    def program(self, more="", text=PROGRAM):
        self.executable(self.folder / "program", text.format(more=more))

    def git(self, *words):
        names = ["-c", "user.name=Tester", "-c", "user.email=tester@example.invalid"]
        subprocess.run(["git", "-C", self.project, *names, *words], check=True,
                       env={**os.environ, "GIT_COMMITTER_DATE": "2026-12-30T12:00:00Z"})

    def commit(self):
        self.git("add", "--all")
        self.git("commit", "-q", "-m", "text")

    def build(self, *arguments, status=0, **changed):
        environment = {"PATH": f"{self.tools}/bin:/usr/bin:/bin", "HOME": str(self.home)}
        done = subprocess.run([self.project / "release/build", *arguments], cwd=self.folder,
                              env={**environment, **changed}, text=True, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, timeout=60)
        self.assertEqual(done.returncode, status, done.stdout)
        left = [path.name for path in (self.project / "target").glob("release-build*")]
        self.assertEqual(left, [], "the folder for building is deleted")
        return done.stdout

    def refuse(self, message):
        output = self.build(status=1)
        self.assertIn(f"FAILED: {message}", output)
        self.assertFalse((self.project / "target/release-files/SHA256SUMS").exists())

    def test_all_files_with_their_checksums(self):
        """Goal: FR-015, FR-016: the files have the right names and contents. Method: build, unpack
        each one, and compare the checksums."""
        output = self.build()
        folder = self.project / "target/release-files"
        self.assertEqual(sorted(path.name for path in folder.iterdir()), ["SHA256SUMS", *NAMES])
        lines = (folder / "SHA256SUMS").read_text().splitlines()
        self.assertEqual([line.split("  ")[1] for line in lines], NAMES)
        for line, name in zip(lines, NAMES):
            digits = hashlib.sha256((folder / name).read_bytes()).hexdigest()
            self.assertEqual(line, f"{digits}  {name}")
            self.assertIn(line, output)
            top = name.removesuffix(".tar.gz")
            with tarfile.open(folder / name) as archive:
                entries = {entry.name: entry for entry in archive.getmembers()}
            self.assertEqual(list(entries), [top, *(f"{top}/{part}" for part in CONTENT)])
            for path, entry in entries.items():
                is_open = path in (top, f"{top}/logrun")
                self.assertEqual(entry.mode & 0o777, 0o755 if is_open else 0o644, path)
                self.assertEqual((entry.uid, entry.gid, entry.uname), (0, 0, ""), path)
                self.assertEqual(entry.mtime, 1_798_632_000, path)

    def test_the_same_commit_gives_the_same_bytes(self):
        """Goal: everybody can repeat a build. Method: another folder, other rights and times of the
        files, and settings of the developer that change what a compiler does."""
        self.build()
        first = (self.project / "target/release-files/SHA256SUMS").read_bytes()
        other = self.folder / "somewhere-else"
        subprocess.run(["git", "clone", "-q", self.project, other], check=True, umask=0o077)
        self.project = other
        self.build(self.folder / "files", RUSTFLAGS="-Copt-level=0", CFLAGS="-O0",
                   CARGO_PROFILE_RELEASE_LTO="off", TZ="Asia/Tokyo")
        self.assertEqual((self.folder / "files/SHA256SUMS").read_bytes(), first)
        for call in self.calls.read_text().splitlines():
            self.assertIn(" build ", call)
            self.assertIn(" --locked ", call)
        environment = (self.calls.with_name("calls.environment")).read_text()
        # Otherwise, a file with settings in the developer's home folder would count.
        self.assertIn("CARGO_ENCODED_RUSTFLAGS=\n", environment)
        self.assertIn("CC_x86_64_unknown_linux_musl=pretended\n", environment)
        for name in ("RUSTFLAGS=", "CFLAGS=", "CARGO_PROFILE_RELEASE_LTO"):
            self.assertNotIn(f"\n{name}", environment)

    def test_only_commits_are_built(self):
        """Goal: a published file belongs to a commit. Method: a changed file is refused, and a new
        one is not in the folder that Cargo gets."""
        (self.project / "src.rs").touch()
        self.cargo('if [ -e src.rs ]; then echo "src.rs is there"; exit 9; fi')
        self.build()
        self.assertNotIn(f"{self.project}: cargo", self.calls.read_text())
        (self.project / "README.md").write_text("changed\n")
        self.build(status=1)
        self.assertIn("FAILED: there are changes that are not committed", self.build(status=1))

    def test_unsuitable_programs_are_refused(self):
        """Goal: FR-013, FR-021, and the limits of the data model. Method: a program with each
        fault."""
        for more, message in [
            ("LOGRUN_FAULT", "was built with fault_injection"),
            ("/home/somebody/x", "contains a path of this computer"),
            ("/nix/store/x", "contains a path of this computer"),
            (str(self.home), "contains a path of this computer"),
        ]:
            self.program(more)
            self.refuse("logrun-0.1.0-linux-")
            self.assertIn(message, self.build(status=1))
        self.program(text=PROGRAM + "# library libc.so.6\n")
        self.assertIn("needs a library", self.build(status=1))
        self.program(text="#!/bin/sh\necho logrun 0.1.1\n")
        self.refuse("logrun-0.1.0-linux-x86_64 reports `logrun 0.1.1` as its version")

    def test_large_files_are_refused(self):
        """Goal: the limit of 20 MB. Method: just below and just above it, with data that cannot be
        compressed."""
        text = PROGRAM.format(more="").encode() + b"exit\n"
        path = self.folder / "program"
        path.write_bytes(text + os.urandom(19_900_000))
        self.build()
        path.write_bytes(text + os.urandom(20_000_000))
        self.assertIn("has more than 20000000 bytes", self.build(status=1))

    def test_a_program_for_the_wrong_processor_is_refused(self):
        """Goal: the name of a file is right. Method: a tool that reports the other processor."""
        self.executable(self.tools / "bin/readelf", "#!/bin/sh\necho '  Machine: AArch64'\n")
        self.refuse("logrun-0.1.0-linux-x86_64 is not a program for x86_64")

    def test_a_failed_build_is_a_failure(self):
        """Goal: nothing is packed after a failure, whatever the other platform does. Method: Cargo
        fails for one of them."""
        for platform in ("aarch64", "x86_64"):
            self.cargo(f'if [ "$platform" = {platform} ]; then echo "error: example"; exit 101; fi')
            self.refuse(f"the program for {platform} could not be built")
            self.assertIn("error: example", self.build(status=1))

    def test_foreign_files_stay(self):
        """Goal: a mistyped folder does no harm. Method: a folder with something else in it."""
        folder = self.folder / "mine"
        folder.mkdir()
        (folder / "notes").write_text("important")
        self.assertIn("contains other files", self.build(folder, status=1))
        self.assertEqual((folder / "notes").read_text(), "important")
        self.assertFalse(self.calls.exists())
