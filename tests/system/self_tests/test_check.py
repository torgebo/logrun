import hashlib
import os
import shutil
import subprocess
import tarfile
import time

from runner import limits, places
from self_tests import RunnerTest

CHECK = places.PROJECT / "tests" / "check"
PASSED = """\
     Running tests/limits.rs (target/debug/limits-1)
test one ... ok
test two ... ignored, measures a release build
test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s
     Running tests/helper.rs (target/debug/helper-1)
check first ... ok
all 1 checks passed
"""
FAILED = """\
     Running tests/limits.rs (target/debug/limits-1)
test one ... ok
test module::two ... FAILED

failures:

---- module::two stdout ----
thread 'module::two' panicked at tests/limits.rs:7:5:
assertion `left == right` failed
  left: 1
 right: 2


failures:
    module::two

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s
error: test failed, to rerun pass `--test limits`
"""


class PretendedTest(RunnerTest):
    """`tests/check` with pretended programs, which note how they were called. Their answers come
    from files, so nothing is built and no container is started."""

    def setUp(self):
        super().setUp()
        self.programs = self.folder / "programs"
        self.programs.mkdir()
        self.calls = self.folder / "calls"
        self.calls.touch()
        self.results = self.folder / "results"
        self.script = CHECK
        self.pretend("cargo", PASSED)
        self.pretend("podman")

    def prepare_project(self):
        """A project with `tests/check` and nothing else but pretended programs and scripts."""
        project = self.folder / "project"
        (project / "tests" / "system").mkdir(parents=True)
        self.script = project / "tests" / "check"
        shutil.copy(CHECK, self.script)
        for name in ("shellcheck", "actionlint", "zizmor", "run"):
            self.pretend(name)
        shutil.move(self.programs / "run", project / "tests" / "system" / "run")
        (self.programs / "bin").symlink_to(self.programs)
        provide = project / "tests" / "system" / "provide"
        provide.write_text(f"#!/bin/sh\necho '{self.programs}'\n")
        provide.chmod(0o755)
        (project / "notes").write_text("not a script\n#!/bin/sh\n")
        subprocess.run(["git", "init", "-q", project], check=True)
        return project

    def pretend(self, name, output="", status=0, when="*"):
        """A program that prints the output and ends with the status if its arguments match, and
        passes with the usual output otherwise."""
        (self.folder / f"{name}.txt").write_text(output)
        (self.folder / f"{name}.usual.txt").write_text(PASSED if name == "cargo" else "")
        program = self.programs / name
        program.write_text(f"""#!/bin/sh
echo "{name} $*" >>"{self.calls}"
case "$*" in
    {when}) cat "{self.folder}/{name}.txt"; exit {status} ;;
    *) cat "{self.folder}/{name}.usual.txt" ;;
esac
""")
        program.chmod(0o755)

    def check(self, *parts, status, **changed):
        environment = {"PATH": f"{self.programs}:/usr/bin:/bin", "CHECK_RESULTS": str(self.results)}
        start = time.monotonic()
        done = subprocess.run([self.script, *parts], env={**environment, **changed}, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertLess(time.monotonic() - start, limits.CHECKS_S_MAX)
        self.assertEqual(done.returncode, status, done.stdout)
        return done.stdout

    def called(self, word):
        return [line for line in self.calls.read_text().splitlines() if word in line]


class CheckTest(PretendedTest):
    """The parts for every change."""

    def test_everything_passes(self):
        """Goal: a correct change gets one line for each part, and nothing runs twice (FR-004).
        Method: two parts whose commands all pass."""
        output = self.check("style", "tests", status=0)
        self.assertRegex(output, r"(?m)^style +passed +\d+ s ")
        self.assertRegex(output, r"(?m)^tests +passed +\d+ s ")
        self.assertNotIn("\nFailed:\n", output)
        calls = self.calls.read_text().splitlines()
        self.assertEqual(len(calls), len(set(calls)), calls)
        self.assertEqual(len(self.called("clippy")), 2)
        self.assertEqual(len(self.called("--features fault_injection -- -D warnings")), 1)
        # 007/FR-020: a fault is reported differently in builds with and without additional checks.
        releases = [call for call in self.called("cargo test") if "--release" in call]
        self.assertEqual(len([call for call in releases if "--test portability" in call]), 1)
        self.assertEqual(len([call for call in releases if "storage_faults assertion" in call]), 1)

    def test_a_failure_does_not_stop_the_other_parts(self):
        """Goal: one run shows everything that is wrong. Method: the first command of the first
        part fails, and everything after it still runs."""
        self.pretend("cargo", "Diff in src/run.rs:7:\n", 1, when="fmt*")
        output = self.check("style", "tests", status=1)
        self.assertRegex(output, r"(?m)^style +FAILED ")
        self.assertRegex(output, r"(?m)^tests +passed ")
        self.assertIn("\n  style: cargo fmt --check: status 1\n", output)
        self.assertIn("\n    Diff in src/run.rs:7:\n", output)
        self.assertEqual(len(self.called("fmt")), 1)
        self.assertEqual(len(self.called("clippy")), 2)

    def test_a_failed_test_is_named(self):
        """Goal: the summary names the test, and the output above it says what was expected and what
        happened (FR-002). Method: one failed test."""
        self.pretend("cargo", FAILED, 101, when="*fault_injection")
        output = self.check("tests", status=1)
        summary = output[output.rindex("\nFailed:\n"):]
        self.assertIn("\n  tests: tests/limits.rs: module::two\n", summary)
        self.assertEqual(summary.count("module::two"), 1)
        self.assertIn(" right: 2\n", output)
        self.assertRegex(output, r"(?m)^tests +FAILED +\d+ s +5 passed, 1 failed, 2 left out$")

    def test_programs_that_tests_miss_are_named(self):
        """Goal: User Story 1, scenario 3. Method: the message of `require` in two tests."""
        reason = "not run: the program 'htop' is not installed"
        self.pretend("cargo", f"{reason}\n{reason}\n{FAILED}", 101, when="*fault_injection")
        output = self.check("tests", status=1)
        self.assertEqual(output[output.rindex("\nFailed:\n"):].count(f"\n    {reason}\n"), 1)

    def test_tests_without_a_result_are_named(self):
        """Goal: a crash is not mistaken for a success. Method: a test program that ends in the
        middle, once with the usual harness and once with the one of `helper.rs`."""
        crash = "     Running tests/git.rs (target/debug/git-1)\ntest one ... ok\n"
        self.pretend("cargo", crash, 101, when="*fault_injection")
        self.assertIn("\n  tests: tests/git.rs: ended without a result\n",
                      self.check("tests", status=1))
        crash = "     Running tests/helper.rs (target/debug/helper-1)\ncheck one ... ok\n" \
                "check two ... thread 'main' panicked at tests/helper.rs:7:5:\n"
        self.pretend("cargo", crash, 101, when="*fault_injection")
        self.assertIn("\n  tests: tests/helper.rs: two\n", self.check("tests", status=1))
        self.pretend("cargo", crash, 0, when="*fault_injection")
        self.check("tests", status=1)

    def test_a_compiler_error_is_shown(self):
        """Goal: the reason is in the summary even if no test ran. Method: a warning that counts as
        an error."""
        self.pretend("cargo", "error: unused variable: `x`\n --> src/run.rs:7:9\n", 101,
                     when="clippy*")
        output = self.check("style", status=1)
        self.assertIn("\n    error: unused variable: `x`\n", output[output.rindex("\nFailed:\n"):])

    def test_tests_that_are_left_out_are_counted(self):
        """Goal: nobody has to search for tests that did not run, and new ones are failures
        (FR-003). Method: one with a known reason, one with another, and one without any."""
        output = self.check("tests", status=0)
        self.assertIn("\n  tests: 3 left out: measures a release build\n", output)
        for reason in ("ignored, too slow", "ignored"):
            text = PASSED.replace("ignored, measures a release build", reason)
            self.pretend("cargo", text, when="*fault_injection")
            output = self.check("tests", status=1)
            self.assertRegex(output, r"\n  tests: 1 left out without approval: (too|no) ")

    def test_missing_programs_are_named(self):
        """Goal: the developer knows what to install. Method: neither Cargo nor podman."""
        (self.programs / "cargo").unlink()
        (self.programs / "podman").unlink()
        path = self.folder / "few"
        path.mkdir()
        for name in ("dirname", "uname", "date", "cat", "tee", "awk", "sed", "mkdir", "rm", "head",
                     "nproc", "lscpu", "timeout", "sh", "cut", "grep", "sort", "uniq", "env"):
            (path / name).symlink_to(f"/usr/bin/{name}")
        output = self.check("style", "alpine", status=1, PATH=str(path))
        self.assertIn("\n  style: not run: the program 'cargo' is not installed\n", output)
        self.assertIn("\n  alpine: not run: the program 'podman' is not installed\n", output)
        self.assertIn("htop: not installed", output)

    def test_wrong_usage_is_refused_at_once(self):
        """Goal: a typing mistake does not cost the time of the parts before it. Method: an unknown
        part after a correct one."""
        output = self.check("style", "typo", status=2)
        self.assertIn("typo", output)
        self.assertEqual(self.calls.read_text(), "")
        self.assertIn("Usage: tests/check", self.check("--help", status=0))
        self.assertEqual(self.calls.read_text(), "")

    def test_the_system_is_described(self):
        """Goal: a result says where it comes from (FR-006, FR-023). Method: look for the kind of
        processor, the system, and the versions of a few programs."""
        output = self.check("tests", status=0)
        self.assertRegex(output, r"(?m)^System: .+, Linux \d+\.\d+.*, (x86_64|aarch64)$")
        self.assertRegex(output, r"(?m)^Processor: .+, \d+ at once$")
        self.assertRegex(output, r"(?m)^  bash: .*version \d")

    def test_the_summary_appears_on_the_page_of_the_run(self):
        """Goal: the result can be read at the change (FR-002). Method: the file that GitHub
        provides for this. It must be added to, not replaced."""
        page = self.folder / "page"
        page.write_text("before\n")
        self.pretend("cargo", FAILED, 101, when="*fault_injection")
        self.check("tests", status=1, GITHUB_STEP_SUMMARY=str(page))
        text = page.read_text()
        self.assertTrue(text.startswith("before\n```text\n"))
        self.assertTrue(text.endswith("\n```\n"))
        self.assertIn("tests/limits.rs: module::two", text)

    def test_settings_of_the_developer_do_not_matter(self):
        """Goal: the program that Cargo builds is tested, and for this computer. Method: settings
        that would choose others."""
        cargo = self.programs / "cargo"
        cargo.write_text(f"#!/bin/sh\nenv | grep -E '^(LOGRUN|CARGO)_' >>{self.calls}\n")
        self.check("style", status=0, LOGRUN_TEST_PROGRAM="/bin/true")
        settings = set(self.calls.read_text().splitlines())
        machine = subprocess.run(["uname", "-m"], capture_output=True, text=True).stdout.strip()
        self.assertEqual(settings, {f"CARGO_BUILD_TARGET={machine}-unknown-linux-musl"})

    def test_alpine_runs_the_same_tests(self):
        """Goal: FR-005: the container gets the same command as this computer, and a failure in it
        is named here. Method: look at the call, then let a test in the container fail."""
        output = self.check("alpine", status=0)
        build, run = self.called("podman")
        self.assertEqual(build, "podman build -t logrun-alpine tests/alpine")
        project = places.PROJECT
        self.assertEqual(run, "podman run --rm --userns=keep-id --shm-size=4g "
                         f"-v {project}:{project} -w {project} "
                         f"-e CARGO_TARGET_DIR={project}/target/alpine "
                         f"-e CHECK_RESULTS={self.results}/alpine "
                         "logrun-alpine sh -c tests/check tests; exit $?")
        self.assertRegex(output, r"(?m)^alpine +passed ")
        self.pretend("podman", FAILED, 1, when="run*")
        output = self.check("alpine", status=1)
        self.assertIn("\n  alpine: tests/limits.rs: module::two\n", output)

    def test_no_container_is_started_after_a_failed_build(self):
        """Goal: an older container is never mistaken for the present one. Method: the build
        fails."""
        self.pretend("podman", "no such image\n", 125, when="build*")
        output = self.check("alpine", status=1)
        self.assertEqual(len(self.called("podman")), 1)
        self.assertIn("\n  alpine: podman build -t logrun-alpine tests/alpine: status 125\n",
                      output)
        self.assertIn("\n    no such image\n", output)

    def test_scripts_and_workflows_are_checked(self):
        """Goal: FR-005: mistakes are found before a push. Method: a project with two scripts and a
        text that only contains the first line of one."""
        self.prepare_project()
        self.pretend("actionlint", "check.yml:7:3: unknown key\n", 1)
        output = self.check("tools", status=1)
        self.assertEqual(self.called("shellcheck"),
                         ["shellcheck tests/check tests/system/provide tests/system/run"])
        self.assertIn("\n  tools: ", output)
        self.assertIn("/actionlint: status 1\n    check.yml:7:3: unknown key\n", output)
        self.assertEqual(self.called("zizmor"),
                         ["zizmor --offline --no-progress .github/workflows"])
        self.assertEqual(self.called("run --self-test"), ["run --self-test"])

    def test_failed_self_tests_are_named(self):
        """Goal: the summary names these tests as well, and counts them correctly. Method: the
        output of three files, of which two have failures."""
        project = self.prepare_project()
        text = "FAIL: test_one (self_tests.test_run.RunTest.test_one)\nRan 9 tests in 0.1s\n" \
               "Ran 4 tests in 0.1s\nERROR: test_two (x)\nFAIL: test_three (x)\nRan 5 tests in 1s\n"
        run = project / "tests" / "system" / "run"
        run.write_text(f"#!/bin/sh\ncat <<'END'\n{text}END\nexit 1\n")
        output = self.check("tools", status=1)
        for name in ("test_one", "test_two", "test_three"):
            self.assertIn(f"\n  tools: self-test {name}\n", output)
        self.assertRegex(output, r"(?m)^tools +FAILED .* 15 passed, 3 failed, 0 left out$")

    def test_tools_need_nix(self):
        """Goal: a missing Nix is a failure with a reason. Method: a script that cannot provide
        anything."""
        project = self.prepare_project()
        (project / "tests" / "system" / "provide").write_text("#!/bin/sh\nexit 3\n")
        output = self.check("tools", status=1)
        self.assertIn("\n  tools: the tools could not be provided by Nix\n", output)
        self.assertEqual(self.called("shellcheck"), [])


class FinishedTest(PretendedTest):
    """The parts of `tests/check` that test the files of a release."""

    def setUp(self):
        super().setUp()
        self.files = self.folder / "files"
        self.files.mkdir()
        self.platform = os.uname().machine
        self.names, sums = {}, ""
        for kind in ("", "-debug"):
            for platform in ("x86_64", "aarch64"):
                name = f"logrun-0.1.0-linux-{platform}{kind}"
                source = self.folder / name
                source.mkdir()
                (source / "logrun").write_text(f"the program {name}")
                with tarfile.open(self.files / f"{name}.tar.gz", "w:gz") as archive:
                    archive.add(source, arcname=name)
                sums += f"{self.checksum(self.files / f'{name}.tar.gz')}  {name}.tar.gz\n"
                if platform == self.platform:
                    self.names[kind] = name
        (self.files / "SHA256SUMS").write_text(sums)

    @staticmethod
    def checksum(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def result(self):
        """The file for `release/publish`, as pairs."""
        lines = (self.results / "result.txt").read_text().splitlines()
        return [tuple(line.split(": ", 1)) for line in lines]

    def test_both_finished_files_are_tested(self):
        """Goal: FR-009, FR-020: the program and the debug build for this computer go through all
        tests, and the result names them. Method: look at the calls and at the result."""
        cargo = self.programs / "cargo"
        cargo.write_text(f"""#!/bin/sh
echo "cargo $*: $(cat "$LOGRUN_TEST_PROGRAM")" >>"{self.calls}"
cat "{self.folder}/cargo.usual.txt"
""")
        output = self.check("finished", self.files, status=0)
        program, debug = self.called("cargo")
        self.assertIn(" test --locked --no-fail-fast --release: the program ", program)
        self.assertTrue(program.endswith(self.names[""]))
        self.assertIn(" test --locked --no-fail-fast: the program ", debug)
        self.assertTrue(debug.endswith(self.names["-debug"]))
        self.assertRegex(output, r"(?m)^finished +passed ")
        found = self.result()
        for expected in [("part", "finished"), ("architecture", self.platform),
                         ("status", "passed")]:
            self.assertIn(expected, found)
        self.assertRegex(dict(found)["system"], r"^\w+")
        self.assertRegex(dict(found)["processor"], r"^\w+")
        for name in self.names.values():
            for kind, path in [("file", self.files / f"{name}.tar.gz"),
                               ("program", self.folder / name / "logrun")]:
                line = f"{self.checksum(path)}  {name}.tar.gz"
                self.assertIn((kind, line), found)
                self.assertIn(line, output)

    def test_a_failure_is_in_the_result(self):
        """Goal: `release/publish` sees it. Method: a failed test with the debug build."""
        self.pretend("cargo", FAILED, 101, when="*--no-fail-fast")
        output = self.check("finished", self.files, status=1)
        self.assertIn("\n  finished: tests/limits.rs: module::two\n", output)
        self.assertIn(("status", "FAILED"), self.result())

    def test_unsuitable_files_are_refused(self):
        """Goal: a damaged or missing file is never tested. Method: a changed byte, no debug build,
        and a folder without files."""
        path = self.files / f"{self.names['-debug']}.tar.gz"
        path.write_bytes(path.read_bytes() + b"x")
        output = self.check("finished", self.files, status=1)
        self.assertIn(f"\n  finished: {path.name} does not fit SHA256SUMS\n", output)
        path.unlink()
        output = self.check("finished", self.files, status=1)
        self.assertIn(f"\n  finished: there is no logrun-*-linux-{self.platform}-debug.tar.gz\n",
                      output)
        self.assertEqual([call for call in self.called("cargo") if "--release" not in call], [])
        calls = self.calls.read_text()
        (self.results / "result.txt").write_text("status: passed\n")
        self.check("speed", self.folder / "missing", status=1)
        self.assertEqual(self.calls.read_text(), calls)
        self.assertFalse((self.results / "result.txt").exists(), "the one of an earlier run")

    def test_an_imitated_processor_is_refused(self):
        """Goal: FR-006: tests on ARM mean a real ARM processor. Method: the kernel names another
        kind of processor than the programs see, the same one, or none."""
        kind = self.folder / "kind"
        other, same = ("aarch64", "x86") if self.platform == "x86_64" else ("x86", "aarch64")
        kind.write_text(f"cpu:type:{other}:feature:,0000\n")
        for words in (["tests"], ["finished", self.files], ["speed", self.files]):
            output = self.check(*words, status=1, CHECK_PROCESSOR_KIND=str(kind))
            self.assertIn(f"\n  {words[0]}: this computer has a processor of the kind {other}, "
                          f"and only imitates one for {self.platform}\n", output)
        self.assertEqual(self.calls.read_text(), "")
        kind.write_text(f"cpu:type:{same},ven0000fam0006mod008E:feature:,0000\n")
        self.check("tests", status=0, CHECK_PROCESSOR_KIND=str(kind))
        kind.unlink()
        output = self.check("tests", status=0, CHECK_PROCESSOR_KIND=str(kind))
        self.assertIn("(the kernel does not say whether it is imitated)", output)

    def test_the_same_in_alpine(self):
        """Goal: the container gets the same files and command, and its result is the only one.
        Method: look at the call."""
        self.check("finished-alpine", self.files, status=0)
        _, run = self.called("podman")
        self.assertIn(f" -v {self.files}:{self.files}:ro -e CARGO_TARGET_DIR=", run)
        self.assertIn(f" sh -c tests/check finished '{self.files}'; exit $?", run)
        self.assertFalse((self.results / "result.txt").exists())

    def test_speed_is_measured_with_the_program(self):
        """Goal: SC-006: the measured values are visible even if everything passes. Method: output
        with two values, of which one is on the line of its test."""
        text = "     Running tests/performance.rs (target/performance-1)\n\nrunning 1 test\n" \
               "test the_first ... Short commands: 5.1 ms longer\nLong output: 3% longer\n\nok\n" \
               "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
        self.pretend("cargo", text)
        output = self.check("speed", self.files, status=0)
        (call,) = self.called("cargo")
        self.assertIn(" --release --test performance -- --ignored --test-threads=1 ", call)
        values = "  Short commands: 5.1 ms longer\n  Long output: 3% longer\n"
        self.assertEqual(output.partition("\nMeasured:\n")[2], values)
        found = self.result()
        self.assertIn(("part", "speed"), found)
        self.assertEqual(len([key for key, _ in found if key == "program"]), 1)

    def test_a_folder_is_needed(self):
        """Goal: wrong usage is noticed at once. Method: parts without their folder."""
        for words in (["finished"], ["style", "speed"]):
            self.assertIn("needs the folder", self.check(*words, status=2))
        self.assertEqual(self.calls.read_text(), "")
