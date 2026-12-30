"""Starts a program with exactly the environment entries that it reads from stdin.

    unusual_environment.py usual|unlimited PROGRAM [ARGUMENT...]

Each entry ends with a zero byte. No shell and no standard library passes on entries without an
equals sign or repeated names, so this asks the system directly. Linux allows a quarter of the
stack for arguments and environment, at most 6 MiB. `unlimited` removes the limit for the stack.
Works with Python 3.6 and newer.
"""

import ctypes
import os
import resource
import sys

stack, program = sys.argv[1:3]
if stack == "unlimited":
    hard = resource.getrlimit(resource.RLIMIT_STACK)[1]
    if hard != resource.RLIM_INFINITY:
        sys.exit("large environments need a hard limit for the stack of 'unlimited'")
    resource.setrlimit(resource.RLIMIT_STACK, (hard, hard))
entries = sys.stdin.buffer.read().split(b"\0")
if entries.pop():
    sys.exit("the last entry does not end with a zero byte")
words = [os.fsencode(word) for word in sys.argv[2:]]
library = ctypes.CDLL(None, use_errno=True)
library.execve(os.fsencode(program), (ctypes.c_char_p * (len(words) + 1))(*words, None),
               (ctypes.c_char_p * (len(entries) + 1))(*entries, None))
sys.exit("execve: " + os.strerror(ctypes.get_errno()))
