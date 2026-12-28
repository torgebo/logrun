"""Creates the list of packages of a system again: tests/system/update_packages NAME."""

import argparse
import dataclasses
import json
import os
import re
import subprocess
import sys
import time

from runner import downloads, limits, machine, packages, places, prepare, running, systems

# Addresses that depend on a mirror, or whose files disappear with the next update, and where the
# supplier keeps them.
_LASTING = (
    (r"^(?:https?://deb\.debian\.org/|mirror\+file:/etc/apt/mirrors/)"
     r"(debian|debian-security)(?:\.list)?/",
     r"https://snapshot.debian.org/archive/\1/{now}/"),
    (r"^https?://(?:archive|security)\.ubuntu\.com/ubuntu/",
     r"https://snapshot.ubuntu.com/ubuntu/{now}/"),
    (r"^https?://.*?/(\d+(?:\.\d+)?/(?:BaseOS|AppStream|extras)/)",
     r"https://repo.almalinux.org/almalinux/\1"),
    (r"^https?://.*?/(releases/\d+/Everything/)",
     r"https://dl.fedoraproject.org/pub/fedora/linux/\1"),
    (r"^http://", "https://"),
)
FIND = "find_packages.sh"


def lasting(address, now):
    for pattern, new in _LASTING:
        address = re.sub(pattern, new.replace("{now}", now), address, count=1)
    return address


def parse(text, now):
    """The programs with their addresses, and the checksums that the package manager knows."""
    programs, checksums = {}, {}
    for line in text.splitlines():
        program, address, *checksum = line.split()
        address = lasting(address, now)
        names = programs.setdefault(program, [])
        if address not in names:
            names.append(address)
        if checksum:
            checksums[address] = checksum[0]
    return programs, checksums


def _ask(system, image, accounts, folder, programs):
    """Starts the system with access to the internet and asks its package manager."""
    guest = machine.Machine(system, image, folder, accounts, has_internet=True)
    try:
        guest.start()
        guest.wait_ready("root")
        script = (places.GUEST / FIND).read_bytes()
        words = f"cat >/tmp/{FIND} && sh /tmp/{FIND} {' '.join(programs)}"
        answer = guest.remote.run(words, data=script, limit_s=limits.PACKAGE_LIST_S_MAX)
    finally:
        guest.end()
    if answer.status != 0:
        raise packages.PackagesError(f"{system.full_name}: {answer.text[-1_000:]}")
    return answer.stdout.decode()


def _size_bytes(address):
    words = [places.program("curl"), "--fail", "--silent", "--show-error", "--location", "--head"]
    words += ["--cacert", str(places.PROGRAMS / "etc/ssl/certs/ca-bundle.crt")]
    words += ["--retry", "4", "--max-time", str(limits.DOWNLOAD_STALL_S_MAX), address]
    done = subprocess.run(words, capture_output=True, text=True)
    sizes = re.findall(r"(?im)^content-length: (\d+)", done.stdout)
    if done.returncode != 0 or not sizes:
        raise packages.PackagesError(f"{address}: {done.stderr.strip() or 'the size is missing'}")
    return int(sizes[-1])


def _files(system, addresses, checksums):
    """Downloads all packages once. Their checksums are compared with those of the package manager
    if it has them, and otherwise become the fixed ones."""
    display, store = downloads.Display(), downloads.NixStore()
    downloader = downloads.Downloader(store)
    sizes = {address: _size_bytes(address) for address in addresses}
    total, done, files = sum(sizes.values()), 0, []
    display.start()
    for address in addresses:
        file = systems.Image(address, sizes[address], "sha256", checksums.get(address, ""))
        path = places.DOWNLOADS / file.file_name
        checksum = downloader.receive(file, lambda size, start=done: display.show(
            system.full_name, start + size, total, time.monotonic()))
        file = dataclasses.replace(file, checksum=checksum)
        store.add(file, path)
        path.unlink()
        files.append(file)
        done += sizes[address]
    if files:
        display.show(system.full_name, total, total, time.monotonic())
    return files


def merged(old, new):
    """The new content of a list, with everything else from the old one."""
    programs = {**old["programs"], **new["programs"]}
    names = {name for found in programs.values() for name in found}
    files = {systems.read_file("list", file).file_name: file
             for file in old["files"] + new["files"]}
    return {"programs": programs, "files": [files[name] for name in files if name in names]}


def update(system, now, only=None):
    accounts = prepare.access()
    image = prepare.find(system, downloads.NixStore().find(system.image), accounts)
    if image is None:
        raise packages.PackagesError(f"run tests/system/run --prepare --system {system.name} first")
    folder = running.RunningFolder(f"packages-{system.full_name}")
    try:
        answer = _ask(system, image.image, accounts, folder.path / "machine",
                      [only] if only else packages.PROGRAMS)
    finally:
        folder.close()
    programs, checksums = parse(answer, now)
    addresses = list(dict.fromkeys(a for found in programs.values() for a in found))
    files = {file.address: file for file in _files(system, addresses, checksums)}
    content = {
        "programs": {name: [files[a].file_name for a in found] for name, found in programs.items()},
        "files": [{"address": f.address, "size_bytes": f.size_bytes, "sha256": f.checksum}
                  for f in files.values()],
    }
    path = packages.path_of(system)
    if only:
        content = merged(json.loads(path.read_text()), content)
    path.parent.mkdir(exist_ok=True)
    path.write_text(json.dumps(content, indent=1) + "\n")
    print(f"{path.relative_to(places.PROJECT)}: {len(files)} packages for "
          f"{', '.join(programs) or 'nothing'}")


def main():
    parser = argparse.ArgumentParser(prog="tests/system/update_packages")
    parser.add_argument("name", nargs="+")
    parser.add_argument("--arch", default=os.uname().machine, choices=systems.ARCHITECTURES)
    parser.add_argument("--program", choices=packages.PROGRAMS)
    options = parser.parse_args()
    now = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    try:
        for system in systems.select(systems.read(), options.arch, options.name):
            if system.image is None:
                print(f"{system.name} takes its programs from nixos.nix")
                continue
            update(system, now, options.program)
    except (packages.PackagesError, systems.SystemsError, downloads.DownloadError,
            machine.NotStarted) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
