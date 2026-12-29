"""Runs jobs at the same time, as many as the computer can take."""

import dataclasses
import multiprocessing.connection
import os
import pathlib
import typing

from runner import limits, worker


@dataclasses.dataclass(frozen=True)
class Task:
    """A function that runs in a process of its own, with a folder of its own."""

    function: typing.Callable
    argument: object
    folder: pathlib.Path
    limit_s: float
    machines: int = 1


def free_memory_mib():
    with open("/proc/meminfo") as file:
        found = [line.split()[1] for line in file if line.startswith("MemAvailable:")]
    return int(found[0]) // 1_024


def machines_at_once(wanted, free_mib, processors, *, is_emulated=False):
    """Returns the number, and a message if memory is the reason for fewer."""
    if is_emulated:
        processors = max(1, processors // limits.MACHINE_PROCESSORS)
    possible = min(processors, limits.MACHINES_MAX, wanted or limits.MACHINES_MAX)
    by_memory = max(1, free_mib // limits.FREE_MEMORY_PER_MACHINE_MIB)
    if by_memory >= possible:
        return possible, ""
    text = f"Only {by_memory} instead of {possible} machines run at once, "
    return by_memory, text + f"because {free_mib / 1_024:.0f} GB of memory are free."


def quiet_machines(slots, processors):
    """How many of the machines have a processor of the computer for each of their own."""
    return min(slots, max(1, processors // limits.MACHINE_PROCESSORS))


def run(tasks, slots, finish):
    """Runs all tasks in their order. Calls `finish(task, worker, is_late)` after each one.

    Whatever happens, no process is left when this returns, also after Ctrl-C.
    """
    assert slots >= 1
    pending, running = list(tasks), {}
    try:
        while pending or running:
            _start(pending, running, slots)
            sentinels = {child.sentinel: child for child in running}
            ready = multiprocessing.connection.wait(sentinels, limits.POLL_PAUSE_S)
            done = {sentinels[sentinel] for sentinel in ready}
            late = {child for child in running if child.is_late()} - done
            for child in done | late:
                child.end()
                finish(running.pop(child), child, child in late)
    finally:
        for child in running:
            child.end()


def _start(pending, running, slots):
    """Starts tasks as long as there is room. One that needs more room does not stop the others."""
    used = sum(min(task.machines, slots) for task in running.values())
    for task in list(pending):
        needed = min(task.machines, slots)
        if used + needed <= slots:
            pending.remove(task)
            child = worker.Worker(task.function, task.argument, task.folder, task.limit_s)
            running[child] = task
            used += needed


def processors():
    return len(os.sched_getaffinity(0))
