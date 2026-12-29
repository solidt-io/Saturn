#!/usr/bin/env python3
"""A third-party SQL panel can take over Tasks, go away and return intact."""
import argparse
import shutil
import tempfile
from pathlib import Path

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, OUT, click, wait_for, elements, replace


def exercise(home, binary, daemon):
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = home / "repo"
    repo.mkdir()
    source = config / "extensions/shortlist"
    shutil.copytree(ROOT.parents[1] / "examples/rune/extensions/shortlist", source)
    script = source / "ui.rn"
    original = script.read_text()
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            pid = call(ws, "projects.add", paths=[str(repo)], name="Saturn")["id"]
            sid = call(ws, "sessions.create", projectId=pid, kind="shell", title="Live shell")["id"]
            task = call(ws, "board.create", project=pid, title="Private ticket")
            call(ws, "pty.input", id=sid, data="marker=kept\r")

            def change(op, **extras):
                data = dict(id="shortlist", op=op, **extras)
                approval = call(ws, "packages.preview", **data)["approval"]
                return call(ws, "packages.apply", **data, approval=approval)

            def items():
                return call(ws, "packages.read", id="shortlist", command="all", args={}, workspace=pid)

            def package(name):
                return next(p for p in call(ws, "packages.list")["packages"] if p["id"] == name)

            args = ["--live", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1632, 1080, env) as win:
                def show(key):
                    return wait_for(win, lambda e: key in e and not e[key].get("inert"), key)

                def original_card():
                    key = "task-card-" + task["ref"]
                    eventually(lambda: any(e.get("key") == key and e.get("label") == "Private ticket"
                                           for e in win.inspect()["tree"]["elements"]), key)

                def press(key):
                    show(key)
                    click(win, key)

                def label(title):
                    tree = wait_for(win, lambda e: any(v.get("label") == title and not v.get("inert")
                                    for v in e.values()), title)
                    press(next(k for k, v in tree.items() if v.get("label") == title))

                def local():
                    press("rail-settings")
                    press("settings-plugins")
                    press("package-tab-local")

                try:
                    press("home-thread-" + sid)
                    press("rail-link-0")
                    original_card()
                    show("workspace-task-sidebar")
                    change("install", workspace=pid, editable=True)
                    assert package("tasks")["replacedBy"] == "shortlist"
                    wait_for(win, lambda e: "page-tasks" not in e and "rail-link-0" not in e,
                             "hide the old renderer until separately approved on the desktop")
                    assert not items()
                    print("A daemon cannot activate the desktop half of a replacement.")
                    local()
                    press("local-shortlist-info")
                    press("local-shortlist-develop")
                    press("local-confirm")
                    show("local-shortlist-disable")
                    press("package-tab-installed")
                    tree = show("installed-pair-shortlist")
                    for host in ("window", "daemon"):
                        assert "Replaced" in tree[f"installed-{host}-tasks"]["label"]
                    assert sum(row.get("label") == "Shortlist" for row in tree.values()) == 1
                    press("rail-link-0")
                    tree = show("package-panel-tasks")
                    assert tree["package-panel-tasks"]["label"] == "Shortlist"
                    assert "workspace-task-sidebar" not in tree
                    label("One thing to finish")
                    win.x("type", "--delay", "25", "Review PR")
                    label("Add item")
                    eventually(lambda: items() and items()[0][1] == "Review PR", "insert through plugin")
                    label("Finish")
                    eventually(lambda: items()[0][2] == 1, "mark completed")
                    label("Reopen")
                    eventually(lambda: items()[0][2] == 0, "reopen checklist item")
                    print("A separate SQL package owns the Tasks destination and its actions.")
                    replace(script, "pub fn layout(){broken")
                    win.wait(.7)
                    assert "package-panel-tasks" in elements(win)
                    replace(script, original.replace('"Shortlist"', '"To do today"'))
                    wait_for(win, lambda e: e.get("package-panel-tasks", {}).get("label") == "To do today",
                             "hot reload inside the live page")
                    win.wait(.35)
                    win.snap(OUT / "page-replacement.png")
                    press("rail-settings")
                    press("settings-components")
                    press("command-filter")
                    win.x("type", "--delay", "18", "shortlist")
                    inspected = show("component-view.tasks")["component-view.tasks"]["label"]
                    assert "shortlist · ui.rn:" in inspected and "query all" in inspected, inspected
                    assert "submit toggle" in inspected and "view.board" in inspected, inspected
                    assert "Ctrl+Shift+B" in inspected, inspected
                    win.snap(OUT / "page-inspector.png")
                    press("component-package-view.tasks")
                    show("local-edit-shortlist-ui.rn")
                    print("Inspected the effective package, shortcut, query, actions and source.")
                    press("local-shortlist-disable")
                    show("local-shortlist-enable")
                    assert "rail-link-0" not in elements(win)
                    assert items()[0][1] == "Review PR"
                    press("package-tab-installed")
                    press("installed-partial")
                    tree = show("installed-pair-shortlist")
                    assert "Off" in tree["installed-window-shortlist"]["label"]
                    assert "On" in tree["installed-daemon-shortlist"]["label"]
                    win.snap(OUT / "page-split-permissions.png")
                    change("disable")
                    press("rail-link-0")
                    show("workspace-task-sidebar")
                    original_card()
                    assert call(ws, "board.get", ref=task["ref"])["title"] == "Private ticket"
                    print("Turning the extension off brought back the original page and Markdown ticket.")
                    local()
                    press("local-shortlist-enable")
                    show("local-shortlist-disable")
                    change("enable")
                    press("rail-link-0")
                    show("package-panel-tasks")
                    show("page-tasks")
                    assert items()[0][1] == "Review PR"
                    call(ws, "pty.input", id=sid, data="printf %s \"$marker\" > after-swap\r")
                    proof = repo / "after-swap"
                    eventually(lambda: proof.exists() and proof.read_text() == "kept", "same shell")
                    print("Retained SQL, one live shell and a separate approval for each host.")
                except Exception:
                    win.snap(OUT / "page-replacement-error.png")
                    print([(k, v.get("label")) for k, v in elements(win).items()
                           if k.startswith(("page-", "task-card", "local-", "rail-link", "package-",
                                            "installed-", "submit-", "panel:", "settings-error"))][-35:])
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-view-") as root:
        exercise(Path(root), args.binary, args.daemon)
