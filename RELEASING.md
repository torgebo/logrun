# Releasing

For maintainers: how to bring the project to GitHub, how to publish a version, and what to do if
something goes wrong. The reasons for all of this are in
[specs/007-github-ci-releases](specs/007-github-ci-releases/plan.md).

## The first push

**Never push the original folder of the project.** Its commits contain a private address. Only the
copy that the first step creates may get to GitHub.

1. On GitHub, open the settings of your account, "Emails". Turn on "Keep my email addresses
   private" and "Block command line pushes that expose my email". The page shows an address that
   ends with `@users.noreply.github.com`.
2. Create the copy with this address, in a folder that does not exist yet:

   ```sh
   specs/007-github-ci-releases/prepare_history ADDRESS ../logrun-public
   ```

   Work in this copy from now on. Files that Git does not know are not in it. Keep the original
   until you are sure that you do not need it any more.
3. In the copy, replace `OWNER` in `README.md` by your account, and commit this.
4. Create an empty public project named `logrun` on GitHub, without a README or a licence.
5. Choose the settings [below](#settings-on-github).
6. Add the address of the project as a remote, and push `develop` and `master`. No tag yet.
7. Choose `develop` as the default branch: "Settings", "General", "Default branch".
8. Wait for the workflow `check`, then do a [rehearsal](#rehearsal). It answers what nobody can try
   without GitHub, for example whether its machines can start the test systems.

## Settings on GitHub

All of them are in the settings of the project.

| Place | Setting | Reason |
|-------|---------|--------|
| General, "Releases" | Enable release immutability | Nobody can replace a published file or move its tag |
| Environments | New environment `release`. "Deployment branches and tags": only selected ones, with the tag rule `v*` | Only a run for a version tag gets the rights to publish |
| Actions, General, "Workflow permissions" | Read repository contents | Rights that a workflow does not name stay closed |
| Actions, General, "Approval for running fork pull request workflows" | Require approval for all external contributors | Nobody uses the project's machines without being asked |

Leave "Require actions to be pinned to a full-length commit SHA" off. All building blocks are
pinned, and `tests/check` demands it, but GitHub does not count the project's own workflow
`check.yml` as pinned.

## Rehearsal

On the page "Actions", choose the workflow `release`, "Run workflow", and a branch. It does
everything except publishing: it builds the files, tests them on all systems, and compares all
results. The page of the job `rehearsal` shows the description that the release would have. Reports
of the system tests can be downloaded for 30 days.

The same runs every Sunday night if there was a change since the last success. GitHub turns this
off after 60 days without activity in the project. To turn it on again, open the workflow `release`
on the page "Actions" and choose "Enable workflow".

## A release

1. Choose the version. If something changes for existing stores or scripts, it is not only the last
   number.
2. Enter it in `Cargo.toml`, in `README.md` under "Install", and as the first section of
   `CHANGELOG.md`, with a part `### Stores`: which older versions can still use a store, and
   whether an older store can be used. `cargo check` enters it in `Cargo.lock`.
3. `release/verify` names everything that does not fit. Commit and push.
4. Do a rehearsal for this commit, and read the description and the measured values.
5. Create the tag for the same commit, and push only the tag:

   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```

6. After at most 4 hours, the release appears with six files. Then the job `download` tries the
   commands of the README on both platforms.

A trial version has an addition, for example `0.2.0-rc.1`. It is marked as such and does not become
the newest release. The README keeps naming the last regular version.

## If a job fails

Nothing is visible to users before all other jobs have passed. A tag without a published release
may be deleted and set again.

| What happened | What to do |
|---------------|------------|
| `verify` fails | It names the files that do not fit together. Correct them, commit, and set the tag again |
| A test fails because of a fault | Correct it, commit, and set the tag again. New files need all tests again |
| A machine or the network failed | "Re-run failed jobs". The files stay the same, and the last attempt counts. Only do this if the cause has nothing to do with `logrun` or its tests |
| `speed` is above a target | Look at the values of earlier runs on the page of the job. If they vary, repeat it once. If it fails again, the target or the program has to change, never only the test |
| The image of a test system is gone | Its supplier has deleted it. Enter [a new one](#a-new-image-of-a-test-system), commit, and set the tag again |
| A machine has too little disk space | `tests/system/run` says how much it needs. In the job, delete preinstalled software before it that is not used |
| `publish` was interrupted | "Re-run failed jobs". It deletes the hidden draft and starts again |
| `publish` says that the release exists | It never changes a published release. Use a new version |
| `download` fails | The release is visible and does not work as described. Treat it as faulty |

`tests/check` and the other commands on the page of a job also work on your computer.

## If a release is faulty

Its files and its tag cannot be changed any more, so that nobody gets something else under the same
name.

1. Edit its description. Write into the first line what is wrong and which version to use instead.
2. Correct the fault, and publish a new version. It becomes the newest release by itself.
3. Name the fault in `CHANGELOG.md` below the faulty version as well.

## Fixed versions

Everything that a release is built and tested with has a fixed version. Renew them from time to
time, one after the other, each with a commit of its own. Run `tests/check` after each, and a
rehearsal at the end.

| What | Where | How to find a new one |
|------|-------|-----------------------|
| Building blocks of the workflows | `uses:` in `.github/workflows/`, in all places at once | The commit of the newest version: `git ls-remote --tags https://github.com/actions/checkout` |
| Nix | `.github/set_up`, address and checksum | The checksum is in `install.sha256` in the same folder of `releases.nixos.org` |
| Programs from Nix, with the compiler for releases | `tests/system/nixpkgs.nix` | A commit of the branch `nixos-VERSION` of NixOS. Nix reports the new checksum |
| Rust | `rust-toolchain.toml` and `tests/alpine/Containerfile` | The list of releases of Rust |
| Alpine for the tests | `tests/alpine/Containerfile` | `podman pull`, then the digest of the image for all architectures |
| GitHub's machines | `runs-on:` and the matrix in `.github/workflows/` | GitHub announces the end of an old one |
| Test systems | `tests/system/systems.json` | See below |

A new compiler can add code of its own to the program. Then
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) has to name it.

### A new image of a test system

1. Look for the new image on the server that `address` names in `tests/system/systems.json`. Take
   one whose name contains its version, because others change without notice.
2. Enter `address`, `size_bytes`, and the checksum that the supplier publishes. If the kernel is
   another one, also change `kernel`, and the table "Tested systems" in the README.
3. `tests/system/update_packages NAME` renews the list of programs that the tests install there, for
   ARM with `--arch aarch64`.
4. `tests/system/run --system NAME` has to pass.
