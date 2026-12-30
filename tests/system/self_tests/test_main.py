import contextlib
import dataclasses
import importlib
import io
import json
import os
import signal
import subprocess
import threading
import time
import unittest.mock

from runner import limits, places, pool, prepare, results, scenarios, systems, worker
from self_tests import RunnerTest

main = importlib.import_module("runner.__main__")
WAITS_MAX = 1_000
PROGRAM = worker.Program(places.SYSTEM_TESTS / "run", "0" * 64, "0.0.0")


def job_passes(job, folder):
    result = worker.empty_result(job, "not run", "?")
    result.status, result.reason = "passed", ""
    (folder / worker.RESULT).write_text(json.dumps(dataclasses.asdict(result)))


def job_waits(job, folder):
    """Starts a program of its own, as a scenario starts an emulator."""
    child = subprocess.Popen(["sleep", "300"])
    path = folder.parents[2] / "child"  # The folder of the test.
    path.with_suffix(".new").write_text(str(child.pid))
    path.with_suffix(".new").rename(path)
    child.wait()


def job_crashes(job, folder):
    raise RuntimeError("on purpose")


def example(identifier, duration_s=1, **fields):
    return scenarios.Scenario(identifier, "example", (), (), duration_s=duration_s, **fields)


class MainTest(RunnerTest):
    def setUp(self):
        super().setUp()
        self.system = systems.read()[0]
        for name in ("RUNNING", "RESULTS", "PROJECT"):
            path = self.folder if name == "PROJECT" else self.folder / name.lower()
            change = unittest.mock.patch.object(places, name, path)
            change.start()
            self.addCleanup(change.stop)
        self.output = io.StringIO()

    def session(self, function, *arguments):
        options = main.parse([*arguments])
        session = main.Session(options, [self.system], function)
        self.addCleanup(session.close)
        session.accounts = None
        session._images = {self.system: prepare.Prepared(None, {"kernel": "1", "python": ""})}
        return session

    def run_all(self, function, *entries):
        session = self.session(function)
        with contextlib.redirect_stdout(self.output):
            status = session.run_scenarios([(e, self.system) for e in entries], PROGRAM)
        return status, {result.scenario: result for result in session.results}

    def is_running(self, number):
        try:
            os.kill(number, 0)
        except ProcessLookupError:
            return False
        return True

    def test_success_and_crash(self):
        """Goal: a scenario without a result has failed (FR-005). Method: one job that leaves a
        result and one that crashes."""
        self.assertEqual(self.run_all(job_passes, example("C01"))[0], main.PASSED)
        status, found = self.run_all(job_crashes, example("C01"))
        self.assertEqual((status, found["C01"].status), (main.FAILED, "failed"))
        logs = list(places.RESULTS.glob("*/C01-*/worker.log"))
        self.assertIn("on purpose", logs[0].read_text())

    def test_a_scenario_ends_at_its_time_limit(self):
        """Goal: a hanging scenario fails, the next one runs, and nothing is left (FR-007).
        Method: a job that waits for a program of its own, with a short limit."""
        with unittest.mock.patch.object(limits, "SCENARIO_S_MAX", 0.5):
            status, found = self.run_all(job_waits, example("C01"))
        self.assertEqual((status, found["C01"].status), (main.FAILED, "failed"))
        self.assertIn("still running after 0.5 s", found["C01"].reason)
        self.assertFalse(self.is_running(int((self.folder / "child").read_text())))

    def test_a_second_system_of_another_architecture(self):
        """Goal: C23 works on both kinds of computers. There, a system on ARM and one on x86_64
        exchange a store, and one of them is emulated, whichever computer it is. Method: look at
        the job and its time limit, with and without the program for x86_64."""
        here = next(s for s in systems.read() if s.architecture == "aarch64")
        there = systems.read()[0]
        entry = example("C23", machines=2, origin=lambda _: there.full_name)
        path = self.folder / "program"
        path.touch()  # For another architecture, a program cannot say its version.
        for computer in systems.ARCHITECTURES:
            for other in ([], ["--other-program", str(path)]):
                kind = os.uname_result(("Linux", "x", "1", "1", computer))
                with unittest.mock.patch.object(os, "uname", return_value=kind), \
                        unittest.mock.patch.object(pool, "run") as run, \
                        contextlib.redirect_stdout(self.output):
                    session = self.session(job_passes, "--arch", "aarch64", *other)
                    image = prepare.Prepared(None, {"kernel": "1", "python": ""})
                    session._images = {here: image, there: image}
                    program = dataclasses.replace(PROGRAM, version="a")
                    session.run_scenarios([(entry, here)], program)
                    session.close()
                tasks = [task for call in run.call_args_list for task in call.args[0]]
                if not other:
                    self.assertEqual(tasks, [])
                    self.assertEqual(session.results[0].status, "not run")
                    self.assertIn("--other-program", session.results[0].reason)
                    continue
                self.assertEqual(tasks[0].limit_s, limits.SCENARIO_EMULATED_S_MAX)
                self.assertEqual(tasks[0].argument.program.version, "a")
                self.assertNotEqual(tasks[0].argument.origin[2].version, "a")

    def test_ctrl_c_ends_everything(self):
        """Goal: Ctrl-C leaves nothing behind (SC-008) and is not a success. Method: send SIGINT
        while one job runs and one waits."""
        session = self.session(job_waits, "--jobs", "1")
        jobs = [(example("C01"), self.system), (example("C02"), self.system)]

        def interrupt():
            for _ in range(WAITS_MAX):
                if (self.folder / "child").exists():
                    break
                time.sleep(0.01)
            os.kill(os.getpid(), signal.SIGINT)

        threading.Thread(target=interrupt, daemon=True).start()
        with contextlib.redirect_stdout(self.output), self.assertRaises(KeyboardInterrupt):
            session.run_scenarios(jobs, PROGRAM)
        self.assertEqual([entry.status for entry in session.results], ["not run", "not run"])
        self.assertFalse(self.is_running(int((self.folder / "child").read_text())))

    def test_order_and_unknown_names(self):
        """Goal: the basic scenario comes first, and typing mistakes explain themselves. Method:
        three scenarios with different durations."""
        listed = [example("C01", 5), example("C02", 50), example("C25", 10)]
        order = [entry.identifier for entry, _ in main.select(listed, [self.system], [])]
        self.assertEqual(order, ["C25", "C02", "C01"])
        with self.assertRaisesRegex(main.WrongUsage, "Valid are: C01, C02, C25"):
            main.select(listed, [self.system], ["C99"])
        other = example("C24", does_not_concern=lambda _: "other architecture")
        with self.assertRaises(main.WrongUsage):
            main.select([other], [self.system], [])

    def test_the_self_test_notices_failures(self):
        """Goal: a failure in any file of tests is a failure of all. Method: a folder with two
        files of tests, of which one fails, then only the other one, then none."""
        tests = self.folder / "self_tests"
        tests.mkdir()
        (tests / "__init__.py").touch()
        for name, value in (("good", 1), ("bad", 2)):
            (tests / f"test_{name}.py").write_text(
                f"import unittest\n\n\nclass T(unittest.TestCase):\n"
                f"    def test_{name}(self):\n        self.assertEqual({value}, 1)\n")
        with contextlib.redirect_stdout(self.output):
            self.assertEqual(main.self_test(self.folder), main.FAILED)
            self.assertIn("FAIL: test_bad", self.output.getvalue())
            self.assertEqual(self.output.getvalue().count("Ran 1 test in"), 2)
            (tests / "test_bad.py").unlink()
            self.assertEqual(main.self_test(self.folder), main.PASSED)
            (tests / "test_good.py").unlink()
            self.assertEqual(main.self_test(self.folder), main.FAILED)

    def test_wrong_usage_gives_2(self):
        """Goal: a mistake in the options starts nothing. Method: four mistakes."""
        silent = contextlib.redirect_stderr(self.output)
        with silent, contextlib.redirect_stdout(self.output):
            self.assertEqual(main.main(["--system", "other"]), main.WRONG_USAGE)
            self.assertEqual(main.main(["--scenario", "C99"]), main.WRONG_USAGE)
            self.assertEqual(main.main(["--list"]), main.PASSED)
            for wrong in (["--jobs", "0"], ["--unknown"]):
                with self.assertRaises(SystemExit) as raised:
                    main.main(wrong)
                self.assertEqual(raised.exception.code, main.WRONG_USAGE)
        self.assertIn("alpine-3.25", self.output.getvalue())
        self.assertFalse(places.RUNNING.exists())

    def test_folders_of_killed_runs_are_deleted(self):
        """Goal: a killed run does not fill the disk, and nobody deletes what is in use. Method: one
        folder in use, one that is not, one that was made just now, and an old one without a
        lock."""
        used = self.session(job_passes)
        (places.RUNNING / "19990101-000000").mkdir()
        (places.RUNNING / "19990101-000000" / "lock").touch()
        (places.RUNNING / "new").mkdir()
        (places.RUNNING / "old").mkdir()
        os.utime(places.RUNNING / "old", (0, 0))
        self.session(job_passes)
        self.assertTrue(used.running.exists())
        left = {path.name for path in places.RUNNING.iterdir()}
        self.assertIn("new", left)
        self.assertFalse(left & {"19990101-000000", "old"})

    def test_the_number_of_machines_has_limits(self):
        """Goal: the computer is not overloaded (principle II). Method: values around each limit."""
        one = limits.FREE_MEMORY_PER_MACHINE_MIB
        self.assertEqual(pool.machines_at_once(None, 99 * one, 8), (8, ""))
        self.assertEqual(pool.machines_at_once(None, 99 * one, 99), (limits.MACHINES_MAX, ""))
        self.assertEqual(pool.machines_at_once(3, 99 * one, 8), (3, ""))
        self.assertEqual(pool.machines_at_once(None, 8 * one, 8), (8, ""))
        number, message = pool.machines_at_once(None, 8 * one - 1, 8)
        self.assertEqual(number, 7)
        self.assertIn("Only 7 instead of 8 machines", message)
        self.assertEqual(pool.machines_at_once(None, 0, 8)[0], 1)

    def test_emulated_machines_do_not_slow_each_other_down(self):
        """Goal: an emulated processor, which is always busy, has one of the computer for itself.
        Method: computers with many processors, and with a single one."""
        self.assertEqual(limits.MACHINE_PROCESSORS, 2)
        self.assertEqual(pool.machines_at_once(None, 99_999, 8, is_emulated=True), (4, ""))
        self.assertEqual(pool.machines_at_once(3, 99_999, 8, is_emulated=True), (3, ""))
        self.assertEqual(pool.machines_at_once(None, 99_999, 1, is_emulated=True), (1, ""))

    def test_a_scenario_that_needs_quiet_has_its_processors_for_itself(self):
        """Goal: other machines do not falsify a measurement in milliseconds. Method: record what is
        started together and how many at once, and the numbers for several computers."""
        entries = [example("C01", needs_quiet=True), example("C02"), example("C03")]
        groups = []

        def record(tasks, slots, finish):
            groups.append(([task.argument.scenario.identifier for task in tasks], slots))

        with unittest.mock.patch.object(pool, "run", record), \
                unittest.mock.patch.object(pool, "processors", lambda: 8), \
                unittest.mock.patch.object(pool, "free_memory_mib", lambda: 99_999):
            self.run_all(job_passes, *entries)
        self.assertEqual(groups, [(["C02", "C03"], 8), (["C01"], 4)])
        self.assertEqual(self.run_all(job_passes, *entries)[0], main.PASSED)
        self.assertEqual(limits.MACHINE_PROCESSORS, 2)
        self.assertEqual([pool.quiet_machines(8, number) for number in (1, 2, 7, 8, 64)],
                         [1, 1, 3, 4, 8])
        self.assertEqual([pool.quiet_machines(number, 8) for number in (1, 3)], [1, 3])

    def test_large_scenarios_wait_for_room(self):
        """Goal: a scenario with two machines counts twice. Method: record what runs together."""
        entries = [example("C01", machines=2), example("C02"), example("C03")]
        found = self.run_all(job_passes, *entries)[1]
        self.assertEqual({entry.status for entry in found.values()}, {results.PASSED})
        pending = [pool.Task(None, None, None, 1, machines) for machines in (2, 1, 1)]
        running = {}
        with unittest.mock.patch.object(worker, "Worker", lambda *_: object()):
            pool._start(pending, running, 3)
        self.assertEqual([task.machines for task in running.values()], [2, 1])
        self.assertEqual(len(pending), 1)
