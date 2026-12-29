import json
import tempfile
from pathlib import Path
import unittest

from audit import audit, check_matrix, packages, retirement, workflows
from baseline import BASELINE


class Inventory(unittest.TestCase):
    def setUp(self):
        self.rows = workflows()
        self.fixture = json.loads(BASELINE.read_text())

    def test_inventory_preserves_shipping_surfaces(self):
        result = audit(self.rows, self.fixture)
        self.assertEqual(result["errors"], [])
        main = self.fixture["main"]
        self.assertEqual(len(main["methods"]), 193)
        self.assertEqual(len(main["actions"]), 52)
        self.assertEqual(len(main["mcp"]), 32)
        self.assertIn("pane", main["pluginApi"])
        self.assertEqual(main["actions"]["pane.moveDown"], "Ctrl+Alt+Shift+ArrowDown")
        self.assertIn("Shift+n", main["sessionPrefix"])
        self.assertEqual(main["windowKeys"]["Shift+h"], "move Left")
        self.assertNotIn("dir", main["windowKeys"])
        self.assertEqual(len(main["windowKeys"]), 31)
        self.assertEqual(result["owners"]["windowKeys"]["Shift+h"], "keys-window")
        self.assertEqual(result["owners"]["methods"]["sessions.search"], "history")
        self.assertEqual(result["owners"]["cliUsage"]["update --rollback"], "desktop-updates")
        self.assertEqual(result["owners"]["pluginApi"]["pane"], "extensions")
        for kind, entries in main.items():
            self.assertEqual(set(entries), set(result["owners"][kind]))
            self.assertTrue(all(result["owners"][kind].values()), kind)

    def test_only_shipped_daemon_entry_points_count_as_mcp_providers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("shared", "desktop", "unshipped"):
                package = root / name
                package.mkdir()
                (package / "plugin.toml").write_text(f'id = "{name}"\n[entry]\nmcp = "mcp.rn"\n')
                (package / "mcp.rn").write_text(f'mcp::bind("{name}", "test.action")')
            (root / "distribution.toml").write_text(
                'daemon = ["shared"]\ndesktop = ["shared", "desktop"]\n')
            shipped = packages(root)
            self.assertEqual(shipped["shared"]["hosts"], ["daemon", "desktop"])
            self.assertEqual(shipped["shared"]["tools"], {"shared": "test.action"})
            self.assertEqual(shipped["desktop"]["tools"], {})
            self.assertNotIn("unshipped", shipped)

    def test_untracked_shortcut_or_event_is_not_credited_by_its_rpc_family(self):
        main = self.fixture["main"]
        main["events"].append("chat.unreviewed")
        main["actions"]["new.action"] = "Ctrl+F1"
        errors = check_matrix(self.rows, main)
        self.assertEqual(errors, [
            "Unassigned baseline surface action.new.action",
            "Unassigned baseline surface event.chat.unreviewed",
        ])

    def test_missing_and_duplicate_owners_fail(self):
        owner = next(row for row in self.rows if "mobile.index" in row["surface"])
        self.rows.remove(owner)
        errors = check_matrix(self.rows, self.fixture["main"])
        self.assertTrue(any("mobile.index" in error for error in errors))
        self.rows.extend([owner, dict(owner, id="second")])
        errors = check_matrix(self.rows, self.fixture["main"])
        self.assertTrue(any("already belongs" in error for error in errors))

    def test_retirement_requires_platform_evidence(self):
        mobile = {"id":"chat", "platform":"mobile", "status":"device", "remaining":"Upgrade test"}
        desktop = dict(mobile, platform="desktop", status="verified")
        self.assertTrue(retirement([mobile,desktop], "all"))
        self.assertTrue(retirement([mobile,desktop], "mobile"))
        self.assertFalse(retirement([mobile,desktop], "desktop"))
        self.assertTrue(retirement([desktop], "service"))


if __name__ == "__main__":
    unittest.main()
