import base64
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("release", Path(__file__).with_name("update-release.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ReleaseMetadata(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        (self.root / ".github").mkdir()
        self.paths = [self.root / "tuckin.json", self.root / ".github/release.json"]
        documents = [
            {"version": "1.0.0", "license": "Apache-2.0", "architecture": {"64bit": {}}},
            {"version": "1.0.0", "archives": {}},
        ]
        for path, document in zip(self.paths, documents):
            path.write_text(json.dumps(document), encoding="utf-8")
        self.sums = "\n".join(
            f"{digit * 64}  tuckin-{platform}.{extension}"
            for digit, platform, extension in [
                ("1", "windows-x86_64", "zip"),
                ("2", "linux-x86_64", "tar.gz"),
                ("3", "macos-aarch64", "tar.gz"),
            ]
        )

    def test_one_release_updates_both_consumers_and_repeats_without_writes(self):
        self.assertEqual(release.update(self.root, "v2.0.0", self.sums, "example/fork"),
                         ["tuckin.json", ".github/release.json"])
        scoop, nix = [json.loads(path.read_text()) for path in self.paths]
        self.assertEqual(scoop["license"], "Apache-2.0")
        self.assertEqual(scoop["architecture"]["64bit"]["hash"], "1" * 64)
        self.assertIn("example/fork/releases/download/v2.0.0", scoop["architecture"]["64bit"]["url"])
        self.assertEqual(nix["repository"], "example/fork")
        self.assertEqual(nix["archives"]["x86_64-linux"]["hash"],
                         "sha256-" + base64.b64encode(bytes.fromhex("2" * 64)).decode())
        before = [path.read_bytes() for path in self.paths]
        self.assertEqual(release.update(self.root, "v2.0.0", self.sums, "example/fork"), [])
        self.assertEqual([path.read_bytes() for path in self.paths], before)

    def test_older_release_cannot_replace_newer_metadata(self):
        release.update(self.root, "v2.0.0", self.sums)
        before = [path.read_bytes() for path in self.paths]
        self.assertEqual(release.update(self.root, "v1.9.9", self.sums), [])
        self.assertEqual([path.read_bytes() for path in self.paths], before)

    def test_invalid_or_missing_checksums_leave_both_files_unchanged(self):
        before = [path.read_bytes() for path in self.paths]
        for tag, sums in [("2.0.0", self.sums), ("v2.0.0", "bad"),
                          ("v2.0.0", self.sums.splitlines()[0]),
                          ("v2.0.0", self.sums + "\n" + self.sums.splitlines()[0])]:
            with self.subTest(tag=tag, sums=sums):
                with self.assertRaises((ValueError, KeyError)):
                    release.update(self.root, tag, sums)
                self.assertEqual([path.read_bytes() for path in self.paths], before)


if __name__ == "__main__":
    unittest.main()
