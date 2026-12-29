"""Exercise the same installer shipped in a preview, with no machine-specific services."""
import importlib.util
import json
import os
import platform
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('install', ROOT / 'packaging/native/install.py')
install = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(install)


class NativePreview(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        home = Path(temp.name)
        env = patch.dict(os.environ, SATURN_HOME=str(home))
        env.start()
        self.addCleanup(env.stop)
        self.root = install.data_root()
        self.assertEqual(self.root, home / "data/native")
        self.config = home / "config/config.toml"
        self.config.parent.mkdir()
        self.config.write_text("untouched")
        self.source = home / "preview"
        (self.source / "bin").mkdir(parents=True)
        for name in ["bin/saturn", "bin/saturnd", "bin/saturn-rune", "install.py"]:
            f = self.source / name
            f.write_text(name)
            f.chmod(0o700)
        self.manifest = self.source / "manifest.json"
        self.client = self.source / "bin/saturn-rune"
        self.bundle()

    def bundle(self, version=1):
        metadata = {
            "format": version, "arch": platform.machine(), "os": platform.system().lower(),
            "files": {str(p.relative_to(self.source)): install.sha256(p)
                      for p in self.source.rglob("*") if p.is_file() and p != self.manifest},
        }
        self.manifest.write_text(json.dumps(metadata))

    def test_spaces_is_required_in_new_packages_and_upgrade_from_v1_is_reversible(self):
        install.install(self.source, self.root)
        self.bundle(2)
        with self.assertRaises(ValueError):
            install.install(self.source, self.root)
        spaces = self.source / "bin/saturn-spaces-desktop"
        spaces.write_text("native spaces")
        spaces.chmod(0o700)
        self.bundle(2)
        install.install(self.source, self.root)
        current = self.root / "current/bin/saturn-spaces-desktop"
        self.assertEqual(current.read_text(), "native spaces")
        install.rollback(self.root)
        self.assertFalse(current.exists())
        self.assertTrue((self.root / "current/bin/saturn-rune").exists())

    def test_upgrade_rollback_and_repeat_preserve_services_and_preferences(self):
        install.install(self.source, self.root)
        with self.assertRaises(ValueError):
            install.rollback(self.root)
        current = self.root / "current/bin/saturn-rune"
        self.assertEqual(current.read_text(), "bin/saturn-rune")
        self.client.write_text("revision 2")
        self.bundle()
        for _ in range(2):
            install.install(self.source, self.root)
            self.assertEqual(current.read_text(), "revision 2")
        install.rollback(self.root)
        self.assertEqual(current.read_text(), "bin/saturn-rune")
        install.rollback(self.root)
        self.assertEqual(current.read_text(), "revision 2")
        self.assertEqual(self.config.read_text(), "untouched")
        self.assertFalse((self.root.parent.parent / "state").exists())

    def test_failure_during_activation_preserves_both_links_and_recovers_a_crash(self):
        for version in [1, 2]:
            self.client.write_text(f"revision {version}")
            self.bundle()
            install.install(self.source, self.root)
        current = install.selected(self.root, "current")
        previous = install.selected(self.root, "previous")
        self.client.write_text("revision 3")
        self.bundle()
        real_replace = os.replace

        def fail_current(src, dest):
            if dest == self.root / "current":
                raise OSError("simulated activation failure")
            return real_replace(src, dest)

        with patch.object(install.os, "replace", side_effect=fail_current):
            with self.assertRaisesRegex(OSError, "simulated activation"):
                install.install(self.source, self.root)
        self.assertEqual(install.selected(self.root, "current"), current)
        self.assertEqual(install.selected(self.root, "previous"), previous)
        self.assertFalse((self.root / ".switch.json").exists())

        journal = self.root / ".switch.json"
        journal.write_text(json.dumps({"current": current, "previous": previous, "target": "e" * 64}))
        install.set_pointer(self.root, "previous", current)
        with install.locked(self.root):
            self.assertEqual(install.selected(self.root, "previous"), previous)
            with self.assertRaises(BlockingIOError):
                install.rollback(self.root)
        self.assertFalse(journal.exists())
        install.rollback(self.root)
        self.assertEqual(install.selected(self.root, "current"), previous)
        self.assertEqual(install.selected(self.root, "previous"), current)

    def test_corruption_rejected_before_switching(self):
        install.install(self.source, self.root)
        current = self.root / "current/bin/saturn-rune"
        self.client.write_text("unknown revision")
        with self.assertRaises(ValueError):
            install.install(self.source, self.root)
        self.assertEqual(current.read_text(), "bin/saturn-rune")
        self.bundle()
        install.install(self.source, self.root)
        (self.root / "previous/bin/saturn").write_text("corrupted")
        with self.assertRaises(ValueError):
            install.rollback(self.root)
        self.assertEqual(current.read_text(), "unknown revision")

    def test_rejects_escaping_paths_wrong_host_and_links(self):
        data = json.loads(self.manifest.read_text())
        self.manifest.write_text(json.dumps({**data, "arch": "other"}))
        with self.assertRaises(ValueError):
            install.install(self.source, self.root)
        for name in ["../config/config.toml", str(self.config)]:
            files = {**data["files"], name: install.sha256(self.config)}
            self.manifest.write_text(json.dumps({**data, "files": files}))
            with self.assertRaises(ValueError):
                install.install(self.source, self.root)
        self.client.unlink()
        self.client.symlink_to(self.config)
        self.bundle()
        with self.assertRaises(ValueError):
            install.install(self.source, self.root)
        self.assertFalse((self.root / "current").exists())
        self.assertEqual(self.config.read_text(), "untouched")


if __name__ == "__main__":
    unittest.main()
