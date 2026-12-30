import hashlib
import http.server
import io
import os
import shutil
import threading
import unittest.mock

from runner import downloads, limits, systems
from self_tests import RunnerTest

CONTENT = os.urandom(300_000)


class Handler(http.server.BaseHTTPRequestHandler):
    """Sends at most `sent_max` bytes for each request, like a connection that breaks off."""

    sent_max = len(CONTENT)
    starts: list = []

    def do_GET(self):
        requested = self.headers.get("Range")
        start = int(requested.removeprefix("bytes=").rstrip("-")) if requested else 0
        self.starts.append(start)
        self.send_response(206 if requested else 200)
        self.send_header("Content-Length", str(len(CONTENT) - start))
        if requested:
            end = len(CONTENT) - 1
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(CONTENT)}")
        self.end_headers()
        self.wfile.write(CONTENT[start : start + self.sent_max])
        self.close_connection = True

    def log_message(self, *_):
        pass


class FolderStore:
    """Stands in for the Nix store."""

    def __init__(self, folder):
        self._folder = folder
        folder.mkdir()

    def find(self, file):
        path = self._folder / file.file_name
        return path if path.exists() else None

    def add(self, file, path):
        shutil.copyfile(path, self._folder / file.file_name)
        return self.find(file)


class DownloadsTest(RunnerTest):
    def setUp(self):
        super().setUp()
        self.handler = type("OneTestHandler", (Handler,), {"starts": []})
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), self.handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.address = f"http://127.0.0.1:{server.server_port}"
        self.output = io.StringIO()
        self.store = FolderStore(self.folder / "store")
        display = downloads.Display(self.output)
        self.downloader = downloads.Downloader(self.store, self.folder / "downloads", display)
        pause = unittest.mock.patch.object(limits, "DOWNLOAD_PAUSE_S", 0)
        pause.start()
        self.addCleanup(pause.stop)

    def file(self, name="a.qcow2", checksum=hashlib.sha256(CONTENT).hexdigest()):
        return systems.Image(f"{self.address}/{name}", len(CONTENT), "sha256", checksum)

    def test_downloads_stay_protected_in_a_folder_with_a_new_name(self):
        """Goal: Nix does not delete what was downloaded after the project folder was renamed.
        Method: one link that Nix knows, one that it knows by its old path, one without a target."""
        roots, known = self.folder / "after" / "roots", self.folder / "known"
        for folder in (roots, known):
            folder.mkdir(parents=True)
        for name in ("kept", "renamed"):
            (self.folder / name).touch()
            (roots / name).symlink_to(self.folder / name)
        (roots / "deleted").symlink_to(self.folder / "deleted")
        (known / "1").symlink_to(roots / "kept")
        (known / "2").symlink_to(self.folder / "before" / "roots" / "renamed")
        store = downloads.NixStore(roots)
        with unittest.mock.patch.object(downloads, "_REGISTERED", known), \
                unittest.mock.patch.object(store, "_nix") as nix:
            store.protect_again()
        target, root = str(self.folder / "renamed"), str(roots / "renamed")
        nix.assert_called_once_with("--realise", target, "--add-root", root)

    def test_an_interrupted_download_continues(self):
        """Goal: nothing is downloaded twice (FR-022). Method: the server breaks off twice."""
        self.handler.sent_max = 120_000
        item = downloads.Item("example", (self.file(),))
        self.assertEqual(self.downloader.missing([item]), [item])
        paths = self.downloader.fetch(item)
        self.assertEqual(paths[0].read_bytes(), CONTENT)
        self.assertEqual(self.handler.starts, [0, 120_000, 240_000])
        self.assertEqual(self.downloader.missing([item]), [])
        self.assertEqual(list((self.folder / "downloads").iterdir()), [])

    def test_downloading_ends_after_the_last_attempt(self):
        """Goal: a dead server does not stop the tests for ever. Method: it sends nothing. What was
        received before is kept."""
        self.handler.sent_max = 0
        (self.folder / "downloads").mkdir()
        (self.folder / "downloads" / "a.qcow2").write_bytes(CONTENT[:7])
        with self.assertRaisesRegex(downloads.DownloadError, "a.qcow2 could not be downloaded"):
            self.downloader.fetch(downloads.Item("example", (self.file(),)))
        self.assertEqual(self.handler.starts, [7] * limits.DOWNLOAD_ATTEMPTS_MAX)
        self.assertEqual((self.folder / "downloads" / "a.qcow2").stat().st_size, 7)

    def test_a_wrong_checksum_is_refused(self):
        """Goal: only the expected file is used (FR-004). Method: another checksum."""
        item = downloads.Item("example", (self.file(checksum="0" * 64),))
        with self.assertRaisesRegex(downloads.DownloadError, "a.qcow2 has the wrong checksum"):
            self.downloader.fetch(item)
        self.assertEqual(self.downloader.missing([item]), [item])
        self.assertFalse((self.folder / "downloads" / "a.qcow2").exists())

    def test_without_a_terminal_there_is_a_line_for_each_tenth(self):
        """Goal: a log file stays readable. Method: many small steps."""
        display = downloads.Display(self.output)
        for step in range(0, 1_001):
            display.show("example", step * 1_000_000, 1_000_000_000, step / 10)
        lines = self.output.getvalue().splitlines()
        self.assertEqual(len(lines), 11)
        self.assertIn("50 %    500 of 1000 MB   10.0 MB/s   less than 1 min left", lines[5])
        self.assertIn("[##############################] 100 %", lines[10])

    def test_at_a_terminal_there_is_one_bar(self):
        """Goal: the developer sees name, part, size and speed (FR-022). Method: a terminal that
        only keeps the text."""
        self.output.isatty = lambda: True
        display = downloads.Display(self.output)
        display.show("example", 0, 600_000_000, 0)
        display.show("example", 60_000_000, 600_000_000, 20)
        self.assertNotIn("\n", self.output.getvalue())
        last = self.output.getvalue().split("\r")[-1]
        self.assertRegex(last, r"^example +\[### +\] +10 % +60 of 600 MB +3.0 MB/s +3 min left")

    def test_several_files_share_one_bar(self):
        """Goal: many packages do not fill the screen. Method: two files in one item."""
        item = downloads.Item("example", (self.file("a.rpm"), self.file("b~1.rpm")))
        paths = self.downloader.fetch(item)
        self.assertEqual([path.name for path in paths], ["a.rpm", "b-1.rpm"])
        self.assertIn("100 %", self.output.getvalue().splitlines()[-1])
        text = downloads.describe([item], 3, "images")
        self.assertEqual(text, "1 of 3 images are missing, 0.0 GB")
