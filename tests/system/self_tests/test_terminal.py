import re
import shlex
import subprocess

from runner import limits, terminal
from self_tests import RunnerTest


class ProcessScreenTest(RunnerTest):
    def screen(self, *words, columns=80, rows=24):
        screen = terminal.ProcessScreen(words, columns, rows)
        self.addCleanup(screen.close)
        return screen

    def test_keys_and_size(self):
        """Goal: scenarios can use a program like a person does. Method: a local shell that shows
        its size before and after a change, and that Ctrl-C ends a command."""
        screen = self.screen("sh", "-i")
        screen.type("echo size-$(stty size | tr ' ' x)\n")
        screen.expect(r"size-24x80\b")
        screen.resize(100, 30)
        screen.type("echo size-$(stty size | tr ' ' x)\n")
        screen.expect(r"size-30x100\b")
        # One program, so that Ctrl-C never comes while the shell is just starting `sleep`.
        screen.type("sh -c 'echo begin-$((40 + 2)); exec sleep 60'\n")
        screen.expect("begin-42")
        screen.type("\x03")
        screen.expect(r"\^C")
        screen.wait_for_prompt()
        screen.type("echo end-$((40 + 3))\n")
        screen.expect("end-43", limit_s=10)

    def test_waiting_has_a_limit(self):
        """Goal: a scenario fails when a program does not react. Method: wait for text that never
        comes. The error shows what was there instead."""
        screen = self.screen("sh", "-c", "echo something else; sleep 60")
        screen.expect("something")
        with self.assertRaisesRegex(terminal.ScreenTimeout, "(?s)`never`.*something else"):
            screen.expect("never", limit_s=0.3)

    def test_a_slow_system_gets_more_time(self):
        """Goal: programs in an emulated system may take longer. Method: a login to a machine with
        a limit of its own, which stands in for the real one."""
        class Slow:
            def login_words(self, user):
                return ["sh", "-c", f"echo {user}; sleep 60"]

            def limit(self, name):
                return {"SCREEN": 0.3}[name]

        screen = terminal.login(Slow(), "tester", columns=200)
        self.addCleanup(screen.close)
        screen.expect("tester")
        with self.assertRaises(terminal.ScreenTimeout):
            screen.expect("never")
        self.assertEqual(self.screen("true").limit_s, limits.SCREEN_S_MAX)

    def test_nobody_types_before_the_shell_is_ready(self):
        """Goal: no key gets lost. Method: a shell that is ready after 0.5 seconds and throws away
        what was typed before, like that of BusyBox."""
        script = ("echo 'costs 5 $ or more'; sleep 0.5; python3 -c 'import termios; "
                  "termios.tcflush(0, termios.TCIFLUSH)'; PS1='here$ ' exec sh -i")
        screen = self.screen("sh", "-c", script)
        screen.wait_for_prompt()
        screen.type("echo word-$((40 + 2))\n")
        screen.expect("word-42", limit_s=10)

    def test_a_key_can_appear_after_the_prompt(self):
        """Goal: a shell is ready even if the system shows Ctrl-C or Ctrl-Z only after its prompt.
        It sends the signal first. Method: programs that print both, and one without a prompt."""
        for shown in ("$ ", "$ ^C", "# ^Z", "user@tested:~> ^C"):
            screen = self.screen("sh", "-c", f"printf %s {shlex.quote(shown)}; sleep 20")
            screen.wait_for_prompt()
        screen = self.screen("sh", "-c", "printf %s 'text ^C'; sleep 20")
        with self.assertRaises(terminal.ScreenTimeout):
            screen.expect(terminal.PROMPT, 0.5)

    def test_a_step_waits_for_the_program(self):
        """Goal: a screen is compared when the program is done, not in the middle of a pause.
        Method: a program that answers at once, then draws the rest after 0.1 seconds."""
        screen = self.screen("sh", "-c", "echo ready; read -r key; echo first; sleep 0.1; "
                             "echo rest; sleep 60")
        screen.expect("ready")
        self.assertRegex(screen.step("\n", "first"), "(?s)first.*rest")

    def test_a_step_needs_new_text(self):
        """Goal: a step does not end before the program has reacted. Method: expect text that is
        on the screen already. No key may be pressed then."""
        screen = self.screen("sh", "-c", "echo row 180; read -r key; echo pressed; sleep 60")
        screen.expect("row 180")
        with self.assertRaisesRegex(AssertionError, "row 180"):
            screen.step("\n", "row 180")
        with self.assertRaises(terminal.ScreenTimeout):
            screen.expect("pressed", limit_s=0.3)

    def test_the_end_is_noticed(self):
        """Goal: nobody waits for a program that has ended. Method: a command with status 5."""
        screen = self.screen("sh", "-c", "echo x; exit 5")
        self.assertEqual(screen.wait(10), 5)
        self.assertIn("x", screen.text())
        with self.assertRaises(terminal.ScreenTimeout):
            screen.expect("y", limit_s=60)  # Returns at once, because nothing can follow.

    def test_closing_cuts_the_connection(self):
        """Goal: a scenario can end a login without any goodbye. Method: look for the process."""
        screen = self.screen("sh", "-c", "echo pid-$$-; exec sleep 60")
        number = re.search(r"pid-(\d+)-", screen.expect(r"pid-\d+-")).group(1)
        screen.close()
        found = subprocess.run(["ps", "-p", number], capture_output=True)
        self.assertNotEqual(found.returncode, 0)
