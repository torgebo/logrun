"""The serial console of a test system, with the messages of its start."""

import re
import time

from runner import limits, process

_READ_BYTES = 4_096

# Colours, positions and other sequences for terminals, and single control characters.
# Titles and other messages to the terminal, colours and positions, and single characters.
_CONTROL = re.compile(r"\x1b[\]P][^\x07\x1b]*(\x07|\x1b\\)|\x1b(\[[0-?]*[ -/]*[@-~]|[ -/]*[0-~])"
                      r"|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")


def readable(data):
    """The text without colours and positions, with one kind of line end."""
    return _CONTROL.sub("", data.decode(errors="replace")).replace("\r\n", "\n")


SYSTEM = ("console", ("-serial", "chardev:console"))
# Has a login, but no messages of the kernel. The emulated serial port sometimes doubles a character
# on a busy computer, and this one does not.
LOGIN = ("login", ("-device", "virtio-serial-pci", "-device", "virtconsole,chardev=login"))


class Console:
    """The emulator writes everything to a file for each start, and accepts one connection."""

    def __init__(self, folder, kind=SYSTEM):
        self.folder = folder
        self._name, self._device = kind
        self._starts = 0
        self._connection = None
        self._text = bytearray()

    def next_start(self):
        """The options of the emulator for one more start."""
        self.close()
        self._starts += 1
        (self.folder / self._name).unlink(missing_ok=True)
        device = f"socket,id={self._name},path={self._name},server=on,wait=off"
        return ["-chardev", f"{device},logfile={self._log().name}", *self._device]

    def _log(self):
        return self.folder / f"{self._name}-{self._starts}.log"

    def text(self):
        """Everything since the start of the system."""
        self._drain()
        return readable(self._log().read_bytes()) if self._log().exists() else ""

    def last_lines(self):
        """The end of the messages, for reports."""
        if not self._log().exists():
            return ""
        # Menus and progress displays draw over their own lines and would disturb the screen.
        text = _CONTROL.sub("", self._log().read_text(errors="replace"))
        lines = [line.strip() for line in re.split(r"[\r\n]+", text)]
        lines = [line for line in lines if line][-limits.CONSOLE_LINES_SHOWN_MAX :]
        return "\n".join(line[: limits.CONSOLE_COLUMNS_SHOWN_MAX] for line in lines)

    def send(self, data):
        if self._connection is None:
            self._connection = process.connect(self.folder, self._name, limits.CONTROL_S_MAX)
        self._connection.settimeout(limits.CONTROL_S_MAX)
        self._connection.sendall(data)

    def _drain(self):
        """Takes what the connection holds. If nobody reads it, the system cannot write any more."""
        if self._connection is None:
            return
        self._connection.setblocking(False)
        try:
            while chunk := self._connection.recv(_READ_BYTES):
                self._text += chunk
        except BlockingIOError:
            pass

    def wait_for(self, expected, limit_s):
        """Returns everything up to the expected bytes, and keeps the rest for the next call."""
        end = time.monotonic() + limit_s
        while (position := self._text.find(expected)) < 0:
            left_s = end - time.monotonic()
            if left_s <= 0:
                shown = bytes(self._text[-500:])
                raise TimeoutError(f"the console does not show {expected!r}, but {shown!r}")
            self._connection.settimeout(left_s)
            try:
                chunk = self._connection.recv(_READ_BYTES)
            except TimeoutError:
                continue
            if not chunk:
                raise ConnectionError("the console was closed")
            self._text += chunk
        found = bytes(self._text[: position + len(expected)])
        del self._text[: position + len(expected)]
        return found

    def close(self):
        if self._connection is not None:
            self._connection.close()
        self._connection = None
        self._text.clear()
