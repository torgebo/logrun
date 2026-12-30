import hashlib
import re
import subprocess

from runner import places
from self_tests import RunnerTest

SET_UP = places.PROJECT / ".github" / "set_up"
README = places.PROJECT / "README.md"


class SetUpTest(RunnerTest):
    """`.github/set_up` with pretended commands, because the real ones would change this computer.
    They note how they were called."""

    def setUp(self):
        super().setUp()
        self.programs = self.folder / "programs"
        self.programs.mkdir()
        self.calls = self.folder / "calls"
        self.calls.touch()
        self.kvm = self.folder / "kvm"
        self.kvm.touch()
        self.pretend("sudo", 'case "$1" in tee) cat >/dev/null ;; esac')
        self.pretend("rustup")
        self.pretend("curl", f"cp '{self.folder}/download' install")
        self.pretend("sh", "echo installed")

    def pretend(self, name, action=":"):
        program = self.programs / name
        program.write_text(f"#!/bin/sh\necho \"{name} $*\" >>'{self.calls}'\n{action}\n")
        program.chmod(0o755)

    def set_up(self, *parts, status=0, **changed):
        environment = {"PATH": f"{self.programs}:/usr/bin:/bin", "GITHUB_ACTIONS": "true",
                       "SET_UP_KVM": str(self.kvm), "TMPDIR": str(self.folder)}
        done = subprocess.run(["/bin/sh", SET_UP, *parts], env={**environment, **changed},
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(done.returncode, status, done.stdout)
        return done.stdout

    def called(self):
        return self.calls.read_text().splitlines()

    def test_other_computers_are_left_alone(self):
        """Goal: a developer who starts the script by mistake keeps their system as it is. Method:
        without the variable that GitHub sets, and with another value."""
        for value in ({"GITHUB_ACTIONS": ""}, {"GITHUB_ACTIONS": "false"}):
            for part in ("packages", "nix", "virtual_machines"):
                self.assertIn("only for machines of GitHub", self.set_up(part, status=1, **value))
        self.assertEqual(self.called(), [])

    def test_the_packages_are_those_of_the_readme(self):
        """Goal: the README lists everything that the tests need, because GitHub installs nothing
        else (FR-003, FR-005). Method: compare both lists."""
        self.set_up("packages")
        installed = [call for call in self.called() if "apt-get install" in call]
        self.assertEqual(len(installed), 1)
        packages = installed[0].split("--no-install-recommends ")[1].split()
        rows = re.findall(r"^\| Debian, Ubuntu \| `(.+)` \|$", README.read_text(), re.MULTILINE)
        self.assertEqual(len(rows), 2)
        needed = set(" ".join(rows).split()) - {"rustup"}
        self.assertEqual(sorted(packages), sorted(needed))
        self.assertIn("rustup toolchain install", self.called())

    def test_a_failed_installation_is_a_failure(self):
        """Goal: the checks do not start on a machine that is not ready. Method: the package
        manager fails."""
        self.pretend("sudo", "exit 100")
        self.set_up("packages", status=100)
        self.assertEqual(len(self.called()), 1)

    def test_nix_is_installed_only_with_the_right_checksum(self):
        """Goal: FR-023: nobody can replace the installation script. Method: another content, then
        the content whose checksum is in the script, which is replaced for this test."""
        content = b"echo installation\n"
        (self.folder / "download").write_bytes(content)
        output = self.set_up("nix", status=1)
        self.assertIn("FAILED", output)
        self.assertEqual([call for call in self.called() if call.startswith("sh ")], [])
        text, count = re.subn(r"[0-9a-f]{64}", hashlib.sha256(content).hexdigest(),
                              SET_UP.read_text())
        self.assertEqual(count, 1)
        changed = self.folder / "set_up"
        changed.write_text(text)
        environment = {"PATH": f"{self.programs}:/usr/bin:/bin", "GITHUB_ACTIONS": "true",
                       "TMPDIR": str(self.folder)}
        subprocess.run(["/bin/sh", changed, "nix"], env=environment, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.assertIn("sh install --daemon --yes --no-channel-add", self.called())
        address = next(call for call in self.called() if call.startswith("curl "))
        self.assertRegex(address, r" https://releases\.nixos\.org/nix/nix-\d+\.\d+\.\d+/install$")

    def test_missing_hardware_support_is_reported(self):
        """Goal: the reason is visible before anything has been downloaded (002/FR-019). Method:
        no device, one without rights, and one that can be used."""
        self.set_up("virtual_machines")
        self.assertTrue(any("udevadm" in call for call in self.called()))
        self.kvm.chmod(0)
        self.assertIn("may not be used", self.set_up("virtual_machines", status=1))
        self.kvm.unlink()
        self.assertIn("offers no hardware support", self.set_up("virtual_machines", status=1))

    def test_an_arm_machine_is_asked(self):
        """Goal: FR-007: hardware support is used if the machine has it. Method: a machine with and
        without a device that can be used, and one that is not an ARM machine."""
        def answer():
            found = [line for line in self.set_up("arm_machine").splitlines() if "machine=" in line]
            self.assertEqual(len(found), 1)
            return found[0]

        self.pretend("uname", "echo aarch64")
        self.assertEqual(answer(), "machine=ubuntu-24.04-arm")
        self.pretend("uname", "echo x86_64")
        self.assertEqual(answer(), "machine=ubuntu-24.04")
        self.pretend("uname", "echo aarch64")
        self.kvm.chmod(0)
        self.assertEqual(answer(), "machine=ubuntu-24.04")
        self.kvm.unlink()
        self.assertEqual(answer(), "machine=ubuntu-24.04")

    def test_wrong_usage_is_refused(self):
        """Goal: a typing mistake in a workflow is noticed. Method: no part, and an unknown one
        after a correct one."""
        self.set_up(status=2)
        self.set_up("packages", "typo", status=2)
        self.assertEqual(self.called(), [])
