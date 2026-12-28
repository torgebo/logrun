"""Sets a limit of disk space for a user, with the system call that quota programs use.

Many systems come without these programs. Arguments: device, number of the user, limit in KiB.
Works with Python 3.6 and newer.
"""

import ctypes
import os
import struct
import sys

SET_QUOTA_OF_USER = 0x800008 << 8  # QCMD(Q_SETQUOTA, USRQUOTA)
VALID_BLOCK_LIMITS = 1  # QIF_BLIMITS

device, user, limit_kib = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
# struct if_dqblk: hard and soft limit in KiB, six other values, and which of them are valid.
values = struct.pack("@8QI4x", limit_kib, limit_kib, 0, 0, 0, 0, 0, 0, VALID_BLOCK_LIMITS)
library = ctypes.CDLL(None, use_errno=True)
command = ctypes.c_int(SET_QUOTA_OF_USER)
if library.quotactl(command, device.encode(), user, ctypes.create_string_buffer(values)) != 0:
    sys.exit("quotactl: " + os.strerror(ctypes.get_errno()))
