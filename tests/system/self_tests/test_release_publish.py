import concurrent.futures
import hashlib
import io
import json
import os
import shutil
import tarfile

from runner import exclusions, places, scenarios, systems
from self_tests.release import COMMIT, NAME, ReleaseTest

PRETENDED = places.SYSTEM_TESTS / "self_tests" / "pretended_github.py"
PLATFORMS = ("x86_64", "aarch64")
CHECKS = (
    ("finished", "x86_64", "Ubuntu 24.04.5 LTS"), ("finished", "x86_64", "Alpine Linux v3.25"),
    ("finished", "aarch64", "Ubuntu 24.04.5 LTS"), ("speed", "x86_64", "Ubuntu 24.04.5 LTS"),
    ("speed", "aarch64", "Ubuntu 24.04.5 LTS"),
)
README_MORE = """
### Tested systems

| System | Kernel | Architecture |
|--------|--------|--------------|
| Debian 12 | 6.1 | x86_64 |
"""


class PublishTest(ReleaseTest):
    """`release/publish` with the results of all checks and a pretended GitHub."""

    def setUp(self):
        super().setUp()
        self.version = "0.1.0"
        self.files, self.results = self.folder / "files", self.folder / "results"
        shutil.copytree(places.SYSTEM_TESTS / "runner", self.project / "tests/system/runner",
                        ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copy(places.SYSTEMS_FILE, self.project / "tests/system")
        shutil.copy(PRETENDED, self.programs / "pretended_github.py")
        self.pretend("gh", "import pretended_github\n")
        self.state = self.folder / "state.json"
        self.set_state(commit=COMMIT, releases=[], next=1, calls=[], calls_left=100,
                       has_login=False)
        self.prepare()

    def set_state(self, **changed):
        old = json.loads(self.state.read_text()) if self.state.exists() else {}
        self.state.write_text(json.dumps({**old, **changed}))

    def get_state(self):
        return json.loads(self.state.read_text())

    def prepare(self, version="0.1.0"):
        """The files of a release and all results that it needs."""
        self.version = version
        self.describe(version)
        with (self.project / "README.md").open("a") as readme:
            readme.write(README_MORE)
        for folder in (self.files, self.results):
            shutil.rmtree(folder, ignore_errors=True)
            folder.mkdir()
        self.programs_in = {}
        sums = ""
        for platform in PLATFORMS:
            for kind in ("", "-debug"):
                name = f"logrun-{version}-linux-{platform}{kind}"
                program = f"{name} {version}".encode()
                with tarfile.open(self.files / f"{name}.tar.gz", "w:gz") as archive:
                    entry = tarfile.TarInfo(f"{name}/logrun")
                    entry.size = len(program)
                    archive.addfile(entry, io.BytesIO(program))
                self.programs_in[f"{name}.tar.gz"] = hashlib.sha256(program).hexdigest()
                sums += f"{self.checksum(f'{name}.tar.gz')}  {name}.tar.gz\n"
        (self.files / "SHA256SUMS").write_text(sums)
        proof = self.files / f"logrun-{version}.proof.jsonl"
        proof.write_text(sums + self.checksum("SHA256SUMS"))
        for number, (part, platform, system) in enumerate(CHECKS):
            self.write_result(number, part, platform, system)
        for system in systems.read():
            self.write_system(system)

    def checksum(self, name):
        return hashlib.sha256((self.files / name).read_bytes()).hexdigest()

    def names(self, platform):
        """All files for a platform, the program first."""
        return [name for name in self.programs_in if f"-{platform}" in name]

    def write_result(self, number, part, platform, system, status="passed", attempt=1):
        """What `tests/check` notes about a part."""
        tested = self.names(platform)[:1 if part == "speed" else 2]
        lines = [f"part: {part}", f"system: {system}", f"architecture: {platform}",
                 "processor: Example 1", f"status: {status}"]
        lines += [f"file: {self.checksum(name)}  {name}" for name in tested]
        lines += [f"program: {self.programs_in[name]}  {name}" for name in tested]
        folder = self.results / f"results-{number}-attempt-{attempt}"
        folder.mkdir(exist_ok=True)
        (folder / "result.txt").write_text("\n".join(lines) + "\n")

    def write_system(self, system, change=lambda content: None, attempt=1):
        """What `tests/system/run` writes about a system."""
        program = self.programs_in[self.names(system.architecture)[0]]
        found = []
        for entry in scenarios.everything():
            if entry.does_not_concern(system) is not None:
                continue
            is_excluded = (entry.identifier, system.full_name) == ("C22", "almalinux-8")
            found.append({
                "scenario": entry.identifier, "system": system.full_name,
                "status": "excluded" if is_excluded else "passed", "kernel": "6.1.0-59-cloud",
                "is_emulated": system.architecture != "x86_64", "program_checksum": program,
            })
        content = {"program": {"checksum": program}, "is_complete": True, "results": found}
        change(content)
        folder = self.results / f"results-{system.full_name}-attempt-{attempt}" / "20261230-120000"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "results.json").write_text(json.dumps(content))

    def publish(self, *options, status=0, **changed):
        """As in the job `publish`, unless the options or variables say otherwise."""
        tag = f"v{self.version}"
        environment = {**self.on_github, "GITHUB_REF": f"refs/tags/{tag}",
                       "PRETENDED_GITHUB_STATE": str(self.state), "TMPDIR": str(self.folder)}
        output = self.start("publish", tag, self.files, self.results, *options, status=status,
                            **{**environment, **changed})
        self.assertFalse(self.get_state()["has_login"])
        return output

    def visible(self):
        return [release for release in self.get_state()["releases"] if not release["draft"]]

    def refuse(self, message, **changed):
        """A reason for not publishing has to be noticed with and without `--really`."""
        for options in ((), ("--really",)):
            output = self.publish(*options, status=1, **changed)
            self.assertIn(f"FAILED: {message}", output)
        self.assertEqual(self.get_state()["releases"], [])

    def change_result(self, folder, old, new):
        path = self.results / folder / "result.txt"
        self.assertIn(old, path.read_text())
        path.write_text(path.read_text().replace(old, new))

    def test_a_complete_release(self):
        """Goal: FR-012, FR-014, FR-018: all files appear at once. Method: publish, and compare the
        files on the pretended GitHub with those that were tested."""
        self.publish("--really")
        (release,) = self.visible()
        names = [*self.programs_in, "SHA256SUMS", "logrun-0.1.0.proof.jsonl"]
        self.assertEqual(sorted(release["assets"]), sorted(names))
        for name, content in release["assets"].items():
            self.assertEqual(bytes.fromhex(content), (self.files / name).read_bytes())
        self.assertEqual((release["tag_name"], release["title"]), ("v0.1.0", "logrun 0.1.0"))
        self.assertEqual((release["prerelease"], release["is_latest"]), (False, True))
        verified = [call for call in self.get_state()["calls"] if call[0] == "attestation"]
        self.assertEqual(len(verified), len(self.programs_in) + 1)
        self.assertIn(f"{NAME}/.github/workflows/release.yml", verified[0])
        self.assertIn("refs/tags/v0.1.0", verified[0])

    def test_the_description(self):
        """Goal: FR-018: users see what has changed, whether they can use their store, and what was
        tested. Method: look for each in the text, which is shown without `--really` as well."""
        shown = self.publish()
        self.publish("--really")
        body = self.visible()[0]["body"]
        self.assertIn(body.strip(), shown)
        for part in (
            "- Something for users. See the "
            f"[README](https://github.com/{NAME}/blob/v0.1.0/README.md#use).",
            "### Stores\n\nAll of them can be used.\n",
            "| Debian 12 | 6.1.0-59-cloud | x86_64 | hardware support |",
            "| alpine-3.25 | 6.1.0-59-cloud | aarch64 | emulated |",
            "- Alpine Linux v3.25 on x86_64 (Example 1)",
            "- Ubuntu 24.04.5 LTS on aarch64 (Example 1)",
            "- Speed and memory on aarch64 (Example 1)",
            "-debug.tar.gz",
            f"--repo {NAME}",
        ):
            self.assertIn(part, body)
        self.assertNotIn("An older section.", body)
        self.assertEqual(body.count("| hardware support |"), 11)
        self.assertEqual(body.count("| emulated |"), 2)

    def test_without_really_nothing_is_written(self):
        """Goal: a rehearsal shows what would happen. Method: on GitHub, and on a developer's
        computer, where `--really` is refused because the rights must come from the run."""
        output = self.publish()
        self.assertIn("would run: gh release create v0.1.0 ", output)
        self.assertIn("would run: gh release edit v0.1.0 ", output)
        self.assertEqual(self.get_state()["calls"], [])
        outside = {"GITHUB_ACTIONS": "", "GITHUB_REPOSITORY": "", "GH_TOKEN": ""}
        self.assertIn("OWNER/logrun", self.publish(**outside))
        for name in outside:
            output = self.publish("--really", status=1, **{name: ""})
            self.assertIn("FAILED: only the release workflow on GitHub may publish", output)
        output = self.publish("--really", status=1, GITHUB_REF="refs/heads/develop")
        self.assertIn("FAILED: only the release workflow on GitHub may publish", output)
        self.assertEqual(self.get_state()["calls"], [])

    def test_a_missing_check(self):
        """Goal: FR-014: no result counts as a failure. Method: remove each result in turn."""
        for number, (part, platform, system) in enumerate(CHECKS):
            folder = self.results / f"results-{number}-attempt-1"
            folder.rename(self.folder / "away")
            self.refuse(f"there is no result of `{part}` on {platform} with {system.split()[0]}")
            (self.folder / "away").rename(folder)

    def test_a_failed_check(self):
        """Goal: a failure is not overlooked, and a repetition by the maintainer counts instead of
        the attempt before it. Method: a failed result, then a second attempt that passes."""
        self.write_result(3, *CHECKS[3], status="FAILED")
        self.refuse("`speed` on x86_64 with Ubuntu has not passed")
        self.write_result(3, *CHECKS[3], attempt=2)
        self.publish("--really")
        self.write_result(3, *CHECKS[3], status="FAILED", attempt=10)
        self.assertIn("has not passed", self.publish(status=1))

    def test_other_files_were_tested(self):
        """Goal: FR-009, SC-005: only files that passed are published. Method: another checksum of a
        file and of a program in the results, and a debug build that was not tested."""
        name = self.names("x86_64")[1]
        self.change_result("results-0-attempt-1", f"file: {self.checksum(name)}", "file: 0")
        self.refuse(f"`finished` on x86_64 with Ubuntu has not tested {name}")
        self.prepare()
        self.change_result("results-2-attempt-1", "program: ", "program: 0")
        self.refuse(f"`finished` on aarch64 with Ubuntu has not tested {self.names('aarch64')[0]}")

    def test_changed_or_missing_files(self):
        """Goal: SHA256SUMS fits the files, and nothing is missing or added. Method: a changed file,
        one more, one less, and a wrong name."""
        name = self.names("aarch64")[0]
        (self.files / name).write_bytes((self.files / name).read_bytes() + b"x")
        self.refuse(f"{name} does not fit SHA256SUMS")
        self.prepare()
        (self.files / name).unlink()
        self.refuse(f"{name} is missing")
        self.prepare()
        (self.files / "notes.txt").touch()
        self.refuse("notes.txt does not belong to a release")
        self.prepare()
        with (self.files / "SHA256SUMS").open("a") as sums:
            sums.write("0  notes.txt\n")
        self.refuse("SHA256SUMS names notes.txt, which does not belong to a release")

    def test_the_system_tests_are_complete(self):
        """Goal: FR-008, FR-009, FR-011. Method: no result for a system, a scenario that is missing,
        failed or left out without approval, another program, an interrupted run, and emulation
        where it is not allowed."""
        system = systems.read()[0]
        name = system.full_name

        def change_last(**values):
            return lambda content: content["results"][-1].update(values)

        last = [entry.identifier for entry in scenarios.everything()
                if entry.does_not_concern(system) is None][-1]
        for change, message in [
            (lambda content: content["results"].pop(), f"{last} was not run on {name}"),
            (change_last(status="failed"), f"{last} on {name}: failed"),
            (change_last(status="not run"), f"{last} on {name}: not run"),
            (change_last(status="excluded"), f"{last} on {name}: left out without approval"),
            (change_last(program_checksum="0"),
             f"the system tests on {name} have tested another program"),
            (change_last(is_emulated=True), f"the system tests on {name} were emulated"),
            (lambda content: content.update(is_complete=False),
             f"the system tests on {name} were interrupted"),
        ]:
            self.write_system(system, change)
            self.refuse(message)
        shutil.rmtree(self.results / f"results-{name}-attempt-1")
        self.refuse(f"there is no result of the system tests on {name}")
        self.write_system(system)
        self.write_system(system, change_last(status="failed"), attempt=2)
        self.refuse(f"{last} on {name}: failed")

    def test_only_approved_exclusions_count(self):
        """Goal: 002/FR-018: only the requester approves an exclusion. Method: remove the date of
        one that belongs to a result."""
        path = "tests/system/runner/exclusions.py"
        dates = {entry.approved for entry in exclusions.EXCLUSIONS if entry.scenario == "C22"}
        self.publish()
        self.replace(path, f'"{sorted(dates)[-1]}"', "None")
        self.refuse("C22 on almalinux-8: left out without approval")

    def test_a_moved_tag(self):
        """Goal: the release belongs to the tested commit. Method: the tag names another one."""
        self.set_state(commit="f" * 40)
        output = self.publish("--really", status=1)
        self.assertIn(f"FAILED: the tag v0.1.0 no longer names the tested commit {COMMIT}", output)
        self.assertEqual(self.get_state()["releases"], [])

    def test_a_published_release_is_never_touched(self):
        """Goal: FR-019. Method: publish twice."""
        self.publish("--really")
        before = self.get_state()["releases"]
        output = self.publish("--really", status=1)
        self.assertIn("FAILED: the release v0.1.0 has been published already", output)
        self.assertEqual(self.get_state()["releases"], before)

    def test_only_own_drafts_are_deleted(self):
        """Goal: nothing of the maintainer is lost. Method: a draft for the same version, one for
        another version, and an older release. Then somebody publishes the draft while the script
        runs, after it has looked for a published release."""
        self.publish("--really")
        (release,) = self.visible()
        others = [{**release, "id": 50, "tag_name": "v0.0.1"},
                  {**release, "id": 51, "tag_name": "v0.2.0", "draft": True}]
        draft = {**release, "id": 52, "draft": True, "assets": {}}
        self.set_state(releases=[*others, draft], calls=[])
        self.publish("--really")
        releases = self.get_state()["releases"]
        self.assertEqual(releases[:2], others)
        self.assertEqual([entry["draft"] for entry in releases[2:]], [False])
        self.assertNotIn(52, [entry["id"] for entry in releases])
        self.set_state(releases=[draft], is_published_meanwhile=True)
        self.publish("--really", status=1)
        self.assertEqual(self.visible(), [{**draft, "draft": False}])

    def test_a_file_that_changes_on_the_way(self):
        """Goal: what users get is what was tested. Method: GitHub stores another content."""
        name = self.names("x86_64")[0]
        self.set_state(changed_file=name)
        output = self.publish("--really", status=1)
        self.assertIn(f"FAILED: {name} is not the same on GitHub", output)
        self.assertEqual(self.visible(), [])

    def test_the_proof_has_to_fit(self):
        """Goal: FR-017: the documented check works before anybody needs it. Method: a proof that
        lacks a file, and none at all."""
        proof = self.files / "logrun-0.1.0.proof.jsonl"
        proof.write_text(proof.read_text().replace(self.checksum("SHA256SUMS"), ""))
        output = self.publish("--really", status=1)
        self.assertIn("FAILED: the proof of origin does not fit SHA256SUMS", output)
        proof.unlink()
        self.publish()
        output = self.publish("--really", status=1)
        self.assertIn("FAILED: logrun-0.1.0.proof.jsonl is missing", output)
        self.assertEqual(self.get_state()["releases"], [])

    def test_interruptions_leave_nothing_visible(self):
        """Goal: FR-014, and the edge case of an interruption: nobody sees an incomplete release,
        and the next attempt succeeds. Method: the connection fails after each number of calls, and
        after each file. A draft from the attempt before is replaced."""
        start = self.get_state()
        self.publish("--really")
        calls = len(self.get_state()["calls"])
        self.assertGreater(calls, 10)
        names = sorted([*self.programs_in, "SHA256SUMS", "logrun-0.1.0.proof.jsonl"])

        def attempt(case):
            """Returns the files of the releases after the interruption, and after another
            attempt. Each case has a GitHub of its own, because they run at the same time."""
            state = self.folder / f"{json.dumps(case)}.json"
            state.write_text(json.dumps({**start, **case}))
            self.publish("--really", status=1, PRETENDED_GITHUB_STATE=str(state))
            interrupted = json.loads(state.read_text())["releases"]
            seen = [sorted(entry["assets"]) for entry in interrupted if not entry["draft"]]
            if not seen:
                state.write_text(json.dumps({**start, "releases": interrupted, "next": 9}))
                self.publish("--really", PRETENDED_GITHUB_STATE=str(state))
            releases = json.loads(state.read_text())["releases"]
            return seen, [(sorted(entry["assets"]), entry["draft"]) for entry in releases]

        cases = [{"calls_left": left} for left in range(calls)]
        cases += [{"stops_after_file": name} for name in names]
        with concurrent.futures.ThreadPoolExecutor(8) as attempts:
            for case, (seen, final) in zip(cases, attempts.map(attempt, cases)):
                # Only the last question, after the publication, may fail with visible files.
                self.assertEqual(seen, [names] if case == {"calls_left": calls - 1} else [], case)
                self.assertEqual(final, [(names, False)], case)

    def test_trial_versions_are_marked(self):
        """Goal: a trial version is not offered as the newest one, and its description names it.
        Method: publish one, while the README still names the version before it."""
        self.prepare("0.2.0-rc.1")
        self.replace("README.md", "version=0.2.0-rc.1", "version=0.1.0")
        self.publish("--really")
        (release,) = self.visible()
        self.assertEqual((release["prerelease"], release["is_latest"]), (True, False))
        self.assertIn("\nversion=0.2.0-rc.1\n", release["body"])

    def test_wrong_usage_is_refused(self):
        """Goal: a mistake in the workflow is noticed. Method: unknown options and a missing one."""
        for words in (["v0.1.0"], ["v0.1.0", "a", "b", "--realy"], ["0.1.0", "a", "b"]):
            self.assertIn("Usage: release/publish", self.start("publish", *words, status=2))
        self.assertNotIn("PRETENDED_GITHUB_STATE", os.environ)
