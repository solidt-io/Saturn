#!/usr/bin/env python3
"""Real Rune UI and saturnd. Exercise package consent, hot edits and retention."""
import argparse
from pathlib import Path
import shutil
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, OUT, click, wait_for, elements, replace


def exercise(home, binary, daemon, out):
    out.mkdir(parents=True, exist_ok=True)
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = home / "demo"
    repo.mkdir()
    package = config / "extensions/cycle-planner"
    shutil.copytree(ROOT.parents[1] / "examples/rune/extensions/cycle-planner", package)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")
            sid = call(ws, "sessions.create", projectId=project["id"], kind="shell", title="Package test")["id"]
            args = ["--live", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1496, 1050, env) as win:
                def press(key):
                    tree = wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
                    x, y, w, h = tree[key]["rect"]
                    if y+h/2 > win.height-20:
                        win.x("mousemove", 960, 860, "click", "--repeat",
                              max(2, round((y + h - win.height + 110) / 55)), "5")
                        win.wait(0.35)
                    click(win, key)

                def shown(key):
                    return wait_for(win, lambda e: key in e and not e[key].get("inert"), key)

                def packages():
                    return {p["id"]: p for p in call(ws, "packages.list")["packages"]}

                try:
                    press("home-thread-" + sid)
                    press("rail-settings")
                    press("settings-plugins")
                    tree = shown("installed-window-saturn.sql")
                    actual = {k[len("installed-daemon-"):] for k in tree if k.startswith("installed-daemon-")}
                    expected = {p["id"] for p in packages().values() if p["installed"]}
                    assert expected == actual, (expected, actual)
                    assert "installed-daemon-cycle-planner" not in tree
                    assert "installed-window-cycle-planner" not in tree
                    assert "installed-bar-session-status" in tree
                    assert "installed-classic-nord" in tree
                    assert "Disabled" in tree["installed-daemon-mistral-vibe"]["label"]
                    win.wait(.3)
                    win.snap(out / "installed.png")
                    press("installed-disabled")
                    tree = shown("installed-daemon-mistral-vibe")
                    assert "installed-daemon-tasks" not in tree
                    press("installed-all")
                    press("installed-query")
                    win.x("type", "--delay", "18", "mistral")
                    wait_for(win, lambda e: "installed-daemon-mistral-vibe" in e and
                             "installed-daemon-tasks" not in e, "one filtered list")
                    press("installed-clear")
                    press("installed-window-saturn.sql")
                    shown("local-saturn.sql-disable")
                    press("package-tab-features")
                    shown("feature-cycle-planner-install")
                    assert not packages()["cycle-planner"]["installed"]
                    win.snap(out / "features.png")
                    press("feature-cycle-planner-install")
                    shown("package-confirm")
                    win.snap(out / "consent.png")
                    assert not call(ws, "storage.list")
                    press("package-cancel")
                    assert not packages()["cycle-planner"]["installed"]
                    press("feature-cycle-planner-details")
                    press("feature-source")
                    shown("copy-code-actions.rn")
                    press("feature-source")
                    press("feature-editable")
                    press("package-confirm")
                    eventually(lambda: packages()["cycle-planner"]["editable"], "live install")
                    press("package-tab-installed")
                    shown("installed-daemon-cycle-planner")
                    assert "installed-window-cycle-planner" not in elements(win)
                    press("installed-daemon-cycle-planner")
                    press("feature-command-create")
                    press("package-arguments")
                    win.key("ctrl+a")
                    win.x("type", "--delay", "18", '{"name":"Build"}')
                    press("package-run")

                    def cycles():
                        return call(ws, "packages.run", id="cycle-planner", command="cycles",
                                    workspace=project["id"], args={})

                    eventually(cycles, "the submitted cycle")
                    assert cycles()[0][1] == "Build"
                    source = package / "actions.rn"
                    original = source.read_text()
                    replace(source, 'pub fn setup( {')
                    eventually(lambda: call(ws, "packages.list")["error"], "syntax diagnostics")
                    assert cycles()[0][1] == "Build"
                    replace(source, original.replace("Create a cycle", "Add iteration"))
                    eventually(lambda: not call(ws, "packages.list")["error"], "package recovery")
                    wait_for(win, lambda e: "Add iteration" in e.get("feature-command-create", {}).get("label", ""),
                             "the newly loaded command label")
                    press("feature-all")
                    press("package-tab-storage")
                    store = call(ws, "storage.list")[0]
                    press("store-backup-" + store["id"])
                    eventually(lambda: call(ws, "storage.list")[0]["backups"], "backup")
                    win.wait(0.3)
                    win.snap(out / "storage.png")
                    press("package-tab-workflows")
                    shown("workflow-saturn.implement")
                    win.snap(out / "workflows.png")
                    press("package-tab-features")
                    press("feature-filter")
                    win.x("type", "--delay", "20", "tasks")
                    press("feature-tasks-disable")
                    press("package-confirm")
                    eventually(lambda: not packages()["tasks"]["enabled"], "Tasks opt-out")
                    wait_for(win, lambda e: "rail-link-0" not in e, "removal of disabled navigation")
                    press("feature-tasks-enable")
                    press("package-confirm")
                    shown("rail-link-0")
                    assert cycles()[0][1] == "Build"
                    press("settings-close")
                    shown("terminal-grid")
                    assert any(s["id"] == sid and s["status"] != "exited" for s in call(ws, "sessions.list"))
                    print("Verified local package consent, code reload, plugin SQL, backups, workflows and Tasks restoration.")
                except Exception:
                    win.snap(out / "packages-error.png")
                    print("Visible controls", list(elements(win))[-60:])
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-package-window-") as root:
        exercise(Path(root), options.binary, options.daemon, options.out)
