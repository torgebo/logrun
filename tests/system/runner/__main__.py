"""The system tests. Started by `tests/system/run`, which describes the options."""

import argparse
import concurrent.futures
import dataclasses
import functools
import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import time

from runner import compare, coverage, downloads, exclusions, limits, places, pool, prepare
from runner import packages, results, running, scenarios, systems, worker

PASSED, FAILED, WRONG_USAGE, MISSING, INTERRUPTED = 0, 1, 2, 3, 130
say = functools.partial(print, flush=True)


class WrongUsage(Exception):
    """The developer asked for something that does not exist."""


def parse(arguments):
    parser = argparse.ArgumentParser(prog="tests/system/run", add_help=False)
    parser.add_argument("--system", action="append", default=[])
    parser.add_argument("--scenario", action="append", default=[])
    parser.add_argument("--arch", choices=systems.ARCHITECTURES, default=os.uname().machine)
    parser.add_argument("--program", type=pathlib.Path)
    parser.add_argument("--other-program", type=pathlib.Path)
    parser.add_argument("--jobs", type=int)
    for name in ("--open", "--prepare", "--list", "--self-test", "--coverage"):
        parser.add_argument(name, action="store_true")
    options = parser.parse_args(arguments)
    if options.jobs is not None and options.jobs < 1:
        parser.error("--jobs needs a number of at least 1")
    return options


def main(arguments):
    options = parse(arguments)
    if options.self_test:
        return self_test()
    if options.coverage:
        coverage.write()
        return PASSED
    try:
        chosen = systems.select(systems.read(), options.arch, options.system)
        pairs = select(scenarios.everything(), chosen, options.scenario)
        if options.open and (len(chosen) != 1 or len(options.scenario) > 1):
            raise WrongUsage("--open needs exactly one --system, and at most one --scenario")
    except (WrongUsage, systems.SystemsError) as error:
        print(error, file=sys.stderr)
        return WRONG_USAGE
    if options.list:
        return show_list(chosen, pairs)
    session = Session(options, chosen)
    try:
        return session.run(pairs)
    except KeyboardInterrupt:
        say("\nEnded with Ctrl-C. All machines were stopped.")
        return INTERRUPTED
    finally:
        session.close()


def self_test(folder=places.SYSTEM_TESTS):
    """Runs each file of tests in a process of its own, the largest one first. Half of the
    processors stay free, because some tests have time limits."""
    files = sorted((folder / "self_tests").glob("test_*.py"), key=lambda file: -file.stat().st_size)

    def run(file):
        words = [sys.executable, "-B", "-m", "unittest", f"self_tests.{file.stem}"]
        paths = os.pathsep.join([str(folder), str(places.SYSTEM_TESTS)])
        return subprocess.run(words, env={**os.environ, "PYTHONPATH": paths}, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              timeout=limits.SELF_TESTS_S_MAX)

    with concurrent.futures.ThreadPoolExecutor(max(1, pool.processors() // 2)) as executor:
        outcomes = list(executor.map(run, files))
    for file, outcome in zip(files, outcomes):
        say(f"{file.name}\n{outcome.stdout}")
    has_failed = any(outcome.returncode != 0 for outcome in outcomes)
    return PASSED if files and not has_failed else FAILED


def select(everything, chosen, names):
    """The pairs of scenario and system to run: C25 first, then the longest scenarios."""
    valid = [scenario.identifier for scenario in everything]
    for name in names:
        if name not in valid:
            raise WrongUsage(f"unknown scenario {name}. Valid are: {', '.join(valid)}")
    wanted = [entry for entry in everything if not names or entry.identifier in names]
    wanted.sort(key=lambda entry: (entry.identifier != "C25", -entry.duration_s))
    pairs = [(entry, system) for entry in wanted for system in chosen]
    pairs = [pair for pair in pairs if pair[0].does_not_concern(pair[1]) is None]
    if not pairs:
        raise WrongUsage("none of the scenarios concerns one of the systems")
    return pairs


def show_list(chosen, pairs):
    say("Systems:")
    for system in chosen:
        say(f"  {system.name:<20} {system.architecture}, kernel {system.kernel}, "
            f"{system.service_manager}, {system.file_system}, {system.c_library}")
    say("Scenarios:")
    for scenario in sorted({pair[0] for pair in pairs}, key=lambda entry: entry.identifier):
        say(f"  {scenario.identifier}  {scenario.name}")
    say("Exclusions:")
    for entry in exclusions.EXCLUSIONS:
        say(f"  {entry.scenario} `{entry.part}` on {entry.system}: {entry.reason}")
    if not exclusions.EXCLUSIONS:
        say("  none")
    return PASSED


def examine(path):
    """The file under test, with its checksum and version (FR-020)."""
    path = path.resolve()
    checksum = hashlib.sha256(path.read_bytes()).hexdigest()
    try:
        done = subprocess.run([path, "--version"], capture_output=True, text=True, timeout=10)
        version = done.stdout.strip().removeprefix("logrun ")
    except OSError:
        version = "for another architecture"
    return worker.Program(path, checksum, version)


class Session:
    """One start of the tests, with folders of its own."""

    def __init__(self, options, chosen, run_job=worker.run_job):
        self.options, self.chosen, self._run_job = options, chosen, run_job
        self.is_emulated = options.arch != os.uname().machine
        self.results, self._images, self._problems = [], {}, {}
        # For each system and group of programs.
        self._programs, self._package_problems = {}, {}
        self.started_s = time.monotonic()
        self._folder_in_use = running.RunningFolder(time.strftime("%Y%m%d-%H%M%S"))
        self.running = self._folder_in_use.path
        self.report = places.RESULTS / self.running.name
        slots = pool.machines_at_once(options.jobs, pool.free_memory_mib(), pool.processors(),
                                      is_emulated=self.is_emulated)
        self.slots, self.slots_message = slots

    def close(self):
        self._folder_in_use.close()

    @staticmethod
    def limit(name, *needed):
        """A limit from `limits.py`, or the longer one if one of the systems is emulated."""
        is_emulated = any(system.architecture != os.uname().machine for system in needed)
        return getattr(limits, f"{name}_EMULATED_S_MAX" if is_emulated else f"{name}_S_MAX")

    @staticmethod
    def _origins(pairs):
        """The other systems that scenarios need for a second machine."""
        names = {entry.origin(system) for entry, system in pairs}
        return [system for system in systems.read() if system.full_name in names]

    def run(self, pairs):
        self.prepare_systems(self._origins(pairs))
        self.prepare_packages(pairs)
        if self.options.prepare:
            problems = [*self._problems.items(), *self._package_problems.items()]
            for place, reason in problems:
                system = place if isinstance(place, systems.System) else place[0]
                say(f"FAILED   {system.full_name}: {reason}")
            return FAILED if problems else PASSED
        if self.options.open:
            return self.open(pairs[0] if self.options.scenario else (None, self.chosen[0]))
        return self.run_scenarios(pairs, examine(self.options.program))

    def prepare_systems(self, origins=()):
        self.accounts = prepare.access()
        others = [system for system in origins if system not in self.chosen]
        paths = self._download([*self.chosen, *others])
        tasks = []
        for system, image in paths.items():
            found = prepare.find(system, image, self.accounts)
            self._images[system] = found
            if found is None:
                argument = (system, image, self.accounts)
                folder = self.running / f"prepare-{system.full_name}"
                limit_s = self.limit("PREPARATION", system)
                task = pool.Task(_prepare, argument, folder, limit_s)
                tasks.append(task)
        pool.run(tasks, self.slots, self._finish_preparation)

    def _download(self, needed):
        """The image of each system. A system whose image is missing does not stop the others."""
        store = downloads.NixStore()
        store.protect_again()
        downloader = downloads.Downloader(store)
        items = {s: downloads.Item(s.full_name, (s.image,)) for s in needed if s.image}
        missing = downloader.missing(list(items.values()))
        if missing:
            say(downloads.describe(missing, len(items), "images"))
        paths = {}
        for system, item in items.items():
            try:
                found = downloader.fetch(item) if item in missing else [store.find(system.image)]
                paths[system] = found[0]
            except downloads.DownloadError as error:
                say(error)
                self._problems[system] = str(error)
        for system in needed:
            if system.image is None:
                try:
                    paths[system] = downloads.build_nixos("nixos_image", ".qcow2")
                except downloads.DownloadError as error:
                    say(error)
                    self._problems[system] = str(error)
        return paths

    def prepare_packages(self, pairs):
        """Fetches the programs that the scenarios need and the systems lack, and installs them in
        an image of their own. If that fails, only the scenarios that need it are not run."""
        items = {}
        for entry, system in pairs:
            try:
                group = self._group(entry, system)
                if group is None or (system, group) in items:
                    continue
                if system.image is None:
                    path = downloads.build_nixos("nixos_programs")
                    configuration = packages.Configuration(path, downloads.closure(path))
                    self._programs[system, group] = (self._images.get(system), configuration)
                    items[system, group] = None
                    continue
                files = packages.read(system).files_for(packages.GROUPS[group])
                items[system, group] = downloads.Item(f"{system.full_name} {group}", files)
            except (downloads.DownloadError, packages.PackagesError) as error:
                self._package_problems[system, None] = str(error)
        self._install_packages({where: item for where, item in items.items() if item is not None})
        for (system, _), reason in self._package_problems.items():
            say(f"{system.full_name}: {reason}")

    @staticmethod
    def _group(entry, system):
        """The programs that must be installed for a scenario, or None if there are none."""
        if not entry.packages:
            return None
        if system.image is None:
            return "programs"
        return packages.read(system).group_for(entry.packages)

    def _install_packages(self, items):
        downloader = downloads.Downloader(downloads.NixStore())
        missing = downloader.missing(list(items.values()))
        if missing:
            say(downloads.describe(missing, len(items), "sets of packages"))
        tasks = []
        for (system, group), item in items.items():
            image = self._images.get(system)
            if image is None:
                continue  # The reason is known already.
            try:
                files = downloader.fetch(item, is_shown=item in missing)
            except downloads.DownloadError as error:
                self._package_problems[system, group] = str(error)
                continue
            if found := prepare.find_programs(image, group, files):
                self._programs[system, group] = (found, None)
                continue
            argument = (system, image, group, files, self.accounts)
            folder = self.running / f"prepare-{system.full_name}-{group}"
            limit_s = self.limit("PREPARATION", system)
            tasks.append(pool.Task(_add_programs, argument, folder, limit_s))
        pool.run(tasks, self.slots, self._finish_programs)

    def _finish_programs(self, task, child, is_late):
        system, image, group, files, _ = task.argument
        found = prepare.find_programs(image, group, files)
        if found is None:
            text = self._keep_reason(task, child, is_late)
            self._package_problems[system, group] = f"{group} could not be installed: {text}"
        else:
            self._programs[system, group] = (found, None)
            self._say_prepared(f"{system.full_name} {group}", child)
        shutil.rmtree(task.folder, ignore_errors=True)

    def _start_from(self, entry, system):
        """The image for a scenario, and what is still to be installed there. The image is None if
        something could not be prepared."""
        try:
            group = self._group(entry, system) if entry else None
        except packages.PackagesError:
            return None, None
        if group is None:
            return self._images.get(system), None
        return self._programs.get((system, group), (None, None))

    def _problem(self, system):
        """Why a system has no image, or no programs."""
        found = [text for (other, _), text in self._package_problems.items() if other == system]
        return self._problems.get(system) or "; ".join(found) or "the image is not prepared"

    def _finish_preparation(self, task, child, is_late):
        system, image, accounts = task.argument
        self._images[system] = prepare.find(system, image, accounts)
        if self._images[system] is None:
            text = self._keep_reason(task, child, is_late)
            self._problems[system] = f"the image could not be prepared: {text}"
        else:
            self._say_prepared(system.full_name, child)
        shutil.rmtree(task.folder, ignore_errors=True)

    def _keep_reason(self, task, child, is_late):
        """Keeps all messages of a failed preparation and returns the last one."""
        worker.keep_messages(task.folder / "machine", self._folder(task.folder.name))
        worker.keep_messages(task.folder, self._folder(task.folder.name))
        return "time limit" if is_late else (child.log().strip().splitlines() or ["?"])[-1]

    @staticmethod
    def _say_prepared(name, child):
        say(f"prepared {name:<31} {time.monotonic() - child.started_s:4.0f} s")

    def _folder(self, name):
        folder = self.report / name
        folder.mkdir(parents=True, exist_ok=True)
        return folder

    def run_scenarios(self, pairs, program):
        self.program = program
        self.expected = [(entry.identifier, system.full_name) for entry, system in pairs]
        kind = "emulated" if self.is_emulated else "hardware support"
        say(f"program {program.version}, sha256 {program.checksum}, {self.options.arch}, {kind}")
        if self.slots_message:
            say(self.slots_message)
        self._folder("")
        tasks = []
        for entry, system in pairs:
            image, programs = self._start_from(entry, system)
            job = worker.Job(entry, system, image, program, self.accounts, programs)
            if job.image is None:
                self._add(worker.empty_result(job, results.NOT_RUN, self._problem(system)))
                continue
            origins = self._origins([(entry, system)])
            if origins:
                (origin,) = origins
                other = self._program_for(origin)
                if self._images.get(origin) is None or other is None:
                    what = "is not prepared" if other else "needs --other-program"
                    reason = f"{origin.full_name}, which it needs as well, {what}"
                    self._add(worker.empty_result(job, results.NOT_RUN, reason))
                    continue
                job = dataclasses.replace(job, origin=(origin, self._images[origin], other))
            folder = self.running / f"{entry.identifier}-{system.full_name}"
            limit_s = self.limit("SCENARIO", system, *origins)
            tasks.append(pool.Task(self._run_job, job, folder, limit_s, entry.machines))
        quiet = [task for task in tasks if task.argument.scenario.needs_quiet]
        try:
            pool.run([task for task in tasks if task not in quiet], self.slots,
                     self._finish_scenario)
            pool.run(quiet, pool.quiet_machines(self.slots, pool.processors()),
                     self._finish_scenario)
        except KeyboardInterrupt:
            self._add_not_run([task.argument for task in tasks])
            self._finish()
            raise
        return self._finish()

    def _program_for(self, origin):
        """The program for the second system of a scenario, or None if it is missing."""
        if origin.architecture == self.options.arch:
            return self.program
        path = self.options.other_program
        return examine(path) if path else None

    def open(self, pair):
        """Starts one system and gives the developer a command line in it (FR-006)."""
        entry, system = pair
        image, programs = self._start_from(entry, system)
        if image is None:
            say(self._problem(system))
            return FAILED
        entry = entry or scenarios.Scenario("", "", (), ())
        program = examine(self.options.program)
        job = worker.Job(entry, system, image, program, self.accounts, programs)
        return worker.open_system(job, self.running / "open", say)

    def _add_not_run(self, jobs):
        done = {(result.scenario, result.system) for result in self.results}
        for job in jobs:
            if (job.scenario.identifier, job.system.full_name) not in done:
                self.results.append(worker.empty_result(job, results.NOT_RUN, "Ctrl-C"))

    def _finish_scenario(self, task, child, is_late):
        job, limit_s = task.argument, task.limit_s
        result = worker.read_result(task.folder)
        if result is None or is_late:
            text = f"still running after {limit_s} s" if is_late else "it ended without a result"
            requirement = "002/FR-007" if is_late else "002/FR-005"
            failure = compare.Failure(requirement, "the scenario comes to an end", "yes", text)
            result = worker.empty_result(job, results.FAILED, text, failure)
            result.duration_ms = round((time.monotonic() - child.started_s) * 1_000)
        if result.status not in (results.PASSED, results.EXCLUDED):
            folder = self._folder(task.folder.name)
            worker.keep_messages(task.folder, folder)
            result.folder = str(folder.relative_to(places.PROJECT))
        shutil.rmtree(task.folder, ignore_errors=True)
        self._add(result)

    def _add(self, result):
        self.results.append(result)
        say(results.line(result))
        for line in results.details(result):
            say(line)
        self._write(is_complete=False)

    def _write(self, *, is_complete):
        program = {"version": self.program.version, "checksum": self.program.checksum}
        program["architecture"] = self.options.arch
        results.write(self.report, program, self.results, is_complete=is_complete)

    def _finish(self):
        self._write(is_complete=True)
        results.delete_old(places.RESULTS)
        say("")
        for line in results.table(self.results):
            say(line)
        say(results.summary(self.results, time.monotonic() - self.started_s))
        say(f"Results: {(self.report / 'results.json').relative_to(places.PROJECT)}")
        return results.exit_status(self.expected, self.results)


def _prepare(argument, folder):
    prepare.prepare(*argument, folder)


def _add_programs(argument, folder):
    prepare.add_programs(*argument, folder)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
