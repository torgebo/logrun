"""Commands in a test system, over SSH."""

import dataclasses
import re
import subprocess
import threading
import time

from runner import limits, process

_READ_BYTES = 65_536
# Each stream of a command in the log. The limit of the whole log is in `limits.py`.
_LOGGED_STREAM_BYTES_MAX = 256 * 1024


class ConnectionFailed(Exception):
    """The test system did not answer. This says nothing about the command."""


class CommandTimeout(Exception):
    """The command was still running at its time limit."""


@dataclasses.dataclass(frozen=True)
class Answer:
    """What a command returned."""

    status: int
    stdout: bytes
    stderr: bytes

    @property
    def text(self):
        return (self.stdout + self.stderr).decode(errors="replace").strip()


@dataclasses.dataclass(frozen=True)
class Watched(Answer):
    """The same, with times in seconds since the start of the command."""

    # For each stream: when data arrived, and how much there was in total by then.
    stdout_arrivals: tuple[tuple[float, int], ...]
    stderr_arrivals: tuple[tuple[float, int], ...]
    end_s: float


def shorten(data, size_max):
    """Leaves out the middle of long data and says so."""
    if len(data) <= size_max:
        return data
    half = size_max // 2
    note = f"\n[... {len(data) - 2 * half} bytes left out ...]\n"
    return data[:half] + note.encode() + data[-half:]


class Log:
    """The commands of a scenario with their output, for the report of a failure."""

    def __init__(self, path):
        self._path = path
        self._start = time.monotonic()
        self._size_bytes = 0
        self._lock = threading.Lock()

    def add(self, user, command, result, *streams):
        head = f"[{time.monotonic() - self._start:.1f} s] {user}: {command}\n-> {result}\n"
        entry = head.encode()
        for name, data in zip((b"stdout", b"stderr"), streams):
            if data:
                entry += name + b": " + shorten(data, _LOGGED_STREAM_BYTES_MAX) + b"\n"
        with self._lock:
            if self._size_bytes + len(entry) > limits.RECORDED_BYTES_MAX:
                entry = shorten(entry, len(head) + 1_024)
            self._size_bytes += len(entry)
            with open(self._path, "ab") as file:
                file.write(entry)


# What `ssh` itself reports when a system shuts down before the connection has ended.
_OF_SSH = re.compile(rb"^Connection to \S+ closed by remote host\.\r?\n", re.MULTILINE)


class Remote:
    def __init__(self, connection, log, limit_s=limits.COMMAND_S_MAX):
        """`connection` returns the words that start `ssh` for a user, without the command.
        `limit_s` applies to all commands without a limit of their own."""
        self._connection = connection
        self._log = log
        self.limit_s = limit_s

    def start(self, command, user="tester", data=None):
        return Running(self._connection(user), self._log, user, command, data, self.limit_s)

    def run(self, command, user="root", data=None, limit_s=None):
        """Runs a command to its end, with whatever status."""
        return self.start(command, user, data).wait(limit_s)

    def check(self, command, user="root", data=None, limit_s=None):
        """Runs a command that has to succeed, and returns its output."""
        answer = self.run(command, user, data, limit_s)
        if answer.status != 0:
            raise RuntimeError(f"status {answer.status} from: {command}\n{answer.text[-2_000:]}")
        return answer.stdout.decode(errors="replace").strip()


class Running:
    """A command in progress. Everything is measured in threads of its own, so what a scenario does
    in the meantime cannot delay the measurement."""

    def __init__(self, words, log, user, command, data, limit_s):
        self.user, self.command, self._log, self._limit_s = user, command, log, limit_s
        # `ssh` reports a failed connection as 255, which a command can also return. So the status
        # comes separately, and if it is missing, the connection has failed.
        script = f"({command}\n); s=$?; printf '\\nstatus %s\\n' $s >&2"
        self._start = time.monotonic()
        self._process = subprocess.Popen(
            [*words, script],
            stdin=subprocess.DEVNULL if data is None else subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        self._data = {"stdout": bytearray(), "stderr": bytearray()}
        self._arrivals = {"stdout": [], "stderr": []}
        self._end_s = None
        self._threads = [threading.Thread(target=self._read, args=(n,)) for n in self._data]
        self._threads.append(threading.Thread(target=self._wait))
        if data is not None:
            self._threads.append(threading.Thread(target=self._write, args=(data,)))
        for thread in self._threads:
            thread.daemon = True
            thread.start()

    def elapsed_s(self):
        return time.monotonic() - self._start

    def sleep_until(self, elapsed_s):
        """Waits for a moment that spec 001 or a scenario defines as a time."""
        time.sleep(max(0, elapsed_s - self.elapsed_s()))

    def wait_for_output(self):
        """Waits until the command prints something or ends. Until then, nobody knows whether the
        connection is ready, which takes many seconds in an emulated system."""
        while not self._data["stdout"] and self.is_running():
            if self.elapsed_s() > self._limit_s:
                self.kill()
                raise CommandTimeout(f"no output after {self._limit_s} s: {self.command}")
            time.sleep(limits.POLL_PAUSE_S)

    def is_running(self):
        return self._process.poll() is None

    def has_ended_by(self, elapsed_s):
        """Waits for the end, but at most until this moment."""
        while self._end_s is None and self.elapsed_s() < elapsed_s:
            time.sleep(limits.POLL_PAUSE_S)
        return self._end_s is not None

    def output(self):
        """What has arrived on stdout so far."""
        return bytes(self._data["stdout"])

    def _read(self, name):
        stream, data, arrivals = getattr(self._process, name), self._data[name], []
        self._arrivals[name] = arrivals
        while chunk := stream.read1(_READ_BYTES):
            data += chunk
            arrivals.append((self.elapsed_s(), len(data)))
        stream.close()

    def _write(self, data):
        try:
            with self._process.stdin as stdin:
                stdin.write(data)
        except BrokenPipeError:
            pass  # The command does not have to read everything.

    def _wait(self):
        self._process.wait()
        self._end_s = self.elapsed_s()

    def kill(self):
        """Cuts the connection."""
        process.kill(self._process)

    def wait(self, limit_s=None):
        limit_s = limit_s or self._limit_s
        end = time.monotonic() + limit_s
        for thread in self._threads:
            thread.join(max(0, end - time.monotonic()))
        is_late = any(thread.is_alive() for thread in self._threads)
        if is_late:
            self.kill()
        stdout, stderr = bytes(self._data["stdout"]), bytes(self._data["stderr"])
        if is_late:
            self._log.add(self.user, self.command, "time limit", stdout, stderr)
            raise CommandTimeout(f"still running after {limit_s} s: {self.command}")
        stderr, mark, status = stderr.rpartition(b"\nstatus ")
        if not mark:
            self._log.add(self.user, self.command, "no connection", stdout, status)
            reason = status.decode(errors="replace").strip()[-300:]
            raise ConnectionFailed(f"no answer for {self.user}: {reason or self.command}")
        # Background processes of the command, and `ssh` itself, can write after the status.
        status, _, later = status.partition(b"\n")
        stderr += _OF_SSH.sub(b"", later)
        self._log.add(self.user, self.command, f"status {int(status)}", stdout, stderr)
        times = tuple(tuple(self._arrivals[name]) for name in ("stdout", "stderr"))
        return Watched(int(status), stdout, stderr, *times, self._end_s)
