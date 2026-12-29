import subprocess
import time

from runner import disk, places
from self_tests import RunnerTest

# How long a write is watched to see that it hangs.
HANG_S = 0.5
READ_ATTEMPTS_MAX = 50


class DiskTest(RunnerTest):
    def setUp(self):
        super().setUp()
        self.disk = disk.StoreDisk(self.folder)
        self.disk.start()
        self.addCleanup(self.disk.end)

    def client(self):
        """A program that reads and writes blocks, as the emulator does."""
        address = f"nbd+unix:///?socket={disk.StoreDisk.SOCKET}"
        client = subprocess.Popen(
            [places.program("qemu-io"), "-f", "raw", "-t", "writeback", address],
            cwd=self.folder,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
        )
        self.addCleanup(client.stdout.close)
        self.addCleanup(client.stdin.close)
        self.addCleanup(client.wait)
        self.addCleanup(client.kill)
        return client

    def ask(self, *commands):
        output, _ = self.client().communicate("".join(f"{line}\n" for line in commands), 20)
        return output

    def test_writes_hang_while_the_disk_is_paused(self):
        """Goal: C04 tests a disk that is really silent. Method: write, and see it end only after
        the disk goes on."""
        self.disk.pause()
        client = self.client()
        client.stdin.write("write -P 1 0 4k\n")
        client.stdin.close()
        with self.assertRaises(subprocess.TimeoutExpired):
            client.wait(HANG_S)
        self.disk.resume()
        self.assertEqual(client.wait(20), 0)
        self.assertIn("wrote 4096/4096", client.stdout.read())

    def test_writes_fail_while_errors_are_on(self):
        """Goal: C03 tests real write errors. Method: write before, during and after them."""
        self.assertIn("wrote 4096/4096", self.ask("write 0 4k"))
        self.disk.set_errors(True)
        self.assertIn("Input/output error", self.ask("write 0 4k"))
        self.assertIn("read 4096/4096", self.ask("read 0 4k"))
        self.disk.set_errors(False)
        self.assertIn("wrote 4096/4096", self.ask("write 0 4k"))

    def test_a_power_failure_loses_exactly_what_was_not_flushed(self):
        """Goal: C05 is as hard as a real power failure. Method: write one block with and one
        without a flush, kill the disk, start it again and read both."""
        self.assertIn("wrote 4096/4096", self.ask("write -P 1 0 4k", "flush"))
        client = self.client()
        client.stdin.write("write -P 2 4k 4k\n")
        client.stdin.flush()
        for _ in range(READ_ATTEMPTS_MAX):
            if self.has_pattern(2, "4k"):
                break
        self.assertTrue(self.has_pattern(2, "4k"), "the second block was never written")
        self.disk.kill()
        client.kill()
        self.disk.start()
        self.assertTrue(self.has_pattern(1, "0"), "the flushed block is lost")
        self.assertTrue(self.has_pattern(0, "4k"), "the other block is still there")

    def test_the_time_for_saving_is_known(self):
        """Goal: C04 leaves out the time that this computer needs for the file, and nothing else.
        Method: write and flush, then look at the time around it and at a time without requests."""
        begin_s = time.time()
        self.assertIn("wrote 1048576/1048576", self.ask("write 0 1M", "flush"))
        end_s = time.time()
        saving_s = self.disk.saving_s(begin_s, end_s)
        self.assertGreater(saving_s, 0)
        self.assertLess(saving_s, end_s - begin_s)
        self.assertEqual(self.disk.saving_s(end_s, end_s + 1), 0)

    def has_pattern(self, value, offset):
        """Reads without the right to write, because closing would otherwise flush."""
        command = f"open -r -o driver=raw nbd+unix:///?socket={disk.StoreDisk.SOCKET}"
        output = subprocess.run(
            [places.program("qemu-io")],
            cwd=self.folder,
            input=f"{command}\nread -P {value} {offset} 4k\n",
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertIn("read 4096/4096", output.stdout, output.stderr)
        return "Pattern verification failed" not in output.stdout


class BusyTimeTest(RunnerTest):
    LINES = (
        "2026-12-29 12:00:01.000000 connection=1 Connect export='' tls=0 size=0x40000000",
        "2026-12-29 12:00:02.000000 connection=1 Write id=1 offset=0x0 count=0x10000 fua=0 ...",
        "2026-12-29 12:00:03.000000 connection=1 Flush id=2 ...",
        "2026-12-29 12:00:04.000000 connection=1 ...Write id=1 return=0",
        "2026-12-29 12:00:06.000000 connection=1 ...Flush id=2 return=0",
        "2026-12-29 12:00:08.000000 connection=1 Flush id=3 ...",
    )
    NOON_S = 1_798_545_600

    def busy_s(self, begin_s, end_s):
        return disk.busy_s(self.LINES, self.NOON_S + begin_s, self.NOON_S + end_s)

    def test_requests_at_the_same_time_count_once(self):
        """Goal: the time for saving is never longer than the time that has passed. Method: two
        requests from second 2 to 4 and 3 to 6, and one that is still open."""
        self.assertAlmostEqual(self.busy_s(0, 7), 4)
        self.assertAlmostEqual(self.busy_s(0, 10), 6)

    def test_only_the_asked_time_counts(self):
        """Goal: requests before the disk was back are left out. Method: begin and end within
        requests, between them, and before all of them."""
        self.assertAlmostEqual(self.busy_s(5, 7), 1)
        self.assertAlmostEqual(self.busy_s(2.5, 3.5), 1)
        self.assertAlmostEqual(self.busy_s(6.5, 7.5), 0)
        self.assertAlmostEqual(self.busy_s(0, 1), 0)
