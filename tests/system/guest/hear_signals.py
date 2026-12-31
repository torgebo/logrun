"""Sends signals to a command, directly or through the tool, and reports which ones it receives.

    hear_signals.py each [TOOL]      All 62 signals, to the started program alone.
    hear_signals.py outside [TOOL]   Some of them, from outside a PID namespace whose first process
                                     is the started program. Needs the administrator.
    hear_signals.py ignored [TOOL]   INT and QUIT, which were ignored when the program started.

Prints a line of JSON: the signals that were sent, those that the command has received with the
process number of the sender, and the result of the program. Gives up after 30 seconds. The command
is this file again, with `hear`. C libraries hide the signals 32 to 34, so it asks the kernel
directly. Works with Python 3.6 and newer.
"""

import ctypes
import json
import os
import platform
import select
import signal
import struct
import subprocess
import sys
import time

SIG_BLOCK = 0
CLONE_NEWPID = 0x20000000
RT_SIGPROCMASK, RT_SIGTIMEDWAIT = {"x86_64": (14, 128), "aarch64": (135, 137)}[platform.machine()]
MASK_BYTES = 8
INFORMATION_BYTES = 128
SENDER_START = 16
# Less than the time that the runner gives to a command.
TIME_S_MAX = 30
# Sent last. The command ends after it.
MARKER = int(signal.SIGTERM)
EACH = [number for number in range(1, 65) if number not in (signal.SIGKILL, signal.SIGSTOP, MARKER)]
OUTSIDE = [signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGABRT, signal.SIGTSTP,
           signal.SIGWINCH, 33]
IGNORED = [signal.SIGINT, signal.SIGQUIT]

library = ctypes.CDLL(None, use_errno=True)


def call(name, result):
    if result < 0:
        sys.exit("%s: %s" % (name, os.strerror(ctypes.get_errno())))
    return result


def hear():
    """The command: prints number and sender of each signal, until the marker arrives."""
    everything = ctypes.c_uint64(2 ** 64 - 1)
    size = ctypes.c_size_t(MASK_BYTES)
    call("rt_sigprocmask", library.syscall(ctypes.c_long(RT_SIGPROCMASK), ctypes.c_int(SIG_BLOCK),
                                           ctypes.byref(everything), None, size))
    print("ready", flush=True)
    information = ctypes.create_string_buffer(INFORMATION_BYTES)
    limit = (ctypes.c_long * 2)(TIME_S_MAX, 0)
    number = 0
    while number != MARKER:
        number = call("rt_sigtimedwait", library.syscall(
            ctypes.c_long(RT_SIGTIMEDWAIT), ctypes.byref(everything), information,
            ctypes.byref(limit), size))
        print(number, struct.unpack_from("i", information, SENDER_START)[0], flush=True)


def lines(program, end):
    """What the program prints, line by line, until its output or the time is over."""
    text = b""
    while time.monotonic() < end:
        if not select.select([program.stdout], [], [], end - time.monotonic())[0]:
            return
        data = os.read(program.stdout.fileno(), 65536)
        if not data:
            return
        *complete, text = (text + data).split(b"\n")
        for line in complete:
            yield line.decode()


def send(numbers, prefix):
    end = time.monotonic() + TIME_S_MAX
    program = subprocess.Popen(prefix + [sys.executable, os.path.abspath(__file__), "hear"],
                               stdout=subprocess.PIPE)
    received = []
    waiting = [int(number) for number in numbers] + [MARKER]
    for line in lines(program, end):
        if line != "ready":
            received.append([int(word) for word in line.split()])
        # The next one follows when the last one has arrived, so that none can hide another one.
        if waiting:
            os.kill(program.pid, waiting.pop(0))
    if time.monotonic() >= end:
        program.kill()
    sent = [int(number) for number in numbers] + [MARKER]
    print(json.dumps({"sent": sent, "received": received, "result": program.wait()}))


def main():
    mode, prefix = sys.argv[1], sys.argv[2:]
    if mode == "hear":
        hear()
    elif mode == "each":
        send(EACH, prefix)
    elif mode == "outside":
        # Only processes that are started from now on are in the namespace.
        call("unshare", library.unshare(CLONE_NEWPID))
        send(OUTSIDE, prefix)
    elif mode == "ignored":
        for number in IGNORED:
            signal.signal(number, signal.SIG_IGN)
        send(IGNORED, prefix)
    else:
        sys.exit("unknown mode " + mode)


main()
