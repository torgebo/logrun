"""The corner cases of the specification. Each module has a tuple `SCENARIOS`."""

import dataclasses
import importlib
import typing

MODULES = ("basic", "storage", "sessions", "interactive", "restricted", "stores",
           "repositories")


@dataclasses.dataclass(frozen=True)
class Part:
    """A function with its own preparation, evidence and expectation."""

    name: str
    run: typing.Callable


@dataclasses.dataclass(frozen=True)
class Scenario:
    identifier: str
    name: str
    checks: tuple  # Requirements, for example `001/FR-017`.
    parts: tuple
    store_disk: bool = False  # Mounts the store disk before the first part.
    packages: tuple = ()  # Names of the supplier's programs that are installed first.
    depends_on_time: bool = False
    # Measures milliseconds: runs after the others, with processors that no other machine uses.
    needs_quiet: bool = False
    machines: int = 1
    duration_s: int = 30  # Roughly, on a busy computer. Longer ones start earlier.
    # Returns the full name of another system that the scenario needs as well, or None.
    origin: typing.Callable = lambda system: None
    # Returns the reason why the scenario does not concern a system, or None.
    does_not_concern: typing.Callable = lambda system: None


def everything():
    """All scenarios in the order of their identifiers."""
    modules = [importlib.import_module(f"{__name__}.{name}") for name in MODULES]
    found = [scenario for module in modules for scenario in module.SCENARIOS]
    names = [scenario.identifier for scenario in found]
    assert len(set(names)) == len(names), "two scenarios have the same identifier"
    return sorted(found, key=lambda scenario: scenario.identifier)
