import os
import socket
import threading
import time

from runner import console, limits
from self_tests import RunnerTest


OF_THE_SHELL = b"\x1b]3008;start=1;type=shell\x1b\\\x1b[1;32m[\x1b]0;a title\x07me@here]$\x1b[0m "


class ConsoleTest(RunnerTest):
    def setUp(self):
        super().setUp()
        self.console = console.Console(self.folder)
        self.console.next_start()
        self.addCleanup(self.console.close)

    def answer(self, *pieces):
        """Plays the part of the emulator: sends the pieces after the first input."""
        server = socket.socket(socket.AF_UNIX)
        directory = os.open(self.folder, os.O_PATH)
        server.bind(f"/proc/self/fd/{directory}/{console.SYSTEM[0]}")
        os.close(directory)
        server.listen()

        def serve():
            connection, _ = server.accept()
            with server, connection:
                connection.recv(100)
                for piece in pieces:
                    connection.sendall(piece)
                    time.sleep(0.05)
                connection.recv(100)  # Returns when the console is closed.

        threading.Thread(target=serve, daemon=True).start()

    def test_text_is_found_across_pieces(self):
        """Goal: a login prompt is recognised. Method: it arrives in two pieces, with more text."""
        self.answer(b"noise log", b"in: rest")
        self.console.send(b"\n")
        self.assertEqual(self.console.wait_for(b"login:", 5), b"noise login:")
        self.assertEqual(self.console.wait_for(b"rest", 5), b" rest")

    def test_waiting_ends(self):
        """Goal: a silent system does not stop the tests. Method: wait for text that never comes."""
        self.answer(b"other text")
        self.console.send(b"\n")
        with self.assertRaisesRegex(TimeoutError, "other text"):
            self.console.wait_for(b"login:", 0.3)

    def test_each_start_has_its_own_messages(self):
        """Goal: a report shows the messages of the last start. Method: two starts, long text."""
        first = self.console.next_start()
        self.assertIn("console-2.log", first[1])
        self.assertEqual(self.console.last_lines(), "")
        lines = [f"line {n}" for n in range(limits.CONSOLE_LINES_SHOWN_MAX + 1)]
        (self.folder / "console-2.log").write_text("\n".join(lines))
        self.assertEqual(self.console.last_lines().splitlines(), lines[1:])

    def test_messages_to_the_terminal_are_removed(self):
        """Goal: a prompt can be recognised. Method: one with a title, as Fedora and NixOS show."""
        self.assertEqual(console.readable(OF_THE_SHELL), "[me@here]$ ")

    def test_reports_are_readable(self):
        """Goal: the messages of a system do not disturb the developer's terminal. Method: a boot
        menu and a progress display, as Alpine and Ubuntu draw them."""
        self.console.next_start()
        menu = "\x1b[2J\x1b[23;16H\x1b[0;37;40mboots in \x1b[1m8\x1b[0m\r"
        progress = "\x1b)0\x1b(B\x0ewait\r\n\r\n"
        self.console._log().write_text(menu + progress + "x" * 1_000)
        lines = self.console.last_lines().splitlines()
        self.assertEqual(lines, ["boots in 8", "wait", "x" * limits.CONSOLE_COLUMNS_SHOWN_MAX])
