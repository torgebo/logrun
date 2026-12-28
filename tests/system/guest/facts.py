"""Runs in a test system and prints what it is, as JSON. Works with Python 3.6 and newer."""

import glob
import json
import os
import socket

# The internet, its name service, and the developer's computer as the emulator would offer it.
ADDRESSES = (("1.1.1.1", 443), ("9.9.9.9", 53), ("10.0.2.2", 22), ("10.0.2.3", 53))
CONNECTION_S_MAX = 1


def service_manager():
    with open("/proc/1/comm") as file:
        if file.read().strip() == "systemd":
            return "systemd"
    return "openrc" if os.path.exists("/sbin/openrc") else "unknown"


def file_system():
    with open("/proc/mounts") as file:
        types = [line.split()[2] for line in file if line.split()[1] == "/"]
    return types[-1]


def reachable():
    found = []
    for address, port in ADDRESSES:
        try:
            socket.create_connection((address, port), CONNECTION_S_MAX).close()
            found.append("%s:%d" % (address, port))
        except OSError:
            pass
    return found


def release():
    with open("/etc/os-release") as file:
        lines = dict(line.rstrip().split("=", 1) for line in file if "=" in line)
    return lines["PRETTY_NAME"].strip("\"'")


print(json.dumps({
    "service_manager": service_manager(),
    "file_system": file_system(),
    "c_library": "musl" if glob.glob("/lib/ld-musl-*") else "glibc",
    "kernel": os.uname().release,
    "architecture": os.uname().machine,
    "release": release(),
    "reachable": reachable(),
}))
