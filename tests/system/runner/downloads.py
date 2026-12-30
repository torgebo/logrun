"""Downloads images and packages with a progress bar, and adds them to the Nix store."""

import collections
import dataclasses
import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import time

from runner import limits, places, process

_BAR_WIDTH = 30
_DISPLAY_PAUSE_S = 0.5
# The speed is the average of so many displays, which hides short pauses of the connection.
_SPEEDS_MAX = 20
# Here, Nix keeps a link to each link that protects something from its cleaning.
_REGISTERED = pathlib.Path("/nix/var/nix/gcroots/auto")


class DownloadError(Exception):
    """A file could not be downloaded, or it is not the expected one."""


@dataclasses.dataclass(frozen=True)
class Item:
    """What gets one bar: an image, or all packages of a system."""

    name: str
    files: tuple  # Each with address, size_bytes, checksum_type, checksum and file_name.

    @property
    def size_bytes(self):
        return sum(file.size_bytes for file in self.files)


def _registered():
    """The links that Nix knows. Another program can add or delete some in the meantime."""
    for link in _REGISTERED.glob("*"):
        try:
            yield os.readlink(link)
        except OSError:
            continue


class NixStore:
    """Keeps downloads, so that they are there after `target/` has been deleted."""

    def __init__(self, roots=places.ROOTS):
        self._roots = roots

    def _nix(self, *words):
        done = subprocess.run(["nix-store", *words], capture_output=True, text=True)
        if done.returncode != 0:
            raise DownloadError(f"nix-store {words[0]}: {done.stderr.strip()}")
        return done.stdout.strip()

    def find(self, file):
        """The path of a file in the store, or None. Also protects it from Nix's cleaning."""
        words = ("--print-fixed-path", file.checksum_type, file.checksum, file.file_name)
        path = pathlib.Path(self._nix(*words))
        if not path.exists():
            return None
        root = self._roots / path.name[33:]  # Without the checksum at the start of the name.
        if not root.is_symlink() or os.readlink(root) != str(path):
            self._roots.mkdir(parents=True, exist_ok=True)
            self._nix("--realise", str(path), "--add-root", str(root))
        return path

    def protect_again(self):
        """Nix knows the links by their full path. After the project folder has got a new name, it
        would delete everything that they protect."""
        registered = set(_registered())
        for root in sorted(self._roots.glob("*")):
            if str(root) not in registered and root.is_symlink() and root.exists():
                self._nix("--realise", os.readlink(root), "--add-root", str(root))

    def add(self, file, path):
        self._nix("--add-fixed", file.checksum_type, str(path))
        found = self.find(file)
        if found is None:
            raise DownloadError(f"Nix did not keep {file.file_name}")
        return found


def build_nixos(attribute, ending="", roots=places.ROOTS):
    """What Nix makes from `nixos.nix`: an image, or a configuration with all programs. Nix shows
    its own progress."""
    sources = [places.SYSTEM_TESTS / name for name in ("nixpkgs.nix", "default.nix", "nixos.nix")]
    text = "\0".join(path.read_text() for path in sources)
    key = hashlib.sha256(text.encode()).hexdigest()[:16]
    link = roots / f"{attribute}-{key}{ending}"
    if not link.exists():
        roots.mkdir(parents=True, exist_ok=True)
        words = ["nix-build", str(sources[1]), "-A", attribute, "--out-link", str(link)]
        done = subprocess.run([*words, "--log-format", "bar"], stdout=subprocess.DEVNULL)
        if done.returncode != 0:
            raise DownloadError(f"{attribute} could not be built. Nix has shown the reason.")
        for old in set(roots.glob(f"{attribute}-*")) - {link}:
            old.unlink()
    return link.resolve()


def closure(path):
    """A path of the Nix store and everything that it needs."""
    words = ["nix-store", "--query", "--requisites", str(path)]
    done = subprocess.run(words, capture_output=True, text=True, check=True)
    return tuple(pathlib.Path(line) for line in done.stdout.split())


class Display:
    """One bar for each item at a terminal, and otherwise a line for each 10 %."""

    def __init__(self, output=None):
        self._output = output or sys.stdout
        self._is_terminal = self._output.isatty()
        self._speeds = collections.deque(maxlen=_SPEEDS_MAX)
        self._tenth_shown = -1

    def start(self):
        self._speeds.clear()
        self._tenth_shown = -1

    def show(self, name, done_bytes, total_bytes, now_s):
        self._speeds.append((now_s, done_bytes))
        percent = done_bytes * 100 // total_bytes
        if self._is_terminal:
            end = "\n" if done_bytes == total_bytes else ""
            line = self.line(name, done_bytes, total_bytes)
            self._output.write(f"\r{line}\x1b[K{end}")
        elif percent // 10 > self._tenth_shown:
            self._tenth_shown = percent // 10
            self._output.write(self.line(name, done_bytes, total_bytes) + "\n")
        self._output.flush()

    def line(self, name, done_bytes, total_bytes):
        percent = done_bytes * 100 // total_bytes
        bar = "#" * (percent * _BAR_WIDTH // 100)
        done_mb, total_mb = done_bytes // 1_000_000, total_bytes // 1_000_000
        text = f"{name:<18} [{bar:<{_BAR_WIDTH}}] {percent:3} %  {done_mb:5} of {total_mb} MB"
        first_s, first_bytes = self._speeds[0]
        last_s, last_bytes = self._speeds[-1]
        if last_s <= first_s or done_bytes == total_bytes:
            return text
        speed = (last_bytes - first_bytes) / (last_s - first_s)
        text += f"  {speed / 1_000_000:5.1f} MB/s"
        if speed <= 0:
            return text + "   waiting"
        left_min = int((total_bytes - done_bytes) / speed / 60)
        return text + (f"   {left_min} min left" if left_min else "   less than 1 min left")


class Downloader:
    def __init__(self, store, folder=places.DOWNLOADS, display=None):
        self._store, self._folder = store, folder
        self._display = display or Display()

    def missing(self, items):
        """The items of which at least one file is not in the store."""
        return [item for item in items if None in [self._store.find(file) for file in item.files]]

    def fetch(self, item, is_shown=True):
        """Downloads what is missing and returns the paths of all files of an item."""
        self._display.start()
        done_bytes, paths = 0, []
        for file in item.files:
            path = self._store.find(file)
            if path is None:
                self.receive(file, lambda size, start=done_bytes: self._show(item, start + size))
                path = self._store.add(file, self._folder / file.file_name)
                (self._folder / file.file_name).unlink(missing_ok=True)
            paths.append(path)
            done_bytes += file.size_bytes
            if is_shown:
                self._show(item, done_bytes)
        return paths

    def _show(self, item, size_bytes):
        self._display.show(item.name, size_bytes, item.size_bytes, time.monotonic())

    def receive(self, file, show):
        """Downloads a file into the folder and compares its checksum, if it has one. `show` gets
        the number of bytes that are there."""
        self._folder.mkdir(parents=True, exist_ok=True)
        path = self._folder / file.file_name
        reason, attempts, size = "nothing was received", 0, self._size(path)
        while size < file.size_bytes and attempts < limits.DOWNLOAD_ATTEMPTS_MAX:
            reason = self._attempt(file, show) or reason
            has_progress = self._size(path) - size >= limits.DOWNLOAD_PROGRESS_BYTES_MIN
            attempts = 0 if has_progress else attempts + 1
            size = self._size(path)
        if self._size(path) < file.size_bytes:
            raise DownloadError(
                f"{file.address} could not be downloaded: {reason}. "
                "Start the command again to continue where it stopped."
            )
        with open(path, "rb") as content:
            checksum = hashlib.file_digest(content, file.checksum_type).hexdigest()
        if file.checksum and checksum != file.checksum:
            path.unlink()
            raise DownloadError(f"{file.address} has the wrong checksum and was deleted")
        return checksum

    def _size(self, path):
        return path.stat().st_size if path.exists() else 0

    def _attempt(self, file, show):
        """Continues where the last attempt stopped. Returns the reason if it fails."""
        path = self._folder / file.file_name
        words = [places.program("curl"), "--fail", "--location", "--silent", "--show-error"]
        words += ["--continue-at", "-", "--output", str(path)]
        words += ["--speed-limit", str(limits.DOWNLOAD_STALL_BYTES_PER_S)]
        words += ["--speed-time", str(limits.DOWNLOAD_STALL_S_MAX)]
        words += ["--connect-timeout", str(limits.DOWNLOAD_STALL_S_MAX)]
        words += ["--cacert", str(places.PROGRAMS / "etc/ssl/certs/ca-bundle.crt"), file.address]
        curl = subprocess.Popen(words, stderr=subprocess.PIPE, text=True)
        try:
            while curl.poll() is None:
                show(min(self._size(path), file.size_bytes))
                try:
                    curl.wait(_DISPLAY_PAUSE_S)
                except subprocess.TimeoutExpired:
                    pass
            message = curl.stderr.read().strip()
        finally:
            process.kill(curl)
            curl.stderr.close()
        time.sleep(limits.DOWNLOAD_PAUSE_S if message else 0)
        return message


def describe(missing, total, kind):
    """The line before the first bar."""
    size_gb = sum(item.size_bytes for item in missing) / 1e9
    return f"{len(missing)} of {total} {kind} are missing, {size_gb:.1f} GB"


def check_nix():
    if shutil.which("nix-store") is None:
        raise FileNotFoundError("nix-store was not found. Start the tests with tests/system/run")
