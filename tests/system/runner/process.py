"""Small helpers for processes and sockets."""

import ctypes
import os
import signal
import socket
import subprocess

from runner import limits

_LIBC = ctypes.CDLL(None, use_errno=True)
_PR_SET_PDEATHSIG = 1


def end_with_parent():
    """Makes the kernel kill this process when the thread that started it ends.

    For `preexec_fn`. Without this, machines would stay behind if the runner itself is killed.
    """
    if _LIBC.prctl(_PR_SET_PDEATHSIG, signal.SIGKILL, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "prctl")


def kill(child: subprocess.Popen):
    """Ends a process at once and waits until it is gone."""
    if child.poll() is None:
        child.send_signal(signal.SIGKILL)
    child.wait(timeout=limits.END_S_MAX)


def connect(folder, name, limit_s):
    """Connects to a socket in a folder whose path may be longer than the 107 characters allowed."""
    directory = os.open(folder, os.O_PATH | os.O_DIRECTORY)
    connection = socket.socket(socket.AF_UNIX)
    try:
        connection.settimeout(limit_s)
        connection.connect(f"/proc/self/fd/{directory}/{name}")
    except BaseException:
        connection.close()
        raise
    finally:
        os.close(directory)
    return connection
