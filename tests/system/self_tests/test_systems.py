import copy
import json

from runner import systems
from self_tests import RunnerTest

VALID = {
    "name": "example-1",
    "architecture": "x86_64",
    "image": {"address": "https://example.org/a.qcow2", "size_bytes": 1, "sha256": "0" * 64},
    "firmware": "bios",
    "service_manager": "systemd",
    "file_system": "ext4",
    "c_library": "glibc",
    "kernel": "6.1",
}


class SystemsTest(RunnerTest):
    def read(self, *entries):
        path = self.folder / "systems.json"
        path.write_text(json.dumps(entries))
        return systems.read(path)

    def refuse(self, message, *entries):
        with self.assertRaisesRegex(systems.SystemsError, message):
            self.read(*entries)

    def test_the_real_list_is_valid(self):
        """Goal: a mistake in the list is found without a virtual machine. Method: read it."""
        self.assertGreaterEqual(len(systems.read()), 2)

    def test_each_wrong_field_is_refused(self):
        """Goal: no field can have a value that nobody expects. Method: break one at a time."""
        for field in systems.CHOICES:
            self.refuse(field, {**VALID, field: "other"})
        self.refuse("kernel", {key: VALID[key] for key in VALID if key != "kernel"})
        self.refuse("surprise", {**VALID, "surprise": 1})

    def test_checksums_have_the_right_length(self):
        """Goal: a checksum cut short is not accepted. Method: one digit less, equal and more."""
        for kind, digits in systems.CHECKSUM_DIGITS.items():
            for length in (digits - 1, digits, digits + 1):
                entry = copy.deepcopy(VALID)
                del entry["image"]["sha256"]
                entry["image"][kind] = "a" * length
                if length == digits:
                    self.assertEqual(self.read(entry)[0].image.checksum_type, kind)
                else:
                    self.refuse("checksum", entry)

    def test_names_are_unique_for_each_architecture(self):
        """Goal: results cannot be mixed up. Method: the same name twice, then on two of them."""
        self.refuse("more than once", VALID, VALID)
        both = self.read(VALID, {**VALID, "architecture": "aarch64"})
        self.assertEqual([system.full_name for system in both], ["example-1", "example-1-aarch64"])

    def test_unknown_names_list_the_valid_ones(self):
        """Goal: a typing mistake explains itself. Method: select a name that does not exist."""
        both = self.read(VALID, {**VALID, "name": "example-2"})
        self.assertEqual(len(systems.select(both, "x86_64", [])), 2)
        self.assertEqual(systems.select(both, "x86_64", ["example-2"])[0].name, "example-2")
        with self.assertRaisesRegex(systems.SystemsError, "example-1, example-2"):
            systems.select(both, "x86_64", ["example-3"])
