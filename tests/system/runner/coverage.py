"""The overview of requirements: which scenario checks which one (FR-016)."""

import re

from runner import compare, exclusions, places, scenarios

FILE = places.SYSTEM_TESTS / "COVERAGE.md"
SPECIFICATIONS = {
    "001": places.PROJECT / "specs" / "001-command-capture" / "spec.md",
    "003": places.PROJECT / "specs" / "003-drop-glibc" / "spec.md",
    "004": places.PROJECT / "specs" / "004-git-commit-history" / "spec.md",
    "006": places.PROJECT / "specs" / "006-record-environment" / "spec.md",
    "008": places.PROJECT / "specs" / "008-pass-on-signals" / "spec.md",
}
# Only these requirements of spec 003 are about the program. The others are about its development.
LAST_OF_003 = 9
# The table of corner cases in the specification of the system tests says what each one checks.
CORNER_CASES = places.PROJECT / "specs" / "002-linux-system-tests" / "spec.md"
_CORNER_CASE = re.compile(r"^\| (C\d\d) \|.*\| ([^|]+) \|$", re.MULTILINE)
_CHECKED = re.compile(r"(00\d)/|FR-(\d{3})(?: to FR-(\d{3}))?")
_REQUIREMENT = re.compile(r"^- \*\*FR-(\d{3})\*\*: ", re.MULTILINE)

NOT_CHECKED = {
    "001/FR-008": "Waiting for background output hardly depends on the system. "
                  "Checked by `tests/signals.rs` and `tests/limits.rs`.",
    "001/FR-011": "Settings hardly depend on the system. Checked by the unit tests of "
                  "`src/settings.rs`.",
    "001/FR-016": "Cutting long output hardly depends on the system. Checked by `tests/limits.rs`.",
    "003/FR-005": "A check of the build, not of the running program. `tests/portability.rs`.",
    "003/FR-009": "The version with glibc was never published and does not start on several of the "
                  "systems. Spec 003 has checked this with 202 runs.",
    "004/FR-004": "The order of the steps does not depend on the system. `tests/git.rs`.",
    "004/FR-006": "What is recorded does not depend on the system. `tests/git.rs` searches the "
                  "whole store.",
    "004/FR-011": "Limits of the program itself. `tests/limits.rs` and `tests/performance.rs`.",
    "004/FR-014": "The store is the same file on all systems. `tests/shared_store.rs`.",
    "004/FR-018": "Reading the arguments does not depend on the system. `src/invocation.rs` and "
                  "`tests/forwarding.rs`.",
    "004/FR-019": "The same. `src/invocation.rs` and `tests/forwarding.rs`.",
    "004/FR-020": "The same. `src/invocation.rs` compares all short command lines.",
    "004/FR-021": "The documentation is the same for all systems. `tests/limits.rs` compares it "
                  "with the program.",
    "006/FR-003": "The layout is the same on all systems. `tests/store_contract.rs`.",
    "006/FR-004": "Limits of the program itself. `tests/environment.rs` stores the largest "
                  "environments, and `tests/storage_faults.rs` lets each step fail.",
    "006/FR-006": "The order of the steps does not depend on the system. `tests/environment.rs`.",
    "006/FR-009": "Messages are the same on all systems. `tests/environment.rs` searches them.",
    "006/FR-010": "The documentation is the same for all systems. `src/invocation.rs` compares the "
                  "help text with the contract.",
    "006/FR-014": "Reading the arguments does not depend on the system. `src/invocation.rs` and "
                  "`tests/forwarding.rs`.",
    "006/FR-015": "The same. `src/invocation.rs` compares all short command lines.",
    "006/FR-016": "The store is the same file on all systems. `tests/environment.rs` and "
                  "`tests/shared_store.rs`.",
    "006/FR-018": "The same. `tests/shared_store.rs`.",
    "006/FR-020": "Limits of the program itself. `tests/limits.rs`.",
    "008/FR-007": "Needs a fault in the tool. `tests/storage_faults.rs` causes them.",
    "008/FR-008": "The order of the steps does not depend on the system. `tests/signals.rs`.",
    "008/FR-010": "Limits of the program itself. `tests/performance.rs` and `tests/limits.rs`. "
                  "All other scenarios check that output and record stay the same.",
    "008/FR-011": "The documentation is the same for all systems. `tests/limits.rs` compares "
                  "README and contract.",
    "008/FR-012": "The same.",
    "008/FR-013": "The documentation is the same for all systems. Checked by review.",
}


def requirements():
    """All requirements that the scenarios have to cover, in order."""
    found = []
    for name, path in SPECIFICATIONS.items():
        numbers = sorted(set(_REQUIREMENT.findall(path.read_text())))
        assert numbers, f"{path} has no requirements"
        if name == "003":
            numbers = [number for number in numbers if int(number) <= LAST_OF_003]
        found += [f"{name}/FR-{number}" for number in numbers]
    return found


def specified():
    """For each corner case of the specification, the requirements that it has to check."""
    found = {}
    for identifier, cell in _CORNER_CASE.findall(CORNER_CASES.read_text()):
        name, listed = None, []
        for other, first, last in _CHECKED.findall(cell):
            name = other or name
            if first:
                numbers = range(int(first), int(last or first) + 1)
                listed += [f"{name}/FR-{number:03}" for number in numbers]
        found[identifier] = tuple(listed)
    return found


def still_open(everything):
    """Corner cases without a scenario."""
    done = {scenario.identifier for scenario in everything}
    return [identifier for identifier in specified() if identifier not in done]


def checked(everything):
    """For each requirement, the scenarios that say that they check it."""
    found = {}
    for scenario in everything:
        for requirement in scenario.checks:
            found.setdefault(requirement, []).append(scenario.identifier)
    return found


def problems(everything, required, not_checked):
    """What is wrong with the overview, as text. Empty if every requirement has its place."""
    found, corner_cases = checked(everything), specified()
    texts = [f"unknown requirement {name}" for name in {*found, *not_checked} - set(required)]
    for scenario in everything:
        for name in corner_cases.get(scenario.identifier, ()):
            if name not in scenario.checks:
                texts.append(f"{scenario.identifier} does not check {name}")
    for identifier in still_open(everything):
        for name in corner_cases[identifier]:
            found.setdefault(name, []).append(identifier)
    for name in required:
        if name in found and name in not_checked:
            texts.append(f"{name} is checked and also listed as not checked")
        if name not in found and name not in not_checked:
            texts.append(f"{name} is neither checked nor listed with a reason")
    return sorted(texts)


def text(everything, listed=None):
    """The contents of `COVERAGE.md`."""
    listed = exclusions.EXCLUSIONS if listed is None else listed
    found = checked(everything)
    lines = ["# System Tests: Requirements and Scenarios", ""]
    lines += ["Created by `tests/system/run --coverage`. Do not edit.", ""]
    lines += ["## Requirements", "", "| Requirement | Checked by |", "|-------------|------------|"]
    for name in requirements():
        cell = ", ".join(found.get(name, [])) or NOT_CHECKED.get(name, "**Open**")
        lines.append(f"| {name} | {cell} |")
    lines += ["", "Every scenario that compares a command with a direct run also checks "
              f"{', '.join(compare.DEFAULT_CHECKS)}.", ""]
    lines += ["## Scenarios", "", "| Scenario | Parts |", "|----------|-------|"]
    for scenario in everything:
        parts = ", ".join(part.name for part in scenario.parts)
        lines.append(f"| {scenario.identifier} {scenario.name} | {parts} |")
    for identifier in still_open(everything):
        lines.append(f"| {identifier} | **Open** |")
    lines += ["", "## Exclusions", ""]
    if not listed:
        return "\n".join([*lines, "None.", ""])
    lines += ["| Scenario | Part | System | Reason | Approved |"]
    lines += ["|----------|------|--------|--------|----------|"]
    for entry in listed:
        cells = (entry.scenario, entry.part, entry.system, entry.reason, entry.approved or "**no**")
        lines.append(f"| {' | '.join(cells)} |")
    return "\n".join([*lines, ""])


def write():
    FILE.write_text(text(scenarios.everything()))
