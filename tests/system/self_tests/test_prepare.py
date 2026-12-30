import concurrent.futures
import dataclasses
import json
import stat
import subprocess
import unittest.mock

from runner import machine, packages, places, prepare, systems
from self_tests import RunnerTest


def mock_guest(layer):
    """A machine of which only the disk exists."""
    return unittest.mock.Mock(layer=layer)


class PrepareTest(RunnerTest):
    def setUp(self):
        super().setUp()
        self.accounts = prepare.access(self.folder / "accounts")
        self.system = systems.read()[0]

    def test_only_the_developer_can_read_the_accounts(self):
        """Goal: other users of the computer cannot enter a test system. Method: look at the
        permissions. A second call returns the same accounts."""
        self.assertEqual(stat.S_IMODE((self.folder / "accounts").stat().st_mode), 0o700)
        for name in ("key", "passwords.json"):
            mode = (self.folder / "accounts" / name).stat().st_mode
            self.assertEqual(stat.S_IMODE(mode), 0o600)
        self.assertEqual(prepare.access(self.folder / "accounts"), self.accounts)

    def test_two_runs_can_make_the_accounts_at_once(self):
        """Goal: runs do not disturb each other. Method: eight threads at the same moment."""
        folder = self.folder / "shared"
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            made = list(pool.map(lambda _: prepare.access(folder), range(8)))
        self.assertEqual(made, [made[0]] * 8)
        names = sorted(path.name for path in self.folder.iterdir())
        self.assertEqual(names, ["accounts", "shared"])

    def test_the_setup_has_three_accounts(self):
        """Goal: two users without special rights and the administrator exist. Method: read the
        file as `cloud-init` does."""
        text = prepare.setup_files(self.system, self.accounts)["user-data"]
        self.assertTrue(text.startswith("#cloud-config\n"))
        users = json.loads(text.split("\n", 1)[1])["users"]
        self.assertEqual([user["name"] for user in users], ["root", "tester", "second"])
        for user in users:
            self.assertNotIn("sudo", user)
            self.assertFalse(user["lock_passwd"])
            self.assertTrue(user["ssh_authorized_keys"][0].startswith("ssh-ed25519 "))

    def test_a_system_can_have_its_own_network_settings(self):
        """Goal: settings that one system needs do not reach the others. Method: with and without
        the field."""
        plain = prepare.setup_files(self.system, self.accounts)
        self.assertNotIn("network-config", plain)
        special = dataclasses.replace(self.system, network='{"version": 2}')
        files = prepare.setup_files(special, self.accounts)
        self.assertEqual(files.pop("network-config"), '{"version": 2}')
        self.assertEqual(files, plain)

    def test_every_change_leads_to_a_new_image(self):
        """Goal: no scenario starts from an image that is out of date. Method: change image, setup
        and firmware one at a time."""
        files = prepare.setup_files(self.system, self.accounts)
        first = prepare.key(self.system, "/nix/store/a", files)
        self.assertEqual(first, prepare.key(self.system, "/nix/store/a", dict(files)))
        firmware = {"bios": "uefi", "uefi": "bios"}[self.system.firmware]
        other = dataclasses.replace(self.system, firmware=firmware)
        changed = [
            prepare.key(self.system, "/nix/store/b", files),
            prepare.key(self.system, "/nix/store/a", {**files, "user-data": "other"}),
            prepare.key(other, "/nix/store/a", files),
        ]
        self.assertEqual(len({first, *changed}), 4)

    def test_programs_belong_to_their_image(self):
        """Goal: no scenario finds old programs, or misses new ones (R11). Method: keep an image
        with programs, then ask for other packages, another group and another base image."""
        base = prepare.Prepared(self.folder / f"{self.system.full_name}-{'a' * 16}.qcow2", {"a": 1})
        self.assertIsNone(prepare.find_programs(base, "programs", ["/nix/store/one"]))
        self.keep(prepare._programs_path(base, "programs", ["/nix/store/one"]))
        found = prepare.find_programs(base, "programs", ["/nix/store/one"])
        self.assertEqual((found.facts, found.image.exists()), (base.facts, True))
        self.assertIsNone(prepare.find_programs(base, "programs", ["/nix/store/two"]))
        self.assertIsNone(prepare.find_programs(base, "kernel-64k", ["/nix/store/one"]))
        other = prepare.Prepared(self.folder / f"{self.system.full_name}-{'b' * 16}.qcow2", {})
        self.assertIsNone(prepare.find_programs(other, "programs", ["/nix/store/one"]))

    def disk(self, *words):
        """Runs the program for disk images and returns what it prints."""
        words = [places.program("qemu-img"), *map(str, words)]
        return subprocess.run(words, check=True, capture_output=True, text=True).stdout

    def test_images_go_on_working_in_a_folder_with_a_new_name(self):
        """Goal: the developer can rename the project folder. Method: add programs to an image,
        with a machine that only has a disk, rename the folder and open the result."""
        folder, work = self.folder / "before" / "prepared", self.folder / "before" / "running"
        for place in (folder, work):
            place.mkdir(parents=True)
        base = prepare.Prepared(folder / f"{self.system.full_name}-{'a' * 16}.qcow2", {})
        self.disk("create", "-q", "-f", "qcow2", base.image, "1M")
        layer = work / "system.qcow2"
        self.disk("create", "-q", "-f", "qcow2", "-b", base.image, "-F", "qcow2", layer)
        with unittest.mock.patch.object(machine, "Machine", return_value=mock_guest(layer)), \
                unittest.mock.patch.object(packages, "install"):
            made = prepare.add_programs(self.system, base, "programs", [], self.accounts, work)
        (self.folder / "before").rename(self.folder / "after")
        moved = self.folder / "after" / "prepared" / made.image.name
        chain = json.loads(self.disk("info", "--backing-chain", "--output=json", moved))
        names = [entry["filename"] for entry in chain]
        self.assertEqual(names, [str(moved), str(moved.with_name(base.image.name))])

    def keep(self, path, old="nothing"):
        """Moves an empty disk to its place, as after the preparation of a machine."""
        layer = self.folder / "layer"
        layer.touch()
        prepare._keep(mock_guest(layer), {}, path, old)

    def test_a_new_image_replaces_only_its_own_kind(self):
        """Goal: old images do not fill the disk, and other systems keep theirs. Method: replace
        the images of a system whose name begins like that of another one."""
        name, key = "almalinux-10", "a" * 16
        kept = [f"{name}-aarch64-{key}", f"{name}-aarch64-{key}-programs-{key}"]
        old = [f"{name}-{key}", f"{name}-{key}-programs-{key}"]
        for stem in kept + old:
            self.keep(self.folder / f"{stem}.qcow2")
        new = f"{name}-{'b' * 16}"
        self.keep(self.folder / f"{new}.qcow2", f"{name}-{prepare._ANY_KEY}[.-]*")
        stems = {path.stem for path in self.folder.glob("*.qcow2")}
        self.assertEqual(stems, {*kept, new})

    def test_a_system_that_differs_from_the_list_is_refused(self):
        """Goal: nobody relies on a list that is out of date. Method: change one fact at a time."""
        good = {name: getattr(self.system, name) for name in prepare._COMPARED}
        good = {**good, "kernel": f"{self.system.kernel}.1-example", "reachable": []}
        prepare._compare(self.system, good)
        wrong = {name: "other" for name in prepare._COMPARED}
        wrong = {**wrong, "kernel": f"{self.system.kernel}9.1", "reachable": ["1.1.1.1:443"]}
        for name, value in wrong.items():
            with self.assertRaises(prepare.WrongSystem):
                prepare._compare(self.system, {**good, name: value})
