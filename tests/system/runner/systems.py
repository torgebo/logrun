"""Reads and checks the list of test systems."""

import dataclasses
import json
import re

from runner import places

ARCHITECTURES = ("x86_64", "aarch64")
CHOICES = {
    "architecture": ARCHITECTURES,
    "firmware": ("bios", "uefi"),
    "service_manager": ("systemd", "openrc"),
    "file_system": ("ext4", "xfs", "btrfs"),
    "c_library": ("glibc", "musl"),
}
CHECKSUM_DIGITS = {"sha256": 64, "sha512": 128}


class SystemsError(Exception):
    """The list is wrong, or a name is not in it."""


@dataclasses.dataclass(frozen=True)
class Image:
    address: str
    size_bytes: int
    checksum_type: str
    checksum: str

    @property
    def file_name(self):
        """The last part of the address, with only the characters that the Nix store allows."""
        return re.sub(r"[^0-9A-Za-z+._?=-]", "-", self.address.rsplit("/", 1)[1])


@dataclasses.dataclass(frozen=True)
class System:
    name: str
    architecture: str
    image: Image | None  # None if Nix builds it from `nixos.nix`.
    firmware: str
    service_manager: str
    file_system: str
    c_library: str
    kernel: str
    # Settings of the network for `cloud-init`, as JSON, if its own choice does not fit.
    network: str | None = None

    @property
    def full_name(self):
        """Unique, and short for the architecture that most developers use."""
        return self.name if self.architecture == "x86_64" else f"{self.name}-{self.architecture}"


def read(path=places.SYSTEMS_FILE):
    entries = json.loads(path.read_text())
    systems = [_system(entry) for entry in entries]
    names = [system.full_name for system in systems]
    for name in names:
        if names.count(name) > 1:
            raise SystemsError(f"{name} is listed more than once")
    if not systems:
        raise SystemsError("the list of systems is empty")
    return systems


def _system(entry):
    name = entry.get("name", "a system without a name")
    fields = {field.name for field in dataclasses.fields(System)}
    if set(entry) | {"network"} != fields:
        wrong = sorted(set(entry) ^ (fields - {"network"}))
        raise SystemsError(f"{name}: wrong or missing fields: {wrong}")
    for field, allowed in CHOICES.items():
        if entry[field] not in allowed:
            raise SystemsError(f"{name}: {field} is {entry[field]!r}, not one of {allowed}")
    image = read_file(name, entry["image"]) if entry["image"] else None
    network = json.dumps(entry["network"]) if "network" in entry else None
    return System(**{**entry, "image": image, "network": network})


def read_file(name, entry):
    """A file with a fixed content: an image, or a package."""
    types = [kind for kind in CHECKSUM_DIGITS if kind in entry]
    if len(types) != 1:
        raise SystemsError(f"{name}: a file needs exactly one checksum, sha256 or sha512")
    kind = types[0]
    checksum = entry[kind]
    if len(checksum) != CHECKSUM_DIGITS[kind] or set(checksum) - set("0123456789abcdef"):
        raise SystemsError(f"{name}: the checksum is not a {kind} checksum")
    if not entry["address"].startswith("https://"):
        raise SystemsError(f"{name}: the address does not start with https://")
    if entry["size_bytes"] <= 0:
        raise SystemsError(f"{name}: the size is missing")
    return Image(entry["address"], entry["size_bytes"], kind, checksum)


def select(systems, architecture, names):
    """The systems of one architecture, or only those named, in the order of the list."""
    possible = [system for system in systems if system.architecture == architecture]
    valid = [system.name for system in possible]
    for name in names:
        if name not in valid:
            raise SystemsError(f"unknown system {name}. Valid are: {', '.join(valid)}")
    return [system for system in possible if not names or system.name in names]
