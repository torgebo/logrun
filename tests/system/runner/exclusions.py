"""Parts of scenarios that cannot run on a system. The requester approves each one."""

import dataclasses


@dataclasses.dataclass(frozen=True)
class Exclusion:
    scenario: str
    part: str
    system: str  # The full name, with the architecture unless it is x86_64.
    reason: str
    approved: str | None  # The date on which the requester agreed. Without it, the run fails.


_OLD_CLIENT = "the supplier's sqlite3 3.26 cannot open the store. The README asks for 3.37"

EXCLUSIONS: tuple[Exclusion, ...] = (
    Exclusion("C22", "failed runs", "almalinux-8", _OLD_CLIENT, "2026-12-28"),
    Exclusion("C22", "output, arguments and deletion", "almalinux-8", _OLD_CLIENT, "2026-12-28"),
    Exclusion("C22", "runs of a commit", "almalinux-8", _OLD_CLIENT, "2026-12-28"),
    Exclusion("C22", "environments", "almalinux-8", _OLD_CLIENT, "2026-12-30"),
)


def find(scenario, part, system, exclusions=None):
    """The exclusion for exactly this combination, or None."""
    listed = EXCLUSIONS if exclusions is None else exclusions
    key = (scenario, part, system)
    found = [entry for entry in listed if (entry.scenario, entry.part, entry.system) == key]
    if len(found) > 1:
        raise ValueError(f"{key} is excluded more than once")
    return found[0] if found else None
