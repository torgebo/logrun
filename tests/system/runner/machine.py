"""A test system as a virtual machine: start, stop, power failure and control."""

import base64
import dataclasses
import hashlib
import json
import os
import pathlib
import shutil
import socket
import subprocess
import threading
import time

from runner import console, disk, limits, places, process, remote

TOOL = "/usr/local/bin/logrun"
STORE_FOLDER = "/srv/store"  # Where the store disk is mounted.
_LAYER = "system.qcow2"
_CONTROL_SOCKET = "control"
_EMULATOR_LOG = "emulator.log"
# Ubuntu 26.04 starts `multipathd` before the change to the real system. Sometimes it does not end
# there, and the system waits 90 seconds for it. No test system has disks that need it.
_NOT_IN_EARLY_START = "[Unit]\nConditionPathExists=!/etc/initrd-release\n"
_PORT_IN_USE = "Could not set up host forwarding rule"


@dataclasses.dataclass(frozen=True)
class _Kind:
    """What the emulator needs to know about an architecture."""

    machine: str
    processor: str  # Only for emulation.
    firmware: str
    firmware_variables: str


_KINDS = {
    "x86_64": _Kind("q35", "max", "edk2-x86_64-code.fd", "edk2-i386-vars.fd"),
    "aarch64": _Kind("virt", "neoverse-n1", "edk2-aarch64-code.fd", "edk2-arm-vars.fd"),
}


class NotStarted(Exception):
    """The system does not start, so its scenarios are not run."""


@dataclasses.dataclass(frozen=True)
class Access:
    """How the runner gets into a test system."""

    key: pathlib.Path
    passwords: dict


class Control:
    """The control channel of the emulator (QMP)."""

    def __init__(self, folder):
        self._connection = process.connect(folder, _CONTROL_SOCKET, limits.CONTROL_S_MAX)
        self._file = self._connection.makefile("rw")
        self._file.readline()  # The greeting.
        self.ask("qmp_capabilities")

    def ask(self, command, **arguments):
        self._file.write(json.dumps({"execute": command, "arguments": arguments}) + "\n")
        self._file.flush()
        for line in self._file:
            answer = json.loads(line)
            if "error" in answer:
                raise RuntimeError(f"{command}: {answer['error']['desc']}")
            if "return" in answer:
                return answer["return"]
        raise ConnectionError(f"the emulator ended during {command}")

    def close(self):
        self._file.close()
        self._connection.close()


class Machine:
    """One system with an empty layer over its image, so that nothing in it lasts (FR-002)."""

    def __init__(self, system, image, folder, access, *, has_internet=False):
        folder.mkdir(parents=True, exist_ok=True)
        self.system, self.folder, self._access = system, folder, access
        self.is_emulated = system.architecture != os.uname().machine
        self.python = "python3"
        self._has_internet = has_internet
        self._emulator = self._control = None
        self._started_s = 0
        self.port = 0
        self.console = console.Console(folder)
        self.login_console = console.Console(folder, console.LOGIN)
        self.disk = disk.StoreDisk(folder)
        log = remote.Log(folder / "commands.log")
        self.remote = remote.Remote(self._ssh, log, self.limit("COMMAND"))
        words = ["create", "-q", "-f", "qcow2", "-b", str(image), "-F", "qcow2", _LAYER]
        subprocess.run([places.program("qemu-img"), *words], cwd=folder, check=True)

    @property
    def layer(self):
        return self.folder / _LAYER

    def limit(self, name):
        """A limit from `limits.py`, or the longer one for emulated systems."""
        return getattr(limits, f"{name}_EMULATED_S_MAX" if self.is_emulated else f"{name}_S_MAX")

    def start(self, setup_disk=None):
        """Starts the emulator. Does not wait for the system."""
        assert self._emulator is None
        self.disk.start()
        for _ in range(limits.PORT_ATTEMPTS_MAX):
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                self.port = probe.getsockname()[1]
            if self._start_emulator(setup_disk):
                return
        raise NotStarted("no free port was found for the machine")

    def _start_emulator(self, setup_disk):
        """Returns False if another program took the port in the meantime."""
        (self.folder / _CONTROL_SOCKET).unlink(missing_ok=True)
        with open(self.folder / _EMULATOR_LOG, "wb") as log:
            self._emulator = subprocess.Popen(
                self._words(setup_disk),
                cwd=self.folder,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=log,
                preexec_fn=process.end_with_parent,
            )
        self._started_s = time.monotonic()
        try:
            while not (self.folder / _CONTROL_SOCKET).exists():
                self._check_running()
                time.sleep(limits.POLL_PAUSE_S)
            self._control = Control(self.folder)
        except (ConnectionError, NotStarted) as error:
            process.kill(self._emulator)
            if _PORT_IN_USE in self._emulator_log():
                return False
            raise NotStarted(f"the emulator does not start: {self._emulator_log()}") from error
        return True

    def _emulator_log(self):
        return (self.folder / _EMULATOR_LOG).read_text(errors="replace")[-1_000:].strip()

    def _check_running(self):
        text = f"{self._emulator_log()}\n{self.console.last_lines()}".strip()
        if self._emulator.poll() is not None:
            raise NotStarted(f"the emulator ended: {text}")
        if time.monotonic() - self._started_s > self.limit("START"):
            raise NotStarted(f"no answer in time. Last messages: {text}")

    def _words(self, setup_disk):
        # Without a name for the disk to start from, the firmware tries the empty store disk.
        store = f"nbd+unix:///?socket={disk.StoreDisk.SOCKET}"
        restrict = "off" if self._has_internet else "on"
        forward = f"hostfwd=tcp:127.0.0.1:{self.port}-:22"
        words = self._platform_words()
        words += ["-m", str(limits.MACHINE_MEMORY_MIB), "-smp", str(limits.MACHINE_PROCESSORS)]
        words += ["-display", "none", "-no-reboot", "-device", "virtio-rng-pci"]
        words += ["-drive", f"file={_LAYER},if=none,id=system,cache=writeback,discard=unmap"]
        words += ["-device", "virtio-blk-pci,drive=system,serial=system,bootindex=1"]
        # Errors must reach the system. By default, the emulator stops when a disk is full.
        policy = "cache=writeback,werror=report,rerror=report"
        words += ["-drive", f"file={store},format=raw,if=none,id=store,{policy}"]
        words += ["-device", "virtio-blk-pci,drive=store,serial=store"]
        words += ["-netdev", f"user,id=network,restrict={restrict},{forward}"]
        words += ["-device", "virtio-net-pci,netdev=network"]
        words += ["-qmp", f"unix:{_CONTROL_SOCKET},server=on,wait=off"]
        words += self.console.next_start() + self.login_console.next_start()
        if self.system.service_manager == "systemd":
            words += self._unit_words()
        if setup_disk is not None:
            words += ["-drive", f"file={setup_disk},if=virtio,format=raw,readonly=on"]
        return words

    def _unit_words(self):
        """Settings for services, without a change to the image. Older versions of systemd ignore
        them. The system shows what it waits for if it does not finish its start."""
        unit = (places.GUEST / "report_start.service").read_text()
        # Long enough to be sure, and early enough to be seen.
        unit = unit.replace("SECONDS", str(self.limit("START") * 2 // 3))
        texts = {
            "systemd.extra-unit.report_start.service": unit,
            "systemd.unit-dropin.sysinit.target": "[Unit]\nWants=report_start.service\n",
            "systemd.unit-dropin.multipathd.service": _NOT_IN_EARLY_START,
        }
        words = []
        for name, text in texts.items():
            value = base64.b64encode(text.encode()).decode()
            words += ["-smbios", f"type=11,value=io.systemd.credential.binary:{name}={value}"]
        return words

    def _platform_words(self):
        architecture = self.system.architecture
        folder = places.EMULATOR if self.is_emulated else places.PROGRAMS
        words = [places.program(f"qemu-system-{architecture}", folder), "-machine"]
        kind = _KINDS[architecture]
        if self.is_emulated:
            words += [kind.machine, "-accel", "tcg,thread=multi", "-cpu", kind.processor]
        else:
            words += [f"{kind.machine},accel=kvm", "-cpu", "host"]
        if self.system.firmware == "uefi":
            share = folder / "share" / "qemu"
            variables = self.folder / "firmware-variables.fd"
            if not variables.exists():
                shutil.copyfile(share / kind.firmware_variables, variables)
            flash = "if=pflash,format=raw"
            words += ["-drive", f"{flash},readonly=on,file={share / kind.firmware}"]
            words += ["-drive", f"{flash},file={variables.name}"]
        return words

    def _ssh(self, user):
        limit_s = self.limit("CONNECTION_ATTEMPT")
        options = ["BatchMode=yes", "IdentitiesOnly=yes", "IdentityAgent=none", "LogLevel=ERROR"]
        options += ["StrictHostKeyChecking=no", "UserKnownHostsFile=/dev/null"]
        options += [f"ConnectTimeout={limit_s}"]
        # Without `-F`, the developer's own settings would apply.
        words = [places.program("ssh"), "-F", "/dev/null", "-i", str(self._access.key)]
        words += ["-p", str(self.port)]
        for option in options:
            words += ["-o", option]
        return [*words, f"{user}@127.0.0.1"]

    def login_words(self, user):
        """The words of an ordinary remote login, with a terminal."""
        *words, address = self._ssh(user)
        return [*words, "-tt", address]

    def password(self, user):
        return self._access.passwords[user]

    def wait_ready(self, user="tester"):
        """Waits until a user can log in, and returns the seconds since the start."""
        is_ready = threading.Event()
        presses = threading.Thread(target=self._skip_menu, args=(is_ready,), daemon=True)
        presses.start()
        try:
            while not self._answers(user):
                self._check_running()
                time.sleep(limits.POLL_PAUSE_S)
        finally:
            is_ready.set()
            presses.join()
        return time.monotonic() - self._started_s

    def _skip_menu(self, is_ready):
        """Presses Return again and again. One press can stop the countdown of a menu without
        choosing anything, and nobody knows when the menu appears. Later, nothing reads the key."""
        try:
            while not is_ready.wait(limits.KEY_PAUSE_S):
                self._control.ask("send-key", keys=[{"type": "qcode", "data": "ret"}])
        except (ConnectionError, OSError):
            pass  # The emulator has ended, which `wait_ready` reports.

    def _answers(self, user):
        limit_s = self.limit("CONNECTION_ATTEMPT")
        try:
            # Much cheaper than SSH, which matters while eight systems start at once.
            with socket.create_connection(("127.0.0.1", self.port), limit_s) as connection:
                connection.settimeout(limit_s)
                if not connection.recv(4).startswith(b"SSH-"):
                    return False
            return self.remote.run("true", user, limit_s=limit_s).status == 0
        except (OSError, remote.ConnectionFailed, remote.CommandTimeout):
            return False

    def install(self, path, checksum):
        """Copies the tool into the system and compares it there (FR-020)."""
        command = f"cat >{TOOL} && chmod 755 {TOOL}"
        command = f"mkdir -p {os.path.dirname(TOOL)} && {command}"
        label = f"if command -v restorecon >/dev/null; then restorecon {TOOL}; fi"
        data = pathlib.Path(path).read_bytes()
        assert hashlib.sha256(data).hexdigest() == checksum
        text = self.remote.check(f"{command} && {label} && sha256sum {TOOL}", data=data)
        if text.split()[0] != checksum:
            raise RuntimeError(f"the tool has another checksum in the system: {text}")

    def make_store_disk(self, features="", options=""):
        """Creates the file system that the system itself uses on the store disk, and mounts it."""
        kind = self.system.file_system
        words = f"{'-F' if kind == 'ext4' else '-f'} {features}"
        self.remote.check(f"mkfs.{kind} -q {words} {self.store_device()}")
        self.mount_store_disk(options)

    def store_device(self):
        find = 'for d in /sys/block/vd*; do [ "$(cat $d/serial)" = store ] && echo ${d##*/}; done'
        return f"/dev/{self.remote.check(find)}"

    def mount_store_disk(self, options=""):
        words = f"-o {options} " if options else ""
        self.remote.check(f"mkdir -p {STORE_FOLDER} && mount {words}{self.store_device()} "
                          f"{STORE_FOLDER} && chown tester {STORE_FOLDER}")

    def limit_disk_speed(self, bytes_per_s):
        """Limits writing to the store disk. 0 removes the limit."""
        others = dict.fromkeys(("bps", "bps_rd", "iops", "iops_rd", "iops_wr"), 0)
        self._control.ask("block_set_io_throttle", device="store", bps_wr=bytes_per_s, **others)

    def fail_power(self):
        """Ends the machine as a power failure would. `start` starts it again."""
        process.kill(self._emulator)
        self.disk.kill()
        self._forget()

    def shut_down(self):
        try:
            self.remote.run("sync; poweroff", limit_s=self.limit("CONNECTION_ATTEMPT"))
        except (remote.ConnectionFailed, remote.CommandTimeout):
            pass  # The system may end the connection before it answers.
        self._emulator.wait(timeout=self.limit("SHUTDOWN"))
        self.disk.end()
        self._forget()

    def _forget(self):
        if self._control is not None:
            self._control.close()
        self.console.close()
        self.login_console.close()
        self._emulator = self._control = None

    def end(self):
        if self._emulator is not None:
            process.kill(self._emulator)
        self.disk.end()
        self._forget()
