"""Where the system tests find and put things. Nothing is written outside `TARGET`."""

import pathlib

SYSTEM_TESTS = pathlib.Path(__file__).resolve().parent.parent
PROJECT = SYSTEM_TESTS.parent.parent
GUEST = SYSTEM_TESTS / "guest"
SYSTEMS_FILE = SYSTEM_TESTS / "systems.json"
PACKAGES = SYSTEM_TESTS / "packages"

TARGET = PROJECT / "target" / "system-tests"
ROOTS = TARGET / "roots"
DOWNLOADS = TARGET / "downloads"
ACCOUNTS = TARGET / "accounts"
PREPARED = TARGET / "prepared"
RUNNING = TARGET / "running"
RESULTS = TARGET / "results"

# Links to the programs that Nix provides, created by `tests/system/run`.
PROGRAMS = ROOTS / "programs"
EMULATOR = ROOTS / "emulator"


def static_busybox(is_emulated):
    """The bytes of a program for the test system that needs no other files."""
    folder = EMULATOR if is_emulated else PROGRAMS
    return (folder / "share" / "static" / "busybox").read_bytes()


def program(name, folder=PROGRAMS):
    """The path of a program that Nix provides, never one of the developer's computer."""
    path = folder / "bin" / name
    if not path.exists():
        raise FileNotFoundError(f"{path} is missing. Start the tests with tests/system/run")
    return str(path)
