"""Ends a command by each signal, first directly and then through the tool given as argument.

Prints one line for each signal: number, result of the direct run, result of the other. A negative
result is the number of the signal that ended it. Works with Python 3.6 and newer.
"""

import resource
import signal
import subprocess
import sys

# These stop a command instead of ending it.
STOPPING = {signal.SIGSTOP, signal.SIGTSTP, signal.SIGTTIN, signal.SIGTTOU}
# Python ignores some signals, and the commands would inherit that.
for ignored in (signal.SIGPIPE, signal.SIGXFSZ):
    signal.signal(ignored, signal.SIG_DFL)
resource.setrlimit(resource.RLIMIT_CORE, (0, 0))

for number in range(1, 65):
    if number not in STOPPING:
        command = ["sh", "-c", "kill -%d $$; exit 9" % number]
        # With `close_fds=False`, Python starts a path and a mere name in different ways, and the C
        # library then ignores the signals 32 and 33 for one of them.
        results = [subprocess.call(words, close_fds=True) for words in
                   (command, [sys.argv[1]] + command)]
        print(number, *results)
