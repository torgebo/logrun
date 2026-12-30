"""Prepares images once for each system: one with accounts, helpers, and a look at what it really
is, and others with programs that some scenarios need."""

import dataclasses
import hashlib
import json
import os
import pathlib
import secrets
import shutil
import subprocess
import tempfile

from runner import limits, machine, packages, places

USERS = ("tester", "second")
GUEST_FOLDER = "/usr/local/lib/system-tests"
_HELPERS = ("outcome.py",)
_ANY_KEY = "[0-9a-f]" * 16  # As a pattern for names of files.
_COMPARED = ("service_manager", "file_system", "c_library", "architecture")


class WrongSystem(Exception):
    """The system is not what `systems.json` says."""


@dataclasses.dataclass(frozen=True)
class Prepared:
    """An image that scenarios can start from. It is never changed again."""

    image: pathlib.Path
    facts: dict  # What `guest/facts.py` found, and `python`, the command for Python.


def access(folder=places.ACCOUNTS):
    """The key and the passwords for all test systems, made at the first use."""
    if not folder.exists():
        # Two runs may do this at the same moment. The first complete folder wins.
        folder.parent.mkdir(parents=True, exist_ok=True)
        new = pathlib.Path(tempfile.mkdtemp(prefix=f"{folder.name}-", dir=folder.parent))
        _make_accounts(new)
        try:
            new.rename(folder)
        except OSError:
            shutil.rmtree(new)
    return machine.Access(folder / "key", json.loads((folder / "passwords.json").read_text()))


def _make_accounts(folder):
    words = ["-q", "-t", "ed25519", "-N", "", "-C", "system-tests", "-f", str(folder / "key")]
    subprocess.run([places.program("ssh-keygen"), *words], check=True)
    passwords = folder / "passwords.json"
    passwords.touch(mode=0o600)
    passwords.write_text(json.dumps({user: secrets.token_hex(8) for user in USERS}))


def setup_files(system, accounts):
    """What `cloud-init` reads at the first start. JSON is also YAML."""
    keys = [accounts.key.with_suffix(".pub").read_text().strip()]
    # An account without a password counts as locked, and SSH refuses it.
    users = [{"name": "root", "lock_passwd": False, "ssh_authorized_keys": keys}]
    for user in USERS:
        password = accounts.passwords[user]
        users.append({
            "name": user,
            "shell": "/bin/sh",
            "lock_passwd": False,
            "plain_text_passwd": password,
            "ssh_authorized_keys": keys,
        })
    data = {"disable_root": False, "users": users}
    files = {
        "meta-data": json.dumps({"instance-id": "system-tests", "local-hostname": "tested"}),
        "user-data": "#cloud-config\n" + json.dumps(data, indent=1),
    }
    if system.network is not None:
        files["network-config"] = system.network
    return files


def key(system, image, files):
    """Changes if anything changes that affects the prepared image."""
    parts = [str(image), json.dumps(files, sort_keys=True), system.firmware]
    parts += [pathlib.Path(__file__).read_text()]
    parts += [(places.GUEST / name).read_text() for name in ("facts.py", *_HELPERS)]
    return hashlib.sha256("\0".join(parts).encode()).hexdigest()[:16]


def find(system, image, accounts, folder=places.PREPARED):
    """The prepared image if there is one that fits, and otherwise None."""
    path = _path(system, image, accounts, folder)
    facts = path.with_suffix(".json")
    if not facts.exists():
        return None
    return Prepared(path, json.loads(facts.read_text()))


def _path(system, image, accounts, folder):
    return folder / f"{system.full_name}-{key(system, image, setup_files(system, accounts))}.qcow2"


def prepare(system, image, accounts, work_folder, folder=places.PREPARED):
    """Starts the image for the first time, sets it up and keeps the result."""
    work_folder.mkdir(parents=True, exist_ok=True)
    setup_disk = _make_setup_disk(work_folder, setup_files(system, accounts))
    guest = machine.Machine(system, image, work_folder / "machine", accounts)
    try:
        _enlarge(guest.layer)
        guest.start(setup_disk)
        guest.wait_ready("root")
        facts = _set_up(guest)
        _compare(system, facts)
        guest.shut_down()
    finally:
        guest.end()
    # Images with programs are based on this one, so they are out of date as well.
    old = f"{system.full_name}-{_ANY_KEY}[.-]*"
    return _keep(guest, facts, _path(system, image, accounts, folder), old)


def _keep(guest, facts, path, old):
    """Moves the disk of a machine that was shut down to its place and deletes older ones."""
    path.parent.mkdir(parents=True, exist_ok=True)
    for file in path.parent.glob(old):
        file.unlink()
    os.chmod(guest.layer, 0o444)
    guest.layer.rename(path)
    path.with_suffix(".json").write_text(json.dumps(facts, indent=1))
    return Prepared(path, facts)


def _programs_path(prepared, group, files):
    return prepared.image.with_name(f"{prepared.image.stem}-{group}-{packages.key(files)}.qcow2")


def find_programs(prepared, group, files):
    """The image with a group of programs if there is one that fits, and otherwise None."""
    path = _programs_path(prepared, group, files)
    return Prepared(path, prepared.facts) if path.with_suffix(".json").exists() else None


def add_programs(system, prepared, group, files, accounts, work_folder):
    """Installs a group of programs once for all scenarios. On AlmaLinux 8 that takes minutes,
    because the packages of podman build all rules of SELinux again."""
    guest = machine.Machine(system, prepared.image, work_folder / "machine", accounts)
    try:
        guest.start()
        guest.wait_ready("root")
        packages.install(guest, files)
        guest.shut_down()
    finally:
        guest.end()
    _keep_only_name(guest.layer, prepared.image)
    old = f"{prepared.image.stem}-{group}-{_ANY_KEY}.*"
    return _keep(guest, prepared.facts, _programs_path(prepared, group, files), old)


def _keep_only_name(layer, image):
    """Without a folder in front, the emulator looks for the image next to the layer. Both are kept
    in the same folder, so they still belong together when the project folder has a new name."""
    words = [places.program("qemu-img"), "rebase", "-u", "-b", image.name, "-F", "qcow2"]
    subprocess.run([*words, str(layer)], check=True)


def _enlarge(layer):
    """Some images are almost full, because they grow to the size of their disk at the first start.
    The space is only taken from the computer when the system uses it."""
    words = [places.program("qemu-img"), "info", "--output=json", str(layer)]
    info = json.loads(subprocess.run(words, check=True, capture_output=True).stdout)
    if info["virtual-size"] < limits.SYSTEM_DISK_GIB_MIN << 30:
        words = [places.program("qemu-img"), "resize", "-q", str(layer)]
        subprocess.run([*words, f"{limits.SYSTEM_DISK_GIB_MIN}G"], check=True)


def _make_setup_disk(folder, files):
    content = folder / "setup"
    shutil.rmtree(content, ignore_errors=True)
    content.mkdir()
    for name, text in files.items():
        (content / name).write_text(text)
    path = folder / "setup.iso"
    words = ["-as", "mkisofs", "-quiet", "-o", str(path), "-V", "cidata", "-J", "-r", str(content)]
    subprocess.run([places.program("xorriso"), *words], check=True, capture_output=True)
    return path


def _set_up(guest):
    """Waits for `cloud-init`, copies the helpers and returns the facts."""
    limit_s = guest.limit("PREPARATION")
    # Status 2 means finished with a warning, for example about an option that is out of date.
    wait = "if command -v cloud-init >/dev/null; then cloud-init status --wait; fi"
    guest.remote.check(f"{wait}; [ $? -ne 1 ]", limit_s=limit_s)
    for user in USERS:
        guest.wait_ready(user)
    guest.remote.check(f"mkdir -p {GUEST_FOLDER}")
    for name in _HELPERS:
        data = (places.GUEST / name).read_bytes()
        guest.remote.check(f"cat >{GUEST_FOLDER}/{name}", data=data)
    find_python = "command -v python3 || ls /usr/libexec/platform-python"
    python = guest.remote.check(find_python)
    script = (places.GUEST / "facts.py").read_bytes()
    facts = json.loads(guest.remote.check(f"{python} -", data=script))
    # Otherwise it looks for its data on the network at each start, and there is none.
    guest.remote.check("if [ -d /etc/cloud ]; then touch /etc/cloud/cloud-init.disabled; fi")
    return {**facts, "python": python}


def _compare(system, facts):
    wrong = []
    for field in _COMPARED:
        if facts[field] != getattr(system, field):
            wrong.append(f"{field} is {facts[field]}, not {getattr(system, field)}")
    if not facts["kernel"].startswith(f"{system.kernel}."):
        wrong.append(f"kernel is {facts['kernel']}, not {system.kernel}")
    if facts["reachable"]:
        wrong.append(f"it reaches {', '.join(facts['reachable'])}, and should reach nothing")
    if wrong:
        raise WrongSystem(f"{system.full_name}: {'; '.join(wrong)}")
