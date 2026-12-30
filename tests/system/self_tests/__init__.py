"""Tests of the runner itself. They need no virtual machine, no Nix build and no internet access."""

import shutil
import unittest

from runner import places


class RunnerTest(unittest.TestCase):
    """Gives each test an empty folder of its own, which is deleted if the test passes."""

    def setUp(self):
        # Several files of tests run at once, and some of their tests have the same name.
        _, file, _, name = self.id().split(".")
        self.folder = places.TARGET / "self-test" / file.removeprefix("test_") / name[:60]
        shutil.rmtree(self.folder, ignore_errors=True)
        self.folder.mkdir(parents=True)

    def tearDown(self):
        outcome = self._outcome.result
        failed = [test for test, _ in outcome.failures + outcome.errors if test is self]
        if not failed:
            shutil.rmtree(self.folder)
