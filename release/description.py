"""The description of a release (FR-018)."""

import re

import shared

from runner import systems  # `shared` makes them known.

_KINDS = {"": "Program", "-debug": "Debug build, only for finding a fault in `logrun` itself"}


def write(version, repository, evidence):
    """What has changed, the files, what was tested, and how to check a file."""
    tag = f"v{version}"
    changes = shared.section(shared.read("CHANGELOG.md"), f"## {version}")
    assert changes, "`release/verify` runs before"
    parts = [
        changes,
        "### Files\n\n" + _files(version),
        "### Tested systems\n\nAll tests passed with exactly these files. The system tests ran in "
        "virtual machines:\n\n" + _systems(evidence),
        "All other tests ran on these systems, without emulation:\n\n" + _checks(evidence),
        "### Download and check\n\n"
        + "\n".join(f"```sh\n{block}```\n" for block in shared.commands(version)),
        "The [README](README.md#install) explains these commands.",
    ]
    return _with_addresses("\n\n".join(part.strip() for part in parts), repository, tag) + "\n"


def _with_addresses(text, repository, tag):
    """Links to files of the project would not work on the page of a release."""
    address = f"https://github.com/{repository}/blob/{tag}/"
    return re.sub(r"\]\((?!https?://|#)([^)]+)\)", rf"]({address}\1)", text)


def _files(version):
    lines = ["| File | For | Kind |", "|------|-----|------|"]
    for name, platform in shared.file_names(version).items():
        kind = "-debug" if "-debug" in name else ""
        lines.append(f"| `{name}` | Linux on {platform} | {_KINDS[kind]} |")
    return "\n".join(lines)


def _titles():
    """The names of the systems as the README writes them."""
    table = shared.section(shared.read("README.md"), "### Tested systems") or ""
    names = re.findall(r"^\| ([^|]+) \|", table, re.MULTILINE)
    return {name.lower().replace(" ", "-"): name for name in names}


def _systems(evidence):
    titles = _titles()
    lines = ["| System | Kernel | Architecture | Virtual machine |",
             "|--------|--------|--------------|-----------------|"]
    for system in systems.read():
        result = next(iter(evidence.system_runs[system.full_name].results.values()))
        way = "emulated" if result["is_emulated"] else "hardware support"
        title = titles.get(system.name, system.name)
        lines.append(f"| {title} | {result['kernel']} | {system.architecture} | {way} |")
    return "\n".join(lines)


def _checks(evidence):
    lines = [f"- {check.system} on {check.architecture} ({check.processor})"
             for (part, _, _), check in evidence.checks.items() if part == "finished"]
    lines += [f"- Speed and memory on {check.architecture} ({check.processor})"
              for (part, _, _), check in evidence.checks.items() if part == "speed"]
    return "\n".join(lines)
