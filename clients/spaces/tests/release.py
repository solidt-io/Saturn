#!/usr/bin/env python3
"""Exercise unmodified release binaries with keyboard input and a second member.

Only a disposable team, temporary home and private X display are used. No
debug inspector, machine daemon, project or existing membership is needed.
"""
import argparse
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "prototypes/rune/bench"))

from daemon import eventually
from native import Window
from spaces import standalone, team_request


def exercise(binary: Path, server: Path):
    with tempfile.TemporaryDirectory(prefix="spaces-release-") as root:
        home = Path(root)
        with standalone(server, home / "data") as (origin, alice, bob, _):
            def rows(table):
                result = team_request(origin, bob, "/hub/" + table, action="list")
                return result["issues" if table == "issues" else "pages"]

            prefs = home / ".config/saturn-spaces/preferences.json"
            with Window(binary.resolve(strict=True), home, [], 1080, 768) as window:
                def enter(text):
                    window.x("type", "--delay", "8", "--", text)
                    window.wait(0.25)

                window.key("Tab", "Tab", "ctrl+a")
                enter(origin)
                window.key("Return")
                enter(alice)
                window.key("Return")
                eventually(lambda: prefs.is_file() and origin in prefs.read_text(), "login")
                window.key("c")
                enter("Check the calendar")
                window.key("ctrl+s")
                issues = eventually(lambda: rows("issues"), "native issue")
                assert issues[0]["title"] == "Check the calendar"
                window.wait(0.4)
                window.key("d")
                window.wait(0.4)
                window.key("F6", "c")
                enter("Working agreements")
                window.key("ctrl+s")
                docs = eventually(lambda: rows("docs"), "native document")
                assert docs[0]["title"] == "Working agreements"
                assert not (home / "state/token").exists()
                assert not window.socket.exists()
            for key in (alice, bob):
                assert key not in prefs.read_text()
                assert key not in (home / "window.log").read_text(errors="replace")
            print("Verified native release login, task and document through a second member.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--spaces", type=Path, required=True)
    args = parser.parse_args()
    exercise(args.binary, args.spaces)
