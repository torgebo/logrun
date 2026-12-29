import time

from runner import limits, remote
from self_tests import RunnerTest


class RemoteTest(RunnerTest):
    def remote(self, *words):
        """A connection that runs the command on this computer, or whatever else is given."""
        self.log = self.folder / "commands.log"
        words = words or ("/bin/sh", "-c")
        return remote.Remote(lambda user: list(words), remote.Log(self.log))

    def test_status_and_both_streams_arrive(self):
        """Goal: nothing is changed on the way. Method: input with all bytes to both streams."""
        data = bytes(range(256)) * 1_000
        answer = self.remote().run("cat | tee /dev/stderr; exit 7", data=data)
        self.assertEqual((answer.status, answer.stdout, answer.stderr), (7, data, data))

    def test_a_failed_connection_is_not_a_status(self):
        """Goal: two failed connections are never taken for the same result. Method: the command
        and the connection both return 255."""
        self.assertEqual(self.remote().run("exit 255").status, 255)
        broken = self.remote("/bin/sh", "-c", "echo refused >&2; exit 255")
        with self.assertRaisesRegex(remote.ConnectionFailed, "refused"):
            broken.run("exit 255")
        self.assertIn("no connection", self.log.read_text())

    def test_text_after_the_status_is_no_problem(self):
        """Goal: a system that shuts down does not break the runner. Method: write after the status
        what `ssh` writes then, and what a process in the background could write."""
        late = r"late\nConnection to 127.0.0.1 closed by remote host.\r\n"
        answer = self.remote().run(f"echo early >&2; (sleep 0.2; printf '{late}' >&2) &")
        self.assertEqual((answer.status, answer.stderr), (0, b"early\nlate\n"))

    def test_commands_end_at_their_time_limit(self):
        """Goal: no command can stop the tests (principle II). Method: one that sleeps longer."""
        start = time.monotonic()
        with self.assertRaisesRegex(remote.CommandTimeout, "sleep 30"):
            self.remote().run("exec sleep 30", limit_s=0.3)
        self.assertLess(time.monotonic() - start, 5)

    def test_the_connection_has_its_own_time_limit(self):
        """Goal: commands in a slow system get more time without a word in each scenario. Method:
        a connection with a short limit, and all ways to run a command."""
        slow = remote.Remote(lambda user: ["/bin/sh", "-c"],
                             remote.Log(self.folder / "commands.log"), 0.3)
        for run in (slow.run, slow.check, lambda command: slow.start(command).wait(),
                    lambda command: slow.start(command).wait_for_output()):
            with self.assertRaisesRegex(remote.CommandTimeout, "after 0.3 s"):
                run("exec sleep 30")

    def test_the_start_of_the_output_is_noticed(self):
        """Goal: a scenario can act while a command runs, however long the connection takes.
        Method: output after 0.4 seconds, and a command that ends without any."""
        running = self.remote().start("sleep 0.4; echo a; sleep 30")
        running.wait_for_output()
        self.assertGreater(running.elapsed_s(), 0.39)
        self.assertTrue(running.is_running())
        self.assertEqual(running.output(), b"a\n")
        running.kill()
        self.remote().start("exit 3").wait_for_output()  # Returns, because nothing can follow.

    def test_a_scenario_can_wait_for_an_end_that_may_not_come(self):
        """Goal: a scenario can act if a command takes too long, without ending it. Method: one that
        ends in time, and one that does not."""
        self.assertTrue(self.remote().start("exit 3").has_ended_by(5))
        running = self.remote().start("sleep 1; exit 3")
        self.assertFalse(running.has_ended_by(0.3))
        self.assertLess(running.elapsed_s(), 0.9)
        self.assertEqual(running.wait().status, 3)

    def test_times_do_not_depend_on_the_scenario(self):
        """Goal: a slow action of the scenario does not make the tool look slow. Method: output at
        0.2 and 0.4 seconds, while the scenario does nothing for one second."""
        running = self.remote().start("sleep 0.2; echo a; sleep 0.2; echo b")
        running.sleep_until(1)
        watched = running.wait()
        self.assertEqual([size for _, size in watched.stdout_arrivals], [2, 4])
        self.assertAlmostEqual(watched.stdout_arrivals[0][0], 0.2, delta=0.15)
        self.assertAlmostEqual(watched.end_s, 0.4, delta=0.25)

    def test_a_command_that_has_to_succeed_reports_why_not(self):
        """Goal: a failed preparation is noticed. Method: a command that fails with a message."""
        with self.assertRaisesRegex(RuntimeError, "no space"):
            self.remote().check("echo no space >&2; false")
        self.assertEqual(self.remote().check("echo ' ok '"), "ok")

    def test_long_output_is_cut_in_the_log_only(self):
        """Goal: the log keeps within its limit (principle II). Method: sizes around the limit, and
        a command with more output than the log may take."""
        self.assertEqual(remote.shorten(b"abcd", 4), b"abcd")
        self.assertRegex(remote.shorten(b"abcde", 4), b"^ab\n\\[... 1 bytes left out ...\\]\nde$")
        size = limits.RECORDED_BYTES_MAX + 1
        answer = self.remote().run(f"head -c {size} /dev/zero")
        self.assertEqual(len(answer.stdout), size)
        self.assertLess(self.log.stat().st_size, limits.RECORDED_BYTES_MAX)
        self.assertIn(b"bytes left out", self.log.read_bytes())
