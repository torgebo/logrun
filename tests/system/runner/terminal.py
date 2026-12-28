"""Screens on which a scenario types keys and waits for text, like a person."""

import abc
import fcntl
import os
import re
import shlex
import struct
import subprocess
import termios
import threading
import time

from runner import console, limits, process

_READ_BYTES = 65_536


# The end of what a shell shows when it waits for a command: that of each supplier, for users and
# for the administrator. After Ctrl-C and Ctrl-Z, the kernel first sends the signal and then shows
# the key. If the system is busy just then, the prompt of the shell comes in between.
PROMPT = r"[$#%>] *(?:\^[CZ])? *$"


class ScreenTimeout(Exception):
    """The expected text did not appear."""


class Screen(abc.ABC):
    """Each expected text has to be different from everything before it, because a screen can show
    old text again."""

    limit_s = limits.SCREEN_S_MAX

    @abc.abstractmethod
    def text(self):
        """What the screen shows, or has shown so far, without colours and positions."""

    @abc.abstractmethod
    def type(self, keys):
        """Presses keys, for example `\\x03` for Ctrl-C."""

    @abc.abstractmethod
    def resize(self, columns, rows):
        pass

    def has_ended(self):
        return False

    def expect(self, pattern, limit_s=None):
        """Waits for a regular expression and returns the text that contains it."""
        end = time.monotonic() + (limit_s or self.limit_s)
        while True:
            is_over = self.has_ended()  # Before the text, so that nothing is missed.
            text = self.text()
            if re.search(pattern, text):
                return text
            if is_over or time.monotonic() > end:
                raise ScreenTimeout(f"`{pattern}` does not appear, but:\n{text[-1_500:]}")
            time.sleep(limits.POLL_PAUSE_S)

    def still_text(self):
        """Waits until the screen no longer changes, and returns what it shows."""
        end = time.monotonic() + self.limit_s
        text = self.text()
        while time.monotonic() < end:
            time.sleep(limits.STILL_PAUSE_S)
            before, text = text, self.text()
            if text == before:
                return text
        raise ScreenTimeout(f"the screen does not come to rest:\n{text[-1_500:]}")

    def step(self, keys, pattern):
        """Presses keys, waits for the reaction and returns the complete screen."""
        # Text that is there already would end the wait before the program has reacted.
        assert not re.search(pattern, self.text()), f"`{pattern}` is on the screen already"
        self.type(keys)
        self.expect(pattern)
        return self.still_text()

    def wait_for_prompt(self):
        """Waits until the shell reads commands. Some shells throw away what comes earlier."""
        self.expect(PROMPT)


class ProcessScreen(Screen):
    """The terminal of a program on this computer, for example `ssh -tt`."""

    def __init__(self, words, columns=80, rows=24):
        self._terminal, inner = os.openpty()
        self.resize(columns, rows)
        self._data = bytearray()
        self._process = subprocess.Popen(
            words, preexec_fn=lambda: os.login_tty(inner), pass_fds=(inner,))
        os.close(inner)
        self._reader = threading.Thread(target=self._read, daemon=True)
        self._reader.start()

    def _read(self):
        while True:
            try:
                chunk = os.read(self._terminal, _READ_BYTES)
            except OSError:
                return  # All programs in this terminal have ended.
            if not chunk:
                return
            self._data += chunk

    def text(self):
        return console.readable(bytes(self._data))

    def raw(self):
        return bytes(self._data)

    def type(self, keys):
        os.write(self._terminal, keys.encode())

    def resize(self, columns, rows):
        # The kernel tells the program about the change.
        fcntl.ioctl(self._terminal, termios.TIOCSWINSZ, struct.pack("4H", rows, columns, 0, 0))

    def has_ended(self):
        return not self._reader.is_alive()

    def wait(self, limit_s):
        """The status of the program."""
        status = self._process.wait(limit_s)
        self._reader.join(limits.END_S_MAX)
        return status

    def close(self):
        """Ends the program at once, without any goodbye."""
        process.kill(self._process)
        self._reader.join(limits.END_S_MAX)
        if self._terminal is not None:
            os.close(self._terminal)
            self._terminal = None


def login(machine, user, columns=80, rows=24):
    """An ordinary remote login."""
    screen = ProcessScreen(machine.login_words(user), columns, rows)
    screen.limit_s = machine.limit("SCREEN")
    return screen


class TmuxScreen(Screen):
    """A window of the terminal multiplexer in the test system, used through a remote login. It
    shows what a person would see, also for programs that use the whole screen."""

    _WORDS = "TERM=xterm tmux -f /dev/null -L tests"

    def __init__(self, machine, command, columns=80, rows=24, user="tester"):
        self._remote, self._user = machine.remote, user
        self.limit_s = machine.limit("SCREEN")
        # Without a status line, the window has the size of the whole screen.
        words = f"{self._WORDS} new-session {shlex.quote(command)} \\; set -g status off"
        self._client = ProcessScreen([*machine.login_words(user), words], columns, rows)
        self._wait_for_size(columns, rows)

    def _wait_for_size(self, columns, rows):
        end = time.monotonic() + self.limit_s
        words = f"{self._WORDS} display-message -p '#{{pane_width}}x#{{pane_height}}'"
        while (shown := self._remote.run(words, self._user).text.strip()) != f"{columns}x{rows}":
            if time.monotonic() > end:
                raise ScreenTimeout(f"the window is not {columns}x{rows}, but: {shown}\n"
                                    f"{self._client.text()}")
            time.sleep(limits.POLL_PAUSE_S)

    def text(self):
        self._client.text()  # Takes what the client has written, or it would wait for a reader.
        return self._remote.check(f"{self._WORDS} capture-pane -p", self._user)

    def type(self, keys):
        self._client.type(keys)

    def resize(self, columns, rows):
        self._client.resize(columns, rows)
        self._wait_for_size(columns, rows)

    def close(self):
        """The server goes on for a moment after it was told to end. A new window that reaches it
        then would fail with `server exited unexpectedly`, so its end is waited for."""
        pauses = round(self.limit_s / limits.POLL_PAUSE_S)
        self._remote.run(f"{self._WORDS} kill-server", self._user)
        self._client.close()
        self._remote.check(
            "i=0; while grep -qsx 'tmux: server' /proc/[0-9]*/comm; do "
            f"i=$((i+1)); [ $i -le {pauses} ] || exit 1; sleep {limits.POLL_PAUSE_S}; done",
            self._user)


class ConsoleScreen(Screen):
    """A console of the system, with its own login. Its size is only a setting in the system."""

    # Both sides at once. `stty` would change them one after the other.
    _RESIZE = ("import fcntl, struct, termios; fcntl.ioctl(open('/dev/hvc0'), termios.TIOCSWINSZ, "
               "struct.pack('4H', {rows}, {columns}, 0, 0))")

    def __init__(self, machine):
        self._console, self._remote = machine.login_console, machine.remote
        self._python = machine.python
        self.limit_s = machine.limit("SCREEN")
        self._remote.check(
            "modprobe virtio_console 2>/dev/null; if command -v systemctl >/dev/null; "
            "then systemctl start serial-getty@hvc0; "
            "else (getty -L 115200 hvc0 vt100 </dev/null >/dev/null 2>&1 &); fi")

    def text(self):
        return self._console.text()

    def type(self, keys):
        self._console.send(keys.encode())

    def resize(self, columns, rows):
        script = self._RESIZE.format(rows=rows, columns=columns)
        self._remote.check(f"{self._python} -c {shlex.quote(script)}")

    def log_in(self, user, password):
        """Every system shows `login:` and asks for a password. Return shows it once more."""
        self.expect(r"login: *$")
        self.type(f"{user}\n")
        self.expect(r"(?i)password: *$")
        self.type(f"{password}\n")
        self.wait_for_prompt()
