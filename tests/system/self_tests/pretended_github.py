"""Pretends to be `gh` with a GitHub behind it, for the tests of `release/publish`.

The state is in the JSON file that `PRETENDED_GITHUB_STATE` names: the commit of the tag, the
releases, and how many more calls work before the connection fails. The name has to differ from
`GITHUB_STATE`, which the machines of GitHub use themselves."""

import hashlib
import json
import os
import pathlib
import sys

STATE = pathlib.Path(os.environ["PRETENDED_GITHUB_STATE"])


def stop(message):
    print(message, file=sys.stderr)
    sys.exit(1)


def option(words, name):
    return words[words.index(name) + 1] if name in words else None


def find(state, tag, *, is_draft=None):
    """The newest release for a tag. Drafts are visible because of the right to write."""
    for release in reversed(state["releases"]):
        if release["tag_name"] == tag and is_draft in (None, release["draft"]):
            return release
    stop("release not found (HTTP 404)")


def api(state, words):
    if "--method" in words:
        assert option(words, "--method") == "DELETE"
        number = int(words[-1].rsplit("/", 1)[1])
        found = [release for release in state["releases"] if release["id"] == number]
        state["releases"].remove(found[0])
    elif words[0].endswith("/releases?per_page=100"):
        print(json.dumps(state["releases"]))
    elif "/releases/tags/" in words[0]:
        print(json.dumps(find(state, words[0].rsplit("/", 1)[1], is_draft=False)))
    elif "/commits/tags/" in words[0]:
        if state.get("is_published_meanwhile"):
            for release in state["releases"]:
                release["draft"] &= release["tag_name"] != words[0].rsplit("/", 1)[1]
        print(json.dumps({"sha": state["commit"]}))
    else:
        stop(f"gh: Not Found (HTTP 404): {words}")


def create(state, words):
    """One file after the other becomes visible, as on GitHub."""
    notes = option(words, "--notes-file")
    files = [word for word in words if word.startswith("/") and word != notes]
    release = {
        "id": state["next"], "tag_name": words[0], "draft": "--draft" in words, "assets": {},
        "prerelease": "--prerelease" in words, "is_latest": False,
        "title": option(words, "--title"), "body": pathlib.Path(notes).read_text(),
    }
    assert "--verify-tag" in words
    state["next"] += 1
    state["releases"].append(release)
    for path in map(pathlib.Path, files):
        content = path.read_bytes()
        if path.name == state.get("changed_file"):
            content += b"x"
        release["assets"][path.name] = content.hex()
        if state.get("stops_after_file") == path.name:
            save(state)
            stop("error connecting to uploads.github.com")


def download(state, words):
    for name, content in find(state, words[0])["assets"].items():
        (pathlib.Path(option(words, "--dir")) / name).write_bytes(bytes.fromhex(content))


def edit(state, words):
    release = find(state, words[0])
    assert "--draft=false" in words
    if any(words[0] == other["tag_name"] and not other["draft"] for other in state["releases"]):
        stop("HTTP 422: Validation Failed: tag_name already_exists")
    release["draft"] = False
    release["is_latest"] = "--latest" in words


def verify(words):
    """Accepts a file if the proof contains its checksum."""
    checksum = hashlib.sha256(pathlib.Path(words[0]).read_bytes()).hexdigest()
    if checksum not in pathlib.Path(option(words, "--bundle")).read_text():
        stop("Error: verifying with issuer failed")


def save(state):
    STATE.write_text(json.dumps(state))


def main(words):
    state = json.loads(STATE.read_text())
    state["calls"].append(words)
    state["has_login"] |= any(pathlib.Path(os.environ["GH_CONFIG_DIR"]).iterdir())
    state["calls_left"] -= 1
    save(state)
    if state["calls_left"] < 0:
        stop("error connecting to api.github.com")
    kind, action, rest = words[0], words[1], words[2:]
    if kind == "api":
        api(state, words[1:])
    elif kind == "attestation":
        verify(rest)
    else:
        {"create": create, "download": download, "edit": edit}[action](state, rest)
    save(state)


main(sys.argv[1:])
