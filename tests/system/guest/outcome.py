"""Runs a command in a test system and says how it ended: `exited` or `killed` by a signal.

A shell reports both in the same way, so 143 could mean either. The answer is the last line on
stderr. Works with Python 3.6 and newer.
"""

import os
import subprocess
import sys

words = sys.argv[1:]
try:
    status = subprocess.Popen(words, close_fds=False).wait()
except OSError:
    # The shell decides what the result and the message are if a command cannot be started.
    script = 'exec "$@"'
    status = subprocess.Popen(["/bin/sh", "-c", script, "sh"] + words, close_fds=False).wait()
kind = "killed" if status < 0 else "exited"
os.write(2, ("\noutcome %s %d" % (kind, abs(status))).encode())
