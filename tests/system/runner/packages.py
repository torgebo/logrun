"""Programs of the supplier that some scenarios need and some systems lack (R11)."""

import dataclasses
import hashlib
import io
import json
import pathlib
import tarfile

from runner import places, systems

# Every name that a scenario may ask for. The programs of a group are installed together, once for
# all scenarios. `quota` is the part of the kernel that ext4 needs for it.
GROUPS = {
    "programs": ("nano", "podman", "quota", "tmux", "zsh"),
    "git": ("git", "sqlite3"),  # For repositories, and to look for their runs in the store.
    "kernel-64k": ("kernel-64k",),  # Only for AlmaLinux on aarch64.
}
PROGRAMS = tuple(name for names in GROUPS.values() for name in names)
_FOLDER = "/var/tmp/system-tests-packages"
# The packages have fixed checksums, so the signatures, whose keys not every image knows, add
# nothing. None of these commands can reach a network.
_INSTALL = f"""
set -e
cd {_FOLDER}
export DEBIAN_FRONTEND=noninteractive
if command -v dpkg >/dev/null; then dpkg --force-confdef --force-confold -i ./*.deb
elif command -v rpm >/dev/null; then rpm -U --nosignature --replacepkgs --oldpackage ./*.rpm
else apk add --quiet --no-network --repositories-file /dev/null ./*.apk; fi
rm -r {_FOLDER}
"""

# The change also reaches the services of users. It fails if a session is just coming to its end.
_END_SESSIONS = """
loginctl terminate-user tester 2>/dev/null
for i in $(seq 200); do [ -d /run/user/$(id -u tester) ] || break; sleep 0.1; done
"""


class PackagesError(Exception):
    """The list of packages is wrong."""


@dataclasses.dataclass(frozen=True)
class Listed:
    """The packages of one system: for each program that is missing there, all that it needs."""

    programs: dict  # Name of the program, and the names of its files.
    files: dict  # Name of the file, and a `systems.Image`.

    def group_for(self, programs):
        """The group that contains the programs, or None if the system has all of them already."""
        if not self.files_for(programs):
            return None
        [group] = [group for group, names in GROUPS.items() if set(programs) <= set(names)]
        return group

    def files_for(self, programs):
        """Each file once, even if several programs need it."""
        names = [name for program in programs for name in self.programs.get(program, ())]
        return tuple(self.files[name] for name in dict.fromkeys(names))


def path_of(system, folder=places.PACKAGES):
    return folder / f"{system.full_name}.json"


def read(system, folder=places.PACKAGES):
    path = path_of(system, folder)
    if not path.exists():
        raise PackagesError(f"{path.name} is missing. Run tests/system/update_packages "
                            f"{system.name} --arch {system.architecture}")
    content = json.loads(path.read_text())
    entries = [systems.read_file(path.name, entry) for entry in content["files"]]
    files = {entry.file_name: entry for entry in entries}
    for program, names in content["programs"].items():
        if program not in PROGRAMS or not names or not set(names) <= set(files):
            raise PackagesError(f"{path.name}: the entry for {program} is wrong")
    return Listed(content["programs"], files)


def key(paths):
    """Changes if the packages or the way of installing them change."""
    parts = [pathlib.Path(path).name for path in paths] + [_INSTALL]
    return hashlib.sha256("\0".join(parts).encode()).hexdigest()[:16]


@dataclasses.dataclass(frozen=True)
class Configuration:
    """A second configuration of NixOS that contains the programs. Everything that it needs is in
    `closure`."""

    path: pathlib.Path
    closure: tuple

    def install(self, guest):
        install_nixos(guest, self.path, self.closure)


def archive(paths, names=None):
    """A tar archive with files and folders, owned by the administrator."""

    def of_administrator(entry):
        entry.uid = entry.gid = 0
        entry.uname = entry.gname = "root"
        return entry

    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w") as tar:
        for path, name in zip(paths, names or [pathlib.Path(path).name for path in paths]):
            tar.add(path, arcname=name, filter=of_administrator)
    return data.getvalue()


def install(guest, paths):
    """Installs packages with the package manager of the system, without a network."""
    data = archive(paths)
    guest.remote.check(f"mkdir -p {_FOLDER} && tar -x -f - -C {_FOLDER}", data=data,
                       limit_s=guest.limit("PREPARATION"))
    guest.remote.check(_INSTALL, limit_s=guest.limit("PREPARATION"))


def install_nixos(guest, configuration, closure):
    """Copies a second configuration of NixOS with all programs into the system and changes to it,
    as `nixos-rebuild` does. `closure` contains everything that it needs."""
    present = set(guest.remote.check("ls /nix/store").split())
    missing = [path for path in closure if path.name not in present]
    # NixOS protects this folder by mounting it a second time, read-only.
    guest.remote.check("mount -o remount,rw,bind /nix/store && tar -x -p -f - -C /nix/store && "
                       "mount -o remount,ro,bind /nix/store", data=archive(missing),
                       limit_s=guest.limit("INSTALLATION"))
    guest.remote.check(f"{_END_SESSIONS}{configuration}/bin/switch-to-configuration test",
                       limit_s=guest.limit("INSTALLATION"))
