"""Compares the files of a release with the results of all checks that it needs.

The results are in a folder with one folder for each job, whose name ends with the attempt. If a
maintainer has repeated a job, its last attempt counts."""

import dataclasses
import hashlib
import json
import re
import tarfile

import shared

from runner import exclusions, scenarios, systems  # `shared` makes them known.

# Every part of `tests/check` that a release needs, with the platform and the system.
CHECKS = (
    ("finished", "x86_64", "Ubuntu"),
    ("finished", "x86_64", "Alpine"),
    ("finished", "aarch64", "Ubuntu"),
    ("speed", "x86_64", "Ubuntu"),
    ("speed", "aarch64", "Ubuntu"),
)


@dataclasses.dataclass
class Check:
    """What `tests/check` has noted in `result.txt`."""

    part: str
    architecture: str
    system: str
    processor: str
    status: str
    # From the name of a file to its checksum, and to the one of the program in it.
    files: dict
    programs: dict


@dataclasses.dataclass
class SystemRun:
    """What `tests/system/run` has noted in `results.json` about one system."""

    is_complete: bool
    results: dict  # From the identifier of a scenario to its result.


@dataclasses.dataclass
class Evidence:
    files: dict
    programs: dict
    checks: dict
    system_runs: dict


def checksum(content):
    return hashlib.sha256(content).hexdigest()


def _program_checksum(path):
    name = path.name.removesuffix(".tar.gz")
    try:
        with tarfile.open(path) as archive:
            return checksum(archive.extractfile(f"{name}/logrun").read())
    except (OSError, KeyError, tarfile.TarError) as error:
        raise shared.Problem(f"{path.name} contains no program: {error}") from error


def _by_attempt(folder, name):
    """All files with this name, the last attempt at the end."""
    def order(path):
        found = re.search(r"-attempt-(\d+)$", path.relative_to(folder).parts[0])
        return int(found[1]) if found else 1, str(path)

    return sorted(folder.rglob(name), key=order)


def _read_check(path):
    fields, sums = {}, {"file": {}, "program": {}}
    for line in path.read_text().splitlines():
        key, _, value = line.partition(": ")
        if key in sums:
            digits, _, name = value.partition("  ")
            sums[key][name] = digits
        else:
            fields[key] = value
    names = ("part", "architecture", "system", "processor", "status")
    return Check(*(fields.get(name, "unknown") for name in names), sums["file"], sums["program"])


def read(version, files, results):
    """Everything that is there. `problems` says whether it is enough."""
    paths = {name: files / name for name in shared.file_names(version)}
    found = {name: path for name, path in paths.items() if path.is_file()}
    checks, system_runs = {}, {}
    for path in _by_attempt(results, "result.txt"):
        check = _read_check(path)
        checks[check.part, check.architecture, check.system.split()[0]] = check
    for path in _by_attempt(results, "results.json"):
        content = json.loads(path.read_text())
        by_system = {}
        for result in content["results"]:
            by_system.setdefault(result["system"], {})[result["scenario"]] = result
        for name, entries in by_system.items():
            system_runs[name] = SystemRun(content["is_complete"], entries)
    return Evidence({name: checksum(path.read_bytes()) for name, path in found.items()},
                    {name: _program_checksum(path) for name, path in found.items()},
                    checks, system_runs)


def problems(version, files, evidence):
    """Every reason against publishing these files. No result counts as a failure."""
    yield from _file_problems(version, files, evidence)
    if set(evidence.files) != set(shared.file_names(version)):
        return
    for part, architecture, system in CHECKS:
        yield from _check_problems(evidence, part, architecture, system)
    for system in systems.read():
        yield from _system_problems(evidence, system)


def _file_problems(version, files, evidence):
    names = shared.file_names(version)
    allowed = {*names, shared.CHECKSUMS, shared.proof_name(version)}
    present = {path.name for path in files.iterdir()}
    for name in sorted({*names, shared.CHECKSUMS} - present):
        yield f"{name} is missing"
    for name in sorted(present - allowed):
        yield f"{name} does not belong to a release"
    if shared.CHECKSUMS not in present:
        return
    lines = (files / shared.CHECKSUMS).read_text().splitlines()
    listed = {name: digits for digits, _, name in (line.partition("  ") for line in lines)}
    for name in sorted(set(listed) - set(names)):
        yield f"{shared.CHECKSUMS} names {name}, which does not belong to a release"
    for name, digits in evidence.files.items():
        if listed.get(name) != digits:
            yield f"{name} does not fit {shared.CHECKSUMS}"


def _check_problems(evidence, part, architecture, system):
    where = f"`{part}` on {architecture} with {system}"
    check = evidence.checks.get((part, architecture, system))
    if check is None:
        yield f"there is no result of {where}"
        return
    if check.status != "passed":
        yield f"{where} has not passed"
        return
    for name, digits in evidence.files.items():
        if f"-{architecture}" not in name or (part == "speed" and name.endswith("-debug.tar.gz")):
            continue
        if check.files.get(name) != digits or check.programs.get(name) != evidence.programs[name]:
            yield f"{where} has not tested {name} as it is here"


def _system_problems(evidence, system):
    name = system.full_name
    run = evidence.system_runs.get(name)
    if run is None:
        yield f"there is no result of the system tests on {name}"
        return
    if not run.is_complete:
        yield f"the system tests on {name} were interrupted"
    (program,) = (digits for file, digits in evidence.programs.items()
                  if file.endswith(f"-{system.architecture}.tar.gz"))
    if any(result["program_checksum"] != program for result in run.results.values()):
        yield f"the system tests on {name} have tested another program"
    is_emulated = any(result["is_emulated"] for result in run.results.values())
    if is_emulated and system.architecture == "x86_64":
        yield f"the system tests on {name} were emulated"
    for scenario in scenarios.everything():
        if scenario.does_not_concern(system) is not None:
            continue
        result = run.results.get(scenario.identifier)
        where = f"{scenario.identifier} on {name}"
        if result is None:
            yield f"{scenario.identifier} was not run on {name}"
        elif result["status"] == "excluded" and not _is_approved(scenario.identifier, name):
            yield f"{where}: left out without approval"
        elif result["status"] not in ("passed", "excluded"):
            yield f"{where}: {result['status']}"


def _is_approved(scenario, system):
    """Whether the requester has approved leaving out this scenario, with a date for each part."""
    dates = [entry.approved for entry in exclusions.EXCLUSIONS
             if (entry.scenario, entry.system) == (scenario, system)]
    return bool(dates) and all(dates)
