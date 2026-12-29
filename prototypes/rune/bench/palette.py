#!/usr/bin/env python3
"""Exercise the native palette against two projects in a temporary real daemon."""
import argparse
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, click, wait_for


def exercise(home, binary, daemon):
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    for title in ("Alpha", "Beta"):
        repo = home / title
        repo.mkdir()
        (repo / "saturn.toml").write_text(
            f"[commands]\nverify_{title} = 'echo command >> proof'\n\n"
            f"[tests.health_{title}]\nrun = 'echo test >> proof'\n")
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            alpha, beta = [call(ws, "projects.add", name=name, paths=[str(home / name)]) for name in ("Alpha", "Beta")]
            sid = call(ws, "sessions.create", projectId=alpha["id"], kind="shell", title="First shell")["id"]
            proof = home / "Alpha/proof"
            flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
            with Window(binary, home, flags, 1612, 1140, dict(SATURN_URL=url, SATURN_TOKEN=token)) as win:
                def press(key):
                    wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
                    click(win, key)

                def choose(label, *, keyboard=False, cancel=False):
                    win.key("ctrl+shift+p")
                    wait_for(win, lambda e: "palette-search" in e, "palette search")
                    win.x("type", "--delay", "18", label)
                    wait_for(win, lambda e: e.get("palette-choice-0", {}).get("label") == label, label)
                    if cancel:
                        win.key("Escape")
                    elif keyboard:
                        win.key("Return")
                    else:
                        press("palette-choice-0")
                    wait_for(win, lambda e: "palette-search" not in e, "palette close")

                def terminals(show):
                    press("rail-display")
                    label = ("Show" if show else "Hide") + " standalone terminals"
                    rows = wait_for(win, lambda e: "rail-menu" in e, "display menu")
                    press(next(k for k, v in rows.items() if k.startswith("rail-option-") and v.get("label") == label))
                    wait_for(win, lambda e: ("rail-thread-" + sid in e) == show, label)

                press("home-thread-" + sid)
                terminals(True)
                terminals(False)
                print("PASS  standalone terminal display can be enabled and hidden again")
                choose("Run health_Alpha", cancel=True)
                assert not proof.exists()
                choose("Run health_Alpha", keyboard=True)
                eventually(lambda: proof.exists() and proof.read_text().splitlines() == ["test"], "one suite dispatch")
                choose("verify_Alpha")
                eventually(lambda: proof.read_text().splitlines() == ["test", "command"], "one command dispatch")
                print("PASS  active checkout, cancellation, test by name and command by name")
                choose("New shell in Beta")
                shells = eventually(lambda: [r for r in call(ws, "sessions.list") if r["kind"] == "shell"
                                              and r["projectId"] == beta["id"]], "new shell in Beta")
                assert len(shells) == 1
                press("terminal-grid")
                win.x("type", "--delay", "12", "printf selected > where")
                win.key("Return")
                eventually(lambda: (home / "Beta/where").exists(), "terminal targeted to Beta")
                assert (home / "Beta/where").read_text() == "selected"
                assert not (home / "Alpha/where").exists()
                choose("Run health_Beta")
                eventually(lambda: (home / "Beta/proof").is_file(), "new checkout configuration")
                assert (home / "Beta/proof").read_text().splitlines() == ["test"]
                assert proof.read_text().splitlines() == ["test", "command"]
                print("PASS  new shell in another project and per-project action refresh")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-palette-") as root:
        exercise(Path(root), args.binary, args.daemon)
