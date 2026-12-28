"""Blocks the signals 32 to 34 and starts a command, which inherits this.

C libraries reserve these signals and refuse to block them, so this asks the kernel directly.
Works with Python 3.6 and newer.
"""

import ctypes
import os
import platform
import sys

SIG_BLOCK = 0
RT_SIGPROCMASK = {"x86_64": 14, "aarch64": 135}[platform.machine()]
MASK_BYTES = 8

mask = ctypes.c_uint64(sum(1 << (number - 1) for number in (32, 33, 34)))
library = ctypes.CDLL(None, use_errno=True)
words = [ctypes.c_long(RT_SIGPROCMASK), ctypes.c_int(SIG_BLOCK), ctypes.byref(mask), None]
if library.syscall(*words, ctypes.c_size_t(MASK_BYTES)) != 0:
    sys.exit("rt_sigprocmask: " + os.strerror(ctypes.get_errno()))
os.execvp(sys.argv[1], sys.argv[1:])
