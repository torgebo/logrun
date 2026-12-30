"""What the release scripts share. See specs/007-github-ci-releases/contracts/release.md."""

import os
import pathlib
import re
import subprocess
import sys
import tempfile

PROJECT = pathlib.Path(__file__).resolve().parent.parent
# The list of test systems, of their scenarios and of the exclusions is in the package `runner`.
sys.path.insert(0, str(PROJECT / "tests" / "system"))
PLATFORMS = ("x86_64", "aarch64")
CHECKSUMS = "SHA256SUMS"
# For one question to GitHub, or for sending all files of a release.
GITHUB_S_MAX = 300
_NUMBER = r"(0|[1-9]\d*)"
_VERSION = re.compile(rf"{_NUMBER}\.{_NUMBER}\.{_NUMBER}(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?")


class Problem(Exception):
    """Something that has to be corrected before there can be a release."""


def is_version(text):
    return _VERSION.fullmatch(text) is not None


def is_trial(version):
    """Whether the version has an addition such as `-rc.1`."""
    assert is_version(version)
    return "-" in version


def read(name):
    return (PROJECT / name).read_text()


def project_version(name="Cargo.toml"):
    """The version that the program reports, from `Cargo.toml` or `Cargo.lock`."""
    found = re.search(r'^name = "logrun"\nversion = "(.+)"$', read(name), re.MULTILINE)
    if found is None:
        raise Problem(f"{name} contains no version")
    return found[1]


def section(text, heading):
    """The text below a heading, up to the next one of the same or a higher level, or None."""
    level = len(heading) - len(heading.lstrip("#"))
    lines = text.splitlines()
    if heading not in lines:
        return None
    first = lines.index(heading) + 1
    is_end = re.compile(rf"#{{1,{level}}} ")
    end = next((i for i in range(first, len(lines)) if is_end.match(lines[i])), len(lines))
    return "\n".join(lines[first:end]).strip()


def file_names(version):
    """The files for download, with the platform of each. The program comes before the debug build.
    Beside them, a release contains their checksums and the proof of their origin."""
    assert is_version(version)
    return {
        f"logrun-{version}-linux-{platform}{kind}.tar.gz": platform
        for platform in PLATFORMS for kind in ("", "-debug")
    }


def proof_name(version):
    return f"logrun-{version}.proof.jsonl"


def commands(version):
    """The commands in the README with which users download and check a file. The README always
    names a regular version, so trial versions replace it."""
    install = section(read("README.md"), "## Install") or ""
    blocks = re.findall(r"^```sh\n(.*?)^```$", install.split("\n### ")[0], re.DOTALL | re.MULTILINE)
    return [re.sub(r"^version=.+$", f"version={version}", block, flags=re.M) for block in blocks]


def github(*words):
    """Asks GitHub with the rights of this run, never with the login of a developer: the folder for
    settings is empty, and the token comes from the workflow."""
    with tempfile.TemporaryDirectory() as empty:
        environment = {**os.environ, "GH_CONFIG_DIR": empty, "GH_PROMPT_DISABLED": "1"}
        words = ["gh", *map(str, words)]
        try:
            return subprocess.run(words, env=environment, capture_output=True, text=True,
                                  timeout=GITHUB_S_MAX, check=False)
        except subprocess.TimeoutExpired:
            message = f"no answer within {GITHUB_S_MAX} seconds"
            return subprocess.CompletedProcess(words, 1, stdout="", stderr=message)


def is_published(repository, tag):
    """Whether everybody can see a release for the tag. An unclear answer is a problem."""
    done = github("api", f"repos/{repository}/releases/tags/{tag}")
    if done.returncode == 0:
        return True
    if "HTTP 404" in done.stderr:
        return False
    reason = done.stderr.strip() or f"status {done.returncode}"
    raise Problem(f"GitHub did not say whether the release {tag} exists: {reason}")
