#!/usr/bin/env python3
"""Check the desktop layout opt-in with a real daemon whose Rune worker stays off."""
import argparse
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, local_daemon
from native import Window
from workspace import ROOT, OUT, click, elements, near, replace, wait_for


def exercise(home, binary, daemon):
    config = home / "config"
    config.mkdir()
    original = "[daemon]\nshell='/bin/sh'\n[rune]\nenabled=false\n"
    (config / "config.toml").write_text(original)
    layout = config / "ui.rn"
    bundled = (ROOT / "ui.rn").read_text()
    right = (ROOT / "examples/right.rn").read_text()
    OUT.mkdir(exist_ok=True, parents=True)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)

        def window(*args):
            socket = home / "rune.sock"
            socket.unlink(missing_ok=True)
            window = Window(binary, home, ["--live", *args, "--inspect-socket", socket], 1500, 1000, env)
            # Exercise discovery without the fixture's normal explicit UI directory.
            window.env.pop("SATURN_RUNE_DIR")
            return window

        def at(win, right_side):
            expected = (1160, 0, 340) if right_side else (0, 0, 270)
            wait_for(win, lambda e: "rail-slot" in e and near(e["rail-slot"]["rect"][:3], expected),
                     "right sidebar" if right_side else "default sidebar")

        def settings(win):
            click(win, "rail-settings")
            click(win, "settings-layout")
            return wait_for(win, lambda e: "settings-source" in e, "layout editor")

        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            assert not call(ws, "hello").get("rune")
            with window() as win:
                at(win, False)
                initial = settings(win)
                assert "script-personal" in initial and "script-save" not in initial
                win.snap(OUT / "layout-personal.png")
                click(win, "script-right")
                click(win, "script-personal")
                assert not layout.exists()
                assert "script-save" in elements(win) and "script-dirty" in elements(win)
                click(win, "script-save")
                at(win, True)
                assert layout.read_text() == right
                replace(layout, bundled)
                at(win, False)
                replace(layout, right)
                at(win, True)
            with window("--bundled") as win:
                at(win, False)
                recovery = settings(win)
                assert "script-personal" not in recovery and "script-save" not in recovery
            with window() as win:
                at(win, True)
                active = settings(win)
                assert "script-personal" in active and "script-save" in active
                click(win, "script-personal")
                at(win, False)
                assert layout.read_text() == right
                assert "script-save" not in elements(win)
            with window() as win:
                at(win, False)
                assert "script-personal" in settings(win)
                click(win, "script-personal")
                at(win, True)
                assert layout.read_text() == right
            assert not call(ws, "hello").get("rune")
            assert (config / "config.toml").read_text() == original
            assert not (config / "init.rn").exists()
            print("Verified personal layout opt-in, hot reload, recovery mode, restart, opt-out and an unchanged daemon.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-personal-") as root:
        exercise(Path(root), args.binary, args.daemon)
