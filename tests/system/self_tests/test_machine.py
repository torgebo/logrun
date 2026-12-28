import base64
import dataclasses
import os
import re
import unittest.mock

from runner import compare, limits, machine, places, scenarios, systems
from self_tests import RunnerTest


class MachineTest(RunnerTest):
    def words(self, architecture, computer):
        """The options of the emulator on a computer of a certain architecture."""
        kind = os.uname_result(("Linux", "here", "1", "1", computer))
        with unittest.mock.patch.object(os, "uname", return_value=kind), \
                unittest.mock.patch.object(places, "program", lambda name, *folder: name), \
                unittest.mock.patch.object(machine.subprocess, "run"), \
                unittest.mock.patch.object(machine.shutil, "copyfile"):
            system = next(s for s in systems.read() if s.architecture == architecture)
            folder = self.folder / f"{architecture}-on-{computer}"
            folder.mkdir()
            guest = machine.Machine(system, None, folder, None)
            return guest, " ".join(map(str, guest._platform_words()))

    def test_only_another_architecture_is_emulated(self):
        """Goal: hardware support is used wherever it exists, and only there. Method: both
        architectures on both kinds of computers."""
        for architecture in systems.ARCHITECTURES:
            for computer in systems.ARCHITECTURES:
                guest, words = self.words(architecture, computer)
                self.assertTrue(words.startswith(f"qemu-system-{architecture} "), words)
                self.assertEqual(guest.is_emulated, architecture != computer)
                self.assertEqual("tcg" in words, guest.is_emulated)
                self.assertEqual("kvm" in words, not guest.is_emulated)

    def test_emulated_systems_get_more_time(self):
        """Goal: a slow system is not taken for a broken one. Method: compare both limits."""
        native, _ = self.words("aarch64", "aarch64")
        emulated, _ = self.words("aarch64", "x86_64")
        self.assertEqual(native.limit("COMMAND"), limits.COMMAND_S_MAX)
        self.assertEqual(emulated.limit("COMMAND"), limits.COMMAND_EMULATED_S_MAX)
        self.assertGreater(emulated.limit("COMMAND"), native.limit("COMMAND"))
        self.assertEqual(emulated.remote.limit_s, limits.COMMAND_EMULATED_S_MAX)
        for name in ("COMMAND", "SCREEN"):
            self.assertLess(emulated.limit(name), limits.SCENARIO_EMULATED_S_MAX)

    def test_a_system_can_report_a_start_that_hangs(self):
        """Goal: a start that does not finish can be explained. Method: read what the system gets
        from outside. The time must leave room for the report before the start is given up."""
        for computer in systems.ARCHITECTURES:
            guest, _ = self.words("x86_64", computer)
            unit = self.unit(guest, "report_start.service")
            wait_s = int(re.search(r"sleep (\d+);", unit).group(1))
            self.assertLess(wait_s, guest.limit("START") - 20)
            self.assertGreater(wait_s, guest.limit("START") // 2)

    def unit(self, guest, name):
        """The text for a unit of the system that the machine gets from outside."""
        found = [word.partition(f"{name}=")[2] for word in guest._unit_words() if name in word]
        self.assertEqual(len(found), 1)
        return base64.b64decode(found[0], validate=True).decode()

    def test_no_service_from_the_early_start_is_left_over(self):
        """Goal: `multipathd` of Ubuntu 26.04 cannot hold up the start for 90 seconds (R6). Method:
        the setting that keeps it out of the early start, and only out of that."""
        guest, _ = self.words("x86_64", "x86_64")
        lines = self.unit(guest, "multipathd.service").split()
        self.assertEqual(lines, ["[Unit]", "ConditionPathExists=!/etc/initrd-release"])

    def test_time_is_not_judged_in_emulation(self):
        """Goal: FR-013: an emulated system does not fail because it is slow, and the report says
        so. Method: the same missed limit both ways, and another failure, which still counts."""
        scenario = scenarios.Scenario("C99", "example", ("001/FR-022",), ())

        @dataclasses.dataclass
        class Guest:
            is_emulated: bool
            remote: object = None

        for is_emulated in (False, True):
            context = compare.Context(scenario, Guest(is_emulated), self.folder, "python3")
            context.require_time("001/FR-022", "at most 5 s", False, "9 s")
            self.assertEqual(len(context.failures), 0 if is_emulated else 1)
            self.assertEqual(len(context.notes), 1 if is_emulated else 0)
            context.require("001/FR-022", "a warning", False, "none")
            self.assertEqual(context.failures[-1].expectation, "a warning")
