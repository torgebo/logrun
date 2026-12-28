import hashlib
import io
import json
import tarfile

from runner import package_lists, packages, systems
from self_tests import RunnerTest

NOW = "20261227T000000Z"


def entry(name, size=1):
    return {"address": f"https://example.org/{name}", "size_bytes": size, "sha256": "0" * 64}


class PackagesTest(RunnerTest):
    def setUp(self):
        super().setUp()
        self.system = systems.read()[0]

    def read(self, programs, files):
        path = packages.path_of(self.system, self.folder)
        path.write_text(json.dumps({"programs": programs, "files": files}))
        return packages.read(self.system, self.folder)

    def test_each_file_is_fetched_once(self):
        """Goal: programs that share a package do not install it twice. Method: two programs with a
        common file, and one that the system already has."""
        listed = self.read({"nano": ["a.deb", "b.deb"], "tmux": ["b.deb", "c.deb"]},
                           [entry(name) for name in ("a.deb", "b.deb", "c.deb")])
        names = [file.file_name for file in listed.files_for(("nano", "tmux", "zsh"))]
        self.assertEqual(names, ["a.deb", "b.deb", "c.deb"])
        self.assertEqual(listed.files_for(()), ())

    def test_wrong_lists_are_refused(self):
        """Goal: only fixed files are installed (FR-004). Method: one mistake at a time."""
        without = entry("a.deb")
        del without["sha256"]
        with self.assertRaisesRegex(systems.SystemsError, "exactly one checksum"):
            self.read({"nano": ["a.deb"]}, [without])
        for programs in ({"nano": ["b.deb"]}, {"nano": []}, {"other": ["a.deb"]}):
            with self.assertRaises(packages.PackagesError):
                self.read(programs, [entry("a.deb")])
        packages.path_of(self.system, self.folder).unlink()
        with self.assertRaisesRegex(packages.PackagesError, "update_packages"):
            packages.read(self.system, self.folder)

    def test_programs_are_installed_in_groups(self):
        """Goal: a scenario starts from an image with its programs, and otherwise from the one
        without any. Method: programs that are missing, present, and in another group."""
        listed = packages.Listed({"zsh": ["a"], "kernel-64k": ["b"]}, {"a": 1, "b": 2})
        self.assertEqual(listed.group_for(("tmux", "zsh")), "programs")
        self.assertEqual(listed.group_for(("kernel-64k",)), "kernel-64k")
        self.assertIsNone(listed.group_for(("tmux",)))
        self.assertIsNone(listed.group_for(()))

    def test_every_system_has_a_list(self):
        """Goal: no scenario finds out late that a list is missing. Method: read all."""
        for system in systems.read():
            if system.image is not None:
                self.assertTrue(packages.read(system).files)

    def test_archives_belong_to_the_administrator(self):
        """Goal: nothing of the developer's account reaches a test system. Method: look into an
        archive with a file and a folder."""
        (self.folder / "in").mkdir()
        (self.folder / "in" / "file").write_text("text")
        data = packages.archive([self.folder / "in"])
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            self.assertEqual(tar.getnames(), ["in", "in/file"])
            self.assertEqual({(item.uid, item.uname) for item in tar}, {(0, "root")})

    def test_addresses_last(self):
        """Goal: an old commit can still download its packages. Method: one address of each
        supplier."""
        for address, expected in (
            ("mirror+file:/etc/apt/mirrors/debian-security.list/pool/a.deb",
             f"https://snapshot.debian.org/archive/debian-security/{NOW}/pool/a.deb"),
            ("http://archive.ubuntu.com/ubuntu/pool/a.deb",
             f"https://snapshot.ubuntu.com/ubuntu/{NOW}/pool/a.deb"),
            ("http://mirror.example/x/8.10/BaseOS/x86_64/os/a.rpm",
             "https://repo.almalinux.org/almalinux/8.10/BaseOS/x86_64/os/a.rpm"),
            ("http://m.example/fedora/linux/releases/45/Everything/x86_64/os/Packages/a.rpm",
             "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Everything/x86_64/os/"
             "Packages/a.rpm"),
            ("http://cdn.opensuse.org/a.rpm", "https://cdn.opensuse.org/a.rpm"),
        ):
            self.assertEqual(package_lists.lasting(address, NOW), expected)

    def test_the_answer_of_a_system_is_understood(self):
        """Goal: known checksums are compared. Method: lines with and without one."""
        checksum = hashlib.sha256(b"").hexdigest()
        text = f"nano http://e.org/a {checksum}\ntmux http://e.org/a\ntmux http://e.org/b\n"
        programs, checksums = package_lists.parse(text, NOW)
        self.assertEqual(programs, {"nano": ["https://e.org/a"],
                                    "tmux": ["https://e.org/a", "https://e.org/b"]})
        self.assertEqual(checksums, {"https://e.org/a": checksum})

    def test_a_single_program_leaves_the_others_as_they_are(self):
        """Goal: adding a program changes no other. Method: replace one of two, with a package that
        both need, one that nobody needs any more, and a name that the Nix store does not allow."""
        old = {"programs": {"nano": ["common", "n-1"], "git": ["common", "g"]},
               "files": [entry("common"), entry("n~1"), entry("g")]}
        new = {"programs": {"git": ["common", "g2"]}, "files": [entry("common"), entry("g2")]}
        self.assertEqual(package_lists.merged(old, new), {
            "programs": {"nano": ["common", "n-1"], "git": ["common", "g2"]},
            "files": [entry("common"), entry("n~1"), entry("g2")]})
        nothing = {"programs": {}, "files": []}
        self.assertEqual(package_lists.merged(old, nothing), old)
