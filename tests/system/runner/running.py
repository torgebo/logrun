"""The folder of one start of the runner, which nobody else deletes while it is in use."""

import fcntl
import os
import shutil
import time

from runner import limits, places


class RunningFolder:
    """A folder below `RUNNING` with a lock. The kernel releases it even if the runner is killed."""

    def __init__(self, name):
        places.RUNNING.mkdir(parents=True, exist_ok=True)
        _delete_left_over()
        self.path = places.RUNNING / name
        if self.path.exists():
            self.path = places.RUNNING / f"{name}-{os.getpid()}"
        self.path.mkdir()
        self._lock = open(self.path / "lock", "w")
        fcntl.flock(self._lock, fcntl.LOCK_EX)

    def close(self):
        self._lock.close()
        shutil.rmtree(self.path, ignore_errors=True)


def _delete_left_over():
    """Folders of starts that were killed. The lock shows which ones are still in use."""
    for folder in places.RUNNING.iterdir():
        try:
            with open(folder / "lock") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                is_unused = True
        except BlockingIOError:
            is_unused = False
        except FileNotFoundError:
            # Another start may have created it a moment ago.
            is_unused = time.time() - folder.stat().st_mtime > limits.CONTROL_S_MAX
        if is_unused:
            shutil.rmtree(folder, ignore_errors=True)
