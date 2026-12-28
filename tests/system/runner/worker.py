"""Does one job in a process group of its own, so that everything in it can be ended at once."""

import contextlib
import dataclasses
import json
import multiprocessing
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import time
import traceback

from runner import compare, exclusions, machine, packages, process, remote, results, scenarios

RESULT = "result.json"
_KEPT_FOR_REPORTS = ("*.log", "store/*")


@dataclasses.dataclass(frozen=True)
class Program:
    """The file under test, as users get it."""

    path: pathlib.Path
    checksum: str
    version: str


@dataclasses.dataclass(frozen=True)
class Job:
    scenario: scenarios.Scenario
    system: object  # systems.System
    image: object  # prepare.Prepared
    program: Program
    accounts: machine.Access
    programs: packages.Configuration | None = None  # Only for NixOS.
    origin: tuple | None = None  # The system, image and program file of a second machine.


class Worker:
    """A child process that runs a function in a folder."""

    def __init__(self, function, argument, folder, limit_s):
        self.folder = folder
        folder.mkdir(parents=True)
        context = multiprocessing.get_context("fork")
        self._process = context.Process(target=_enter, args=(function, argument, folder))
        self._process.start()
        self.started_s = time.monotonic()
        self._end_s = self.started_s + limit_s

    @property
    def sentinel(self):
        """Ready when the process has ended."""
        return self._process.sentinel

    def is_late(self):
        return time.monotonic() > self._end_s

    def end(self):
        """Ends the whole group. Its number stays valid until `join`, so this hits nobody else."""
        try:
            os.killpg(self._process.pid, signal.SIGKILL)
        except ProcessLookupError:
            self._process.kill()  # It has not made its group yet.
        self._process.join()

    def log(self):
        path = self.folder / "worker.log"
        return path.read_text(errors="replace") if path.exists() else ""


def _enter(function, argument, folder):
    os.setsid()
    process.end_with_parent()
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    log = os.open(folder / "worker.log", os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
    for descriptor in (1, 2):
        os.dup2(log, descriptor)
    try:
        function(argument, folder)
    except BaseException:
        traceback.print_exc()
        sys.stderr.flush()
        os._exit(1)


def run_job(job, folder):
    """Runs one scenario on one system and leaves the result in the folder."""
    started = time.monotonic()
    result = _run(job, folder)
    result.duration_ms = round((time.monotonic() - started) * 1_000)
    new = folder / f"{RESULT}.new"
    new.write_text(json.dumps(dataclasses.asdict(result)))
    new.rename(folder / RESULT)


def read_result(folder):
    """The result of a finished job, or None if it did not leave one."""
    path = folder / RESULT
    return results.Result(**json.loads(path.read_text())) if path.exists() else None


def empty_result(job, status, reason, failure=None):
    """A result without a run, or for a run that ended without its own."""
    return results.Result(
        scenario=job.scenario.identifier,
        name=job.scenario.name,
        system=job.system.full_name,
        status=status,
        reason=reason,
        failures=[dataclasses.asdict(failure)] if failure else [],
        kernel=job.image.facts["kernel"] if job.image else "",
        is_emulated=job.system.architecture != os.uname().machine,
        program_version=job.program.version,
        program_checksum=job.program.checksum,
    )


def _run(job, folder):
    progress = results.Progress()
    guest = machine.Machine(job.system, job.image.image, folder, job.accounts)
    guest.python = job.image.facts["python"]
    try:
        progress.to("starting")
        try:
            guest.start()
            guest.wait_ready()
        except machine.NotStarted as error:
            progress.to(results.NOT_RUN)
            return empty_result(job, results.NOT_RUN, str(error))
        progress.to("preparing")
        context = compare.Context(job.scenario, guest, folder, guest.python)
        context.other_machine = lambda: _other_machine(job, folder / "origin")
        failure = _prepare(job, guest)
        if failure is not None:
            progress.to(results.FAILED)
            return empty_result(job, results.FAILED, "the preparation failed", failure)
        progress.to("checking")
        result = _check(job, context)
        progress.to(result.status)
        if result.status == results.FAILED:
            _collect_messages(guest)
        return result
    finally:
        guest.end()


@contextlib.contextmanager
def _other_machine(job, folder):
    """The second machine of a scenario, with the tool."""
    system, image, program = job.origin
    folder.mkdir()
    guest = machine.Machine(system, image.image, folder, job.accounts)
    guest.python = image.facts["python"]
    try:
        guest.start()
        guest.wait_ready()
        guest.install(program.path, program.checksum)
        yield guest
    finally:
        guest.end()


def _prepare(job, guest):
    """Returns a failure if the system or the tool does not react."""
    try:
        guest.install(job.program.path, job.program.checksum)
        if job.programs is not None:
            job.programs.install(guest)
        if job.scenario.store_disk:
            guest.make_store_disk()
    except Exception as error:
        traceback.print_exc()
        text = f"{type(error).__name__}: {error}"
        return compare.Failure("002/FR-005", "the system can be prepared", "no error", text)
    return None


def open_system(job, folder, say):
    """Starts a system as for a scenario and opens a command line for the developer."""
    guest = machine.Machine(job.system, job.image.image, folder, job.accounts)
    guest.python = job.image.facts["python"]
    try:
        guest.start()
        guest.wait_ready()
        failure = _prepare(job, guest)
        if failure is not None:
            say(f"{failure.expectation}: {failure.actual}")
        disk = f" The store disk is at {machine.STORE_FOLDER}." if job.scenario.store_disk else ""
        say(f"{job.system.full_name} with {machine.TOOL}.{disk} `exit` ends the machine.")
        # The status belongs to whatever the developer did last.
        subprocess.run(guest.login_words("root"))
    finally:
        guest.end()
    return 0


def _check(job, context):
    """Runs all parts, also after a failure, because each says something of its own."""
    failures, reasons, included = [], [], 0
    for part in job.scenario.parts:
        found = context.run_part(part)
        excluded = exclusions.find(job.scenario.identifier, part.name, job.system.full_name)
        if excluded is None:
            included += 1
            failures += found
        elif not excluded.approved:
            text = f"`{part.name}` is excluded: {excluded.reason}"
            failures.append(compare.Failure("002/SC-001", text, "approved", "not approved"))
        else:
            reasons.append(f"`{part.name}` is excluded: {excluded.reason}")
            if not found:
                reasons[-1] += ". It would pass now, so remove this exclusion"
    status = results.PASSED if included else results.EXCLUDED
    status = results.FAILED if failures else status
    reason = {results.PASSED: "", results.EXCLUDED: "; ".join(reasons)}.get(status)
    result = empty_result(job, results.NOT_RUN, "being checked")
    result.status = status
    result.reason = _count(failures) if reason is None else reason
    result.failures = [dataclasses.asdict(failure) for failure in failures]
    result.evidence = context.evidence_seen
    result.notes = context.notes + ([] if status == results.EXCLUDED else reasons)
    return result


def _count(failures):
    return "1 difference" if len(failures) == 1 else f"{len(failures)} differences"


def _collect_messages(guest):
    """The messages of the kernel are not always on the console."""
    try:
        guest.remote.run("dmesg | tail -n 300", limit_s=guest.limit("CONNECTION_ATTEMPT"))
    except (remote.ConnectionFailed, remote.CommandTimeout, OSError):
        pass  # The report then shows the console only.


def keep_messages(folder, target):
    """Copies what explains a failure to the folder of the results."""
    for pattern in _KEPT_FOR_REPORTS:
        for path in folder.glob(pattern):
            copy = target / path.relative_to(folder)
            copy.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, copy)
