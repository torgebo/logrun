"""Prints a checksum that changes with any file below the working directory: with its contents,
name, permissions, owner and times, and also if another file takes its place. Only the time of the
last access does not count. The archives of `tar` are of no use for this, because some systems put
the number of the process into them."""

import hashlib
import os

found = hashlib.sha256()
for folder, folders, files in os.walk(b".", onerror=print):
    folders.sort()
    for name in [b".", *folders, *sorted(files)]:
        path = os.path.join(folder, name)
        facts = os.lstat(path)
        entry = (path, facts.st_mode, facts.st_uid, facts.st_gid, facts.st_size, facts.st_ino,
                 facts.st_mtime_ns, facts.st_ctime_ns)
        found.update(repr(entry).encode())
        if os.path.isfile(path) and not os.path.islink(path):
            with open(path, "rb") as file:
                found.update(file.read())
print(found.hexdigest())
