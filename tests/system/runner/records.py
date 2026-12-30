"""Reads a copy of the store of a test system, without the help of the tool."""

import dataclasses
import json
import shlex
import sqlite3

STDOUT, STDERR = 1, 2
_FILES = ("", "-wal")


def default_store(user="tester"):
    return f"/home/{user}/.local/share/logrun/logrun.db"


@dataclasses.dataclass(frozen=True)
class Run:
    """One record, with its arguments and output."""

    columns: dict
    arguments: tuple
    stdout: bytes
    stderr: bytes
    # How the lookup ended, the reason, the commit, and whether files were modified or new. None if
    # an earlier version of the tool has recorded the run.
    git: tuple | None
    # The entries as the command received them, each with a zero byte after it, and whether they are
    # stored as text. None if they were not recorded.
    environment: tuple | None

    def __getattr__(self, name):
        try:
            return self.columns[name]
        except KeyError:
            raise AttributeError(name) from None


@dataclasses.dataclass(frozen=True)
class Records:
    exists: bool
    integrity: str
    runs: tuple


def copy(remote, store, folder):
    """Copies the files of the store out of a system. Returns the path, or None without a store."""
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / "logrun.db"
    for ending in _FILES:
        target = path.with_name(path.name + ending)
        target.unlink(missing_ok=True)
        source = shlex.quote(store + ending)
        answer = remote.run(f"[ -e {source} ] || exit 9; cat {source}")
        if answer.status not in (0, 9):
            raise RuntimeError(f"{store}{ending} cannot be copied: {answer.text[-300:]}")
        if answer.status == 0:
            target.write_bytes(answer.stdout)
    path.with_name(path.name + "-shm").unlink(missing_ok=True)
    return path if path.exists() else None


def files_with(remote, store, folder, data):
    """The names of the store's files that contain some data, anywhere. They are searched as they
    are, because reading them as a database would clean them up."""
    path = copy(remote, store, folder)
    if path is None:
        raise RuntimeError(f"there is no store {store} to search")
    files = [path.with_name(path.name + ending) for ending in _FILES]
    return [file.name for file in files if file.exists() and data in file.read_bytes()]


def read(path):
    """All runs in the order of their numbers."""
    if path is None:
        return Records(False, "no store", ())
    with sqlite3.connect(path) as database:
        # Names and arguments can be any bytes.
        database.text_factory = lambda data: data.decode(errors="surrogateescape")
        database.row_factory = sqlite3.Row
        integrity = database.execute("PRAGMA integrity_check").fetchone()[0]
        rows = database.execute("SELECT * FROM runs ORDER BY run_id").fetchall()
        runs = tuple(_run(database, dict(row)) for row in rows)
    database.close()
    return Records(True, integrity, runs)


def _run(database, columns):
    number = columns["run_id"]
    query = "SELECT value FROM run_arguments WHERE run_id = ? ORDER BY position"
    arguments = tuple(as_text(row[0]) for row in database.execute(query, (number,)))
    for name in ("command", "program_path", "working_directory"):
        columns[name] = as_text(columns[name])
    streams = [_output(database, number, stream) for stream in (STDOUT, STDERR)]
    return Run(columns, arguments, *streams, _git(database, number), _environment(database, number))


def _row(database, table, columns, number):
    """The row of a run in one of the later tables, which stores of earlier versions do not have."""
    query = "SELECT 1 FROM sqlite_schema WHERE name = ?"
    if database.execute(query, (table,)).fetchone() is None:
        return None
    query = f"SELECT {columns} FROM {table} WHERE run_id = ?"
    return database.execute(query, (number,)).fetchone()


def _git(database, number):
    row = _row(database, "run_git", "lookup, problem, commit_id, modified, untracked", number)
    if row is None:
        return None
    return (*row[:3], *(None if value is None else bool(value) for value in row[3:]))


def _environment(database, number):
    row = _row(database, "run_environment", "variables", number)
    if row is None:
        return None
    if isinstance(row[0], bytes):
        return row[0], False
    # As a list of pairs, repeated names stay apart. An entry without an equals sign is null.
    pairs = json.loads(row[0], object_pairs_hook=list)
    entries = [name if value is None else f"{name}={value}" for name, value in pairs]
    return "".join(f"{entry}\0" for entry in entries).encode(), True


def as_text(value):
    """Bytes that are not text are stored as they are."""
    return value.decode(errors="surrogateescape") if isinstance(value, bytes) else value


def _output(database, number, stream):
    query = "SELECT bytes FROM run_output WHERE run_id = ? AND stream = ? ORDER BY offset_bytes"
    return b"".join(row[0] for row in database.execute(query, (number, stream)))
