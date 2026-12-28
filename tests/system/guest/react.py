"""Stands in for an interactive program in a test system: shows how it reacts to a terminal.

Each line contains the word from the first argument and a number, so old text on a screen is never
taken for new text. Works with Python 3.6 and newer.
"""

import fcntl
import os
import signal
import struct
import sys
import termios
import time

count = 0


def say(text):
    global count
    count += 1
    os.write(1, ("%s%d %s\n" % (sys.argv[1], count, text)).encode())


def report_size(*_):
    """`logrun` repeats the signal, because the first one can come before the new size (contract
    cli.md, "Fixed limits"). What counts for a program is each new size."""
    global shown_size
    if size() != shown_size:
        shown_size = size()
        say("size " + shown_size)


def size():
    rows, columns = struct.unpack("4H", fcntl.ioctl(1, termios.TIOCGWINSZ, bytes(8)))[:2]
    return "%dx%d" % (columns, rows)


def hidden_line():
    """Reads a line without showing it, as programs do that ask for a password."""
    before = termios.tcgetattr(0)
    silent = list(before)
    silent[3] &= ~termios.ECHO
    # The driver of virtual consoles has a fault: while the last line is still being shown,
    # `tcsetattr` sleeps until the next key, and here the next key waits for `password`.
    time.sleep(0.2)
    termios.tcsetattr(0, termios.TCSAFLUSH, silent)
    try:
        say("password")
        return os.read(0, 1000)
    finally:
        termios.tcsetattr(0, termios.TCSAFLUSH, before)


signal.signal(signal.SIGINT, lambda *_: say("interrupted"))
signal.signal(signal.SIGCONT, lambda *_: say("continued"))
signal.signal(signal.SIGWINCH, report_size)
shown_size = size()
say("ready %s %s" % (shown_size, " ".join(str(os.isatty(stream)) for stream in (0, 1, 2))))
while True:
    line = os.read(0, 1000).strip()
    if line == b"hidden":
        say("got %d characters" % len(hidden_line().strip()))
    elif line == b"end" or not line:
        say("end")
        sys.exit(5)
