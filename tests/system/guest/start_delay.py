"""Measures in its working directory how much later commands start because of the lookup of Git
information, while the disk with this folder has stopped. It must be running before, because nothing
can be read there afterwards.

    start_delay.py FILE WORD...

As soon as FILE exists, it starts `cat a`, which should hang, and then runs the command ten times
without the lookup and ten times with it, in turns. It prints the milliseconds until each one has
written something, and its status. The last line is the state of `cat`, where `D` means that it
waits for a disk, and for how many milliseconds the computer has denied this system a processor."""

import os
import subprocess
import sys
import time

NOWHERE = subprocess.DEVNULL


def measure(settings):
    start_s = time.monotonic()
    child = subprocess.Popen(sys.argv[2:], stdout=subprocess.PIPE, env={**os.environ, **settings})
    child.stdout.read(1)
    duration_ms = 1000 * (time.monotonic() - start_s)
    child.stdout.read()
    return f"{duration_ms:.1f} {child.wait()}"


def denied_ms():
    with open("/proc/stat") as facts:
        return 1000 * int(facts.readline().split()[8]) // os.sysconf("SC_CLK_TCK")


while not os.path.exists(sys.argv[1]):
    time.sleep(0.05)
# Without the streams of the connection, which would otherwise stay open as long as it hangs.
other = subprocess.Popen(["cat", "a"], stdin=NOWHERE, stdout=NOWHERE, stderr=NOWHERE)
before_ms = denied_ms()
for _ in range(10):
    print(measure({"LOGRUN_GIT_WAIT_MS_MAX": "0"}), measure({}), flush=True)
denied = denied_ms() - before_ms
state = "ended"
if other.poll() is None:
    with open(f"/proc/{other.pid}/stat") as facts:
        state = facts.read().rpartition(") ")[2].split()[0]
print(state, denied, flush=True)
