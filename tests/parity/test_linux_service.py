"""Verify scripts/install.sh, systemd unit handling and rollback with a native package."""
import hashlib
import json
import os
import platform
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INSTALL_SH = ROOT / "scripts/install.sh"
SATURN_BIN = ROOT / "target/debug/saturn"


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def make_script(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body)
    path.chmod(0o755)


class LinuxServiceInstall(unittest.TestCase):
    def setUp(self):
        if platform.system() != "Linux":
            self.skipTest("Linux-only service installer test")
        temp = tempfile.TemporaryDirectory(prefix="saturn-linux-service-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.home = self.root / "home"
        self.saturn_home = self.root / "saturn-home"
        self.xdg_data = self.home / ".local/share"
        self.xdg_config = self.home / ".config"
        self.stubs = self.root / "stubs"
        self.systemctl_log = self.root / "systemctl.log"
        self.service_active = self.root / "service.active"
        for d in (self.home, self.saturn_home / "config", self.xdg_data, self.xdg_config, self.stubs):
            d.mkdir(parents=True, exist_ok=True)
        (self.saturn_home / "config/config.toml").write_text("[daemon]\nport = 7399\n")

        # Stub systemctl and curl so the test never touches the host user manager or network.
        unit_file = self.xdg_config / "systemd/user/saturnd.service"
        make_script(
            self.stubs / "systemctl",
            f"""#!/bin/sh
echo "$*" >> "{self.systemctl_log}"
case "$*" in
  *"show --property=ExecStart"*)
    [ -f "{unit_file}" ] && awk -F= '/^ExecStart=/ {{sub(/^ExecStart=/, ""); print; exit}}' "{unit_file}" ;;
  *"is-active"*)
    [ -f "{self.service_active}" ] && exit 0 || exit 3 ;;
  *"enable --now"*)
    touch "{self.service_active}" ;;
esac
exit 0
""",
        )
        make_script(self.stubs / "curl", "#!/bin/sh\nexit 1\n")

        self.env = {
            **os.environ,
            "HOME": str(self.home),
            "SATURN_HOME": str(self.saturn_home),
            "XDG_DATA_HOME": str(self.xdg_data),
            "XDG_CONFIG_HOME": str(self.xdg_config),
            "PATH": f"{self.stubs}:{os.environ['PATH']}",
        }

    def make_native_package(self, name: str, version: str, marker: str, channel: str = "stable") -> Path:
        pkg = self.root / name
        (pkg / "bin").mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / "packaging/native/install.py", pkg / "install.py")
        (pkg / "install.py").chmod(0o644)
        # Use the real saturn CLI when built so `saturn desktop --status` and rollback run for real.
        if SATURN_BIN.is_file():
            shutil.copyfile(SATURN_BIN, pkg / "bin/saturn")
            (pkg / "bin/saturn").chmod(0o755)
        else:
            make_script(pkg / "bin/saturn", f"#!/bin/sh\necho saturn-{marker} \"$@\"\n")
        make_script(pkg / "bin/saturnd", f"#!/bin/sh\necho saturnd-{marker} \"$@\"\n")
        make_script(pkg / "bin/saturn-rune", f"#!/bin/sh\necho rune-{marker} \"$@\"\n")
        make_script(pkg / "bin/saturn-spaces-desktop", f"#!/bin/sh\necho spaces-{marker} \"$@\"\n")
        files = {
            str(p.relative_to(pkg)): sha256(p)
            for p in pkg.rglob("*")
            if p.is_file() and p.name != "manifest.json"
        }
        manifest = {
            "format": 2,
            "version": version,
            "channel": channel,
            "commit": f"commit-{marker}",
            "os": platform.system().lower(),
            "arch": platform.machine(),
            "profile": "debug",
            "files": files,
        }
        (pkg / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        return pkg

    def run_install(self, *args: str, check: bool = True) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["bash", str(INSTALL_SH), *args],
            env=self.env,
            capture_output=True,
            text=True,
            check=check,
        )

    def systemctl_calls(self) -> list[str]:
        if not self.systemctl_log.exists():
            return []
        return self.systemctl_log.read_text().splitlines()

    def test_clean_install_retained_service_corruption_guard_and_rollback(self):
        dest = self.saturn_home / "data"
        v1 = self.make_native_package("pkg-v1", "0.2.0", "v1")
        v2 = self.make_native_package("pkg-v2", "0.2.1", "v2")

        # 1. Clean install enables and starts saturnd and configures launchers.
        self.run_install("--native-package", str(v1))
        self.assertEqual(
            subprocess.check_output([str(dest / "app/bin/saturn-rune")], text=True).strip(),
            "rune-v1",
        )
        app_json = json.loads((dest / "app.json").read_text())
        self.assertEqual(app_json["commit"], "commit-v1")
        self.assertEqual(app_json["ref"], "stable")
        self.assertFalse((dest / "app.prev").exists())
        unit = (self.xdg_config / "systemd/user/saturnd.service").read_text()
        self.assertIn(str(dest / "app/bin/saturnd"), unit)
        self.assertIn("KillMode=mixed", unit)
        self.assertTrue((self.home / ".local/bin/saturn").stat().st_mode & stat.S_IXUSR)
        self.assertTrue((self.home / ".local/bin/saturn-desktop").stat().st_mode & stat.S_IXUSR)
        self.assertTrue((self.xdg_data / "applications/saturn.desktop").is_file())
        calls = self.systemctl_calls()
        self.assertIn("--user daemon-reload", calls)
        self.assertIn("--user enable --now saturnd", calls)
        self.assertTrue(self.service_active.exists())

        # Launcher script invokes native saturn-rune even if a previous AppImage remains on disk.
        make_script(dest / "desktop/Saturn.AppImage", "#!/bin/sh\necho old-appimage\n")
        launched = subprocess.check_output(
            [str(self.home / ".local/bin/saturn-desktop"), "--sample", "--bundled"],
            env=self.env,
            text=True,
        ).strip()
        self.assertEqual(launched, "rune-v1 --sample --bundled")
        self.assertTrue((dest / "desktop/Saturn.AppImage").is_file())

        # 2. Upgrade while saturnd is active keeps running service alive and rotates app.prev.
        self.systemctl_log.unlink()
        self.run_install("--native-package", str(v2))
        self.assertEqual(
            subprocess.check_output([str(dest / "app/bin/saturn-rune")], text=True).strip(),
            "rune-v2",
        )
        self.assertEqual(
            subprocess.check_output([str(dest / "app.prev/bin/saturn-rune")], text=True).strip(),
            "rune-v1",
        )
        self.assertEqual(json.loads((dest / "app.json").read_text())["commit"], "commit-v2")
        self.assertEqual(json.loads((dest / "app.prev.json").read_text())["commit"], "commit-v1")
        upgrade_calls = self.systemctl_calls()
        self.assertIn("--user daemon-reload", upgrade_calls)
        self.assertIn("--user enable saturnd", upgrade_calls)
        self.assertFalse(any("restart" in c or "--now" in c for c in upgrade_calls), upgrade_calls)
        self.assertEqual((self.saturn_home / "config/config.toml").read_text(), "[daemon]\nport = 7399\n")

        # 3. Corrupted package fails verification before touching live install or app.prev.
        bad = self.make_native_package("pkg-bad", "0.2.2", "bad")
        (bad / "bin/saturn-rune").write_text("#!/bin/sh\necho tampered\n")
        res = self.run_install("--native-package", str(bad), check=False)
        self.assertNotEqual(res.returncode, 0)
        self.assertEqual(
            subprocess.check_output([str(dest / "app/bin/saturn-rune")], text=True).strip(),
            "rune-v2",
        )
        self.assertEqual(
            subprocess.check_output([str(dest / "app.prev/bin/saturn-rune")], text=True).strip(),
            "rune-v1",
        )

        # 4. Rollback via real `saturn update --apply-rollback` restores v1 and restarts saturnd.
        if SATURN_BIN.is_file():
            self.systemctl_log.unlink()
            subprocess.run(
                [str(SATURN_BIN), "update", "--apply-rollback"],
                env=self.env,
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertEqual(
                subprocess.check_output([str(dest / "app/bin/saturn-rune")], text=True).strip(),
                "rune-v1",
            )
            self.assertEqual(
                subprocess.check_output([str(dest / "app.prev/bin/saturn-rune")], text=True).strip(),
                "rune-v2",
            )
            self.assertEqual(json.loads((dest / "app.json").read_text())["commit"], "commit-v1")
            self.assertEqual(json.loads((dest / "app.prev.json").read_text())["commit"], "commit-v2")
            self.assertIn("--user restart saturnd", self.systemctl_calls())

    def test_legacy_upgrade_to_native_preserves_ui_for_rollback(self):
        if not SATURN_BIN.is_file():
            self.skipTest("Build saturn CLI binary to exercise saturn update --apply-rollback")
        dest = self.saturn_home / "data"
        make_script(dest / "app/bin/saturn-desktop", "#!/bin/sh\necho legacy-desktop\n")
        make_script(dest / "app/bin/saturnd", "#!/bin/sh\necho legacy-daemon\n")
        (dest / "ui").mkdir(parents=True)
        (dest / "ui/index.html").write_text("<title>legacy</title>")
        (dest / "app.json").write_text('{"commit":"legacy-0","time":10,"dirty":false,"ref":"stable"}\n')
        self.service_active.touch()

        v1 = self.make_native_package("pkg-native", "0.2.0", "native")
        self.run_install("--native-package", str(v1))
        self.assertFalse((dest / "ui").exists())
        self.assertEqual((dest / "ui.prev/index.html").read_text(), "<title>legacy</title>")
        self.assertTrue((dest / "app/bin/saturn-rune").is_file())

        subprocess.run(
            [str(SATURN_BIN), "update", "--apply-rollback"],
            env=self.env,
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertEqual((dest / "ui/index.html").read_text(), "<title>legacy</title>")
        self.assertTrue((dest / "app/bin/saturn-desktop").is_file())
        self.assertEqual(json.loads((dest / "app.json").read_text())["commit"], "legacy-0")


if __name__ == "__main__":
    unittest.main()
