"""The disk for the store. It is outside the test system, so it can fail like a real one."""

import datetime
import os
import pathlib
import re
import subprocess
import time

from runner import limits, places, process


# Each request has two lines, for example:
# 2026-12-29 12:02:07.104787 connection=1 Flush id=4569 ...
# 2026-12-29 12:02:07.220837 connection=1 ...Flush id=4569 return=0
_REQUEST = re.compile(r"(\S+ \S+) (connection=\d+) (\.\.\.)?\w+ (id=\d+)")


def busy_s(lines, begin_s, end_s):
    """Seconds between two times of day in which at least one of the logged requests was open."""
    waiting, since_s, total_s = set(), begin_s, 0
    for line in lines:
        match = _REQUEST.match(line)
        if match is None:
            continue
        time_s = datetime.datetime.fromisoformat(match[1] + "+00:00").timestamp()
        time_s = min(max(time_s, since_s), end_s)
        total_s += time_s - since_s if waiting else 0
        since_s = time_s
        if match[3]:
            waiting.discard((match[2], match[4]))
        else:
            waiting.add((match[2], match[4]))
    return total_s + (end_s - since_s if waiting else 0)


class StoreDisk:
    """A disk that the program nbdkit provides to the emulator through a socket.

    test system -> pause -> error -> cache -> log -> file

    The cache keeps what has been written until the system flushes it. If nbdkit is killed, the
    rest is lost, as in the memory of a real disk without power. The log shows how long the disk of
    this computer needs for the file.
    """

    SOCKET = "store-disk"
    _PAUSE_SOCKET = "store-pause"
    _ERRORS_FILE = "store-errors"
    _DISK_FILE = "store.img"
    _REQUESTS_FILE = "store-requests.log"

    def __init__(self, folder: pathlib.Path):
        self.folder = folder
        self._process = None
        with open(folder / self._DISK_FILE, "xb") as file:
            file.truncate(limits.STORE_DISK_MIB * 1024 * 1024)

    def start(self):
        assert self._process is None
        for name in (self.SOCKET, self._PAUSE_SOCKET, self._ERRORS_FILE):
            (self.folder / name).unlink(missing_ok=True)
        # The path of a socket has at most 107 characters. nbdkit makes relative paths absolute, so
        # its working directory is named in a way that is always short.
        words = [places.program("nbdkit"), "--foreground", "--exit-with-parent"]
        words += ["--unix", f"/proc/self/cwd/{self.SOCKET}"]
        words += ["--filter=pause", "--filter=error", "--filter=cache", "--filter=log"]
        words += ["file", self._DISK_FILE, f"pause-control=/proc/self/cwd/{self._PAUSE_SOCKET}"]
        words += [f"logfile={self.folder / self._REQUESTS_FILE}", "logappend=true"]
        words += ["error=EIO", f"error-file={self.folder / self._ERRORS_FILE}", "cache=writeback"]
        words += [f"error-{kind}-rate=100%" for kind in ("pwrite", "zero", "trim")]
        with open(self.folder / "nbdkit.log", "ab") as log:
            self._process = subprocess.Popen(
                words,
                cwd=self.folder,
                env={**os.environ, "TMPDIR": str(self.folder)},
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=log,
            )
        end = time.monotonic() + limits.CONTROL_S_MAX
        while not (self.folder / self.SOCKET).exists():
            if self._process.poll() is not None or time.monotonic() > end:
                text = (self.folder / "nbdkit.log").read_text(errors="replace")
                raise RuntimeError(f"the store disk does not start: {text.strip()}")
            time.sleep(0.01)

    def pause(self):
        """From now on, the disk does not answer. Returns once it has finished what it had begun."""
        self._control(b"p")

    def resume(self):
        self._control(b"r")

    def _control(self, letter):
        with process.connect(self.folder, self._PAUSE_SOCKET, limits.CONTROL_S_MAX) as control:
            control.sendall(letter)
            answer = control.recv(1)
        if answer != letter.upper():
            raise RuntimeError(f"the store disk answers {answer!r} to {letter!r}")

    def saving_s(self, begin_s, end_s):
        """How long this computer was busy with the file of the disk between two times of day."""
        with open(self.folder / self._REQUESTS_FILE, encoding="ascii", errors="replace") as lines:
            return busy_s(lines, begin_s, end_s)

    def set_errors(self, are_on):
        """While they are on, every write fails. Reading still works."""
        path = self.folder / self._ERRORS_FILE
        if are_on:
            path.touch()
        else:
            path.unlink()

    def kill(self):
        """What the test system has not flushed is lost."""
        process.kill(self._process)
        self._process = None

    def end(self):
        if self._process is not None:
            self.kill()
