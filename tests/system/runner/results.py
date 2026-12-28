"""Results of the scenarios: status, report on the screen, and files."""

import dataclasses
import json
import shutil

from runner import limits

PASSED, FAILED, NOT_RUN, EXCLUDED = "passed", "failed", "not run", "excluded"
FINAL = (PASSED, FAILED, NOT_RUN, EXCLUDED)
_NEXT = {
    "waiting": ("starting", NOT_RUN, EXCLUDED),
    "starting": ("preparing", NOT_RUN, FAILED),
    "preparing": ("checking", FAILED),
    "checking": (PASSED, FAILED, EXCLUDED),
}
_IN_TABLE = {PASSED: "ok", FAILED: "FAILED", NOT_RUN: "not run", EXCLUDED: "excl."}


class Progress:
    """The state of one scenario on one system. After a final state, nothing can change it."""

    def __init__(self):
        self.state = "waiting"

    def to(self, state):
        if state not in _NEXT.get(self.state, ()):
            raise ValueError(f"a scenario cannot go from `{self.state}` to `{state}`")
        self.state = state


@dataclasses.dataclass
class Result:
    scenario: str
    name: str
    system: str
    status: str
    reason: str = ""
    failures: list = dataclasses.field(default_factory=list)  # Of `compare.Failure` as `dict`.
    evidence: list = dataclasses.field(default_factory=list)
    notes: list = dataclasses.field(default_factory=list)
    kernel: str = ""
    is_emulated: bool = False
    program_version: str = ""
    program_checksum: str = ""
    duration_ms: int = 0
    folder: str = ""

    def __post_init__(self):
        assert self.status in FINAL
        assert self.status == PASSED or self.reason, "a result other than `passed` needs a reason"
        if self.status == FAILED:
            assert self.failures, "a failure needs a requirement, what was expected, and the result"


def line(result):
    text = f"{result.status.upper():<8} {result.scenario} {result.name:<26} {result.system:<22}"
    if result.status == EXCLUDED:
        return f"{text} {result.reason}"
    text += f" {result.duration_ms / 1_000:4.0f} s"
    return text + ("  emulated" if result.is_emulated else "")


def details(result):
    """What a developer needs to find the cause (FR-006)."""
    lines = [f"note: {note}" for note in result.notes]
    if result.status in (FAILED, NOT_RUN):
        lines.append(result.reason)
    for failure in result.failures:
        lines.append(f"{failure['requirement']}: {failure['expectation']}")
        lines.append(f"  expected {failure['expected']}")
        lines.append(f"  actual   {failure['actual']}")
    if result.folder:
        lines.append(result.folder)
    return [f"{'':9}{part}" for text in lines for part in text.splitlines()]


def table(results):
    """One row for each system, one column for each scenario."""
    columns = sorted({result.scenario for result in results})
    rows = list(dict.fromkeys(result.system for result in results))
    status = {(result.system, result.scenario): result.status for result in results}
    lines = [" " * 23 + "".join(f"{column:<8}" for column in columns).rstrip()]
    for row in rows:
        cells = [_IN_TABLE.get(status.get((row, column)), "-") for column in columns]
        lines.append(f"{row:<23}" + "".join(f"{cell:<8}" for cell in cells).rstrip())
    return lines


def summary(results, duration_s):
    good = sum(result.status in (PASSED, EXCLUDED) for result in results)
    minutes, seconds = divmod(round(duration_s), 60)
    time = f"{minutes} min {seconds} s" if minutes else f"{seconds} s"
    return f"{good} of {len(results)} scenarios without failure in {time}"


def exit_status(expected, results):
    """0 only if every expected scenario has a good result. A missing result is a failure."""
    good = {(r.scenario, r.system) for r in results if r.status in (PASSED, EXCLUDED)}
    return 0 if expected and set(expected) == good else 1


def write(folder, program, results, *, is_complete):
    """All results of a run in one file. Written after each scenario, so nothing is lost."""
    content = {
        "program": program,
        "is_complete": is_complete,
        "results": [dataclasses.asdict(result) for result in results],
    }
    new = folder / "results.json.new"
    new.write_text(json.dumps(content, indent=1) + "\n")
    new.rename(folder / "results.json")


def delete_old(folder, kept_max=limits.KEPT_RUNS_MAX):
    """Deletes the oldest runs. The names of their folders start with the time."""
    runs = sorted(path for path in folder.iterdir() if path.is_dir()) if folder.exists() else []
    for old in runs[: max(0, len(runs) - kept_max)]:
        shutil.rmtree(old)
