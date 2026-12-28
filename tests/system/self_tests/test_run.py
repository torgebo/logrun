import os
import subprocess
import time

from runner import limits, places, systems
from self_tests import RunnerTest

RUN = places.SYSTEM_TESTS / "run"
ENOUGH_KIB = 100_000_000


class RunTest(RunnerTest):
    """The checks before the start. Each test gives the script other places to look at, and wrong
    usage as the last option, so that it can never start a machine."""

    def setUp(self):
        super().setUp()
        nix = self.folder / "nix"
        nix.mkdir()
        for name in ("nix-build",):
            (nix / name).write_text("#!/bin/sh\nexit 0\n")
            (nix / name).chmod(0o755)
        (self.folder / "kvm").touch()
        self.write_memory(ENOUGH_KIB)
        self.places = {
            "PATH": "/usr/sbin:/usr/bin:/sbin:/bin",
            "SYSTEM_TESTS_NIX": str(nix),
            "SYSTEM_TESTS_KVM": str(self.folder / "kvm"),
            "SYSTEM_TESTS_MEMINFO": str(self.folder / "meminfo"),
            "SYSTEM_TESTS_FREE_DISK_KIB": str(ENOUGH_KIB),
        }
        self.program = self.folder / "program"
        self.write_program(0x3E)

    def write_memory(self, free_kib):
        (self.folder / "meminfo").write_text(f"MemTotal: 1 kB\nMemAvailable: {free_kib} kB\n")

    def write_program(self, machine, more=b""):
        self.program.write_bytes(b"\x7fELF" + bytes(14) + bytes([machine, 0]) + more)

    def run_script(self, *options, **changed):
        words = [RUN, "--arch", "x86_64", "--program", self.program, *options, "--unknown"]
        start = time.monotonic()
        done = subprocess.run(words, env={**self.places, **changed}, capture_output=True, text=True)
        self.assertLess(time.monotonic() - start, limits.CHECKS_S_MAX)
        return done

    def refuse(self, *messages, **changed):
        done = self.run_script(**changed)
        self.assertEqual((done.returncode, done.stdout), (3, ""), done.stderr)
        self.assertEqual(done.stderr.splitlines(), list(messages))

    def test_nothing_is_missing(self):
        """Goal: the other tests fail for the right reason. Method: all checks pass, and the runner
        then refuses the unknown option."""
        done = self.run_script()
        self.assertEqual(done.returncode, 2, done.stderr)
        self.assertIn("--unknown", done.stderr)

    def test_everything_missing_is_reported_at_once(self):
        """Goal: the developer does not fix one problem after the other (FR-019). Method: neither
        Nix nor hardware support."""
        self.refuse(
            'Nix was not found. See "System tests" in the README.',
            "This computer offers no hardware support for virtual machines. "
            "It may be switched off in the firmware.",
            SYSTEM_TESTS_NIX="/none", SYSTEM_TESTS_KVM="/none",
        )

    def test_missing_permission_names_the_remedy(self):
        """Goal: the message can be followed directly (SC-009). Method: a file without rights."""
        (self.folder / "kvm").chmod(0)
        self.refuse('Your account may not use /dev/kvm. Run: sudo usermod -aG kvm "$USER", '
                    "then log in again.")

    def test_memory_just_below_and_at_the_limit(self):
        """Goal: too little memory is noticed before the start. Method: around 2 GB."""
        self.write_memory(1_953_125)
        self.assertEqual(self.run_script().returncode, 2)
        self.write_memory(1_953_124)
        self.refuse("At least 2 GB of free memory are needed, and there are 1.9.")
        self.write_memory(900_000)
        self.refuse("At least 2 GB of free memory are needed, and there are 0.9.")

    def test_disk_space_depends_on_what_is_missing(self):
        """Goal: the tests do not fill the disk. Method: 1 GB free."""
        done = self.run_script(SYSTEM_TESTS_FREE_DISK_KIB="976563")
        self.assertEqual(done.returncode, 3)
        self.assertRegex(done.stderr, r"^About \d+\.\d GB are needed for downloads and test "
                         r"systems, and there are 1\.0\.\n$")

    def test_wrong_program_files_are_refused(self):
        """Goal: only a file as users get it is tested (FR-010). Method: another architecture, a
        text, a missing file, and one that can simulate failures."""
        path = self.program
        for content in (b"\x7fELF" + bytes(14) + b"\xb7\x00", b"#!/bin/sh\n", b""):
            path.write_bytes(content)
            self.refuse(f"{path} is not a program for x86_64")
        self.write_program(0x3E, b"..LOGRUN_FAULT..")
        self.refuse(f"{path} was built with fault_injection")
        path.unlink()
        self.refuse(f"{path} is not a program for x86_64")

    def test_help_works_without_anything(self):
        """Goal: the options can be read before the setup. Method: no Nix, and every option of the
        contract is in the text."""
        environment = {**self.places, "SYSTEM_TESTS_NIX": "/none"}
        done = subprocess.run([RUN, "--help"], env=environment, capture_output=True, text=True)
        self.assertEqual((done.returncode, done.stderr), (0, ""))
        contract = places.PROJECT / "specs/002-linux-system-tests/contracts/command.md"
        listed = [line.split("`")[1].split()[0] for line in contract.read_text().splitlines()
                  if line.startswith("| `--")]
        self.assertGreaterEqual(len(listed), 10)
        for option in listed:
            self.assertIn(f"  {option} ", done.stdout)

    def test_the_script_reads_the_sizes_correctly(self):
        """Goal: the check for disk space is right, although the shell cannot read JSON. Method: the
        same sum in the script and in the runner."""
        for architecture in systems.ARCHITECTURES:
            chosen = [s for s in systems.read() if s.architecture == architecture and s.image]
            script = RUN.read_text()
            function = script[script.index("wanted_images() {"):script.index("check_nix() {")]
            words = ["sh", "-c", f"{function}\narchitecture={architecture} systems=\nwanted_images"]
            done = subprocess.run(words, cwd=places.PROJECT, capture_output=True, text=True)
            found = dict(line.split() for line in done.stdout.splitlines())
            expected = {s.image.file_name: str(s.image.size_bytes) for s in chosen}
            self.assertEqual(found, expected)

    def test_own_settings_do_not_reach_the_tests(self):
        """Goal: the developer's own store stays untouched (FR-003). Method: look at what the
        script passes on, with a Nix that shows its environment."""
        nix = self.folder / "nix" / "nix-build"
        nix.write_text("#!/bin/sh\nenv | grep '^LOGRUN_' >&2\nexit 9\n")
        done = self.run_script(LOGRUN_STORE_PATH="/mine", LOGRUN_HEAD_SIZE_MIB_MAX="1")
        self.assertEqual((done.returncode, done.stderr), (9, ""))
        self.assertNotIn("LOGRUN_STORE_PATH", os.environ)
