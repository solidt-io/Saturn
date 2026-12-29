#!/usr/bin/env python3
"""Verify component replacement and desktop-only consent using native windows."""
import argparse
import shutil
import tempfile
from pathlib import Path
from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from workspace import ROOT, OUT, click, wait_for, replace, elements
from native import Window


def sample(home, binary):
    ui = home / "ui.rn"
    default = (ROOT / "ui.rn").read_text()
    minimal = (ROOT.parents[1] / "examples/rune/profiles/minimal/ui.rn").read_text()
    ui.write_text(default)
    args = ["--sample", "--ui", ui, "--inspect-socket", home / "rune.sock"]
    with Window(binary, home, args, 1680, 980) as win:
        try:
            wait_for(win, lambda e: "chat-input" in e, "chat")
            click(win, "chat-input")
            win.x("type", "--delay", "18", "Stay in this window")
            replace(ui, minimal)
            tree = wait_for(win, lambda e: "chat-input" in e and "rail-slot" in e and
                            e["rail-slot"]["rect"][2] == 250 and "titlebar" not in e, "minimal profile")
            assert tree["chat-input"]["text"] == "Stay in this window"
            assert "rail-settings" not in tree
            assert tree["editor-path"]["text"] == ".gitignore"
            win.wait(0.35)
            win.snap(OUT / "minimal.png")
            win.x("type", "--delay", "18", " please")
            win.key("ctrl+alt+i")
            assert "inspector-panel" not in elements(win)
            replace(ui, minimal.replace('ui::disable("inspector")', 'ui::disable("root")'))
            wait_for(win, lambda e: "diagnostic" in e and "chat-input" in e, "rejected invalid provider")
            replace(ui, default)
            tree = wait_for(win, lambda e: "diagnostic" not in e and "titlebar" in e and
                            "rail-settings" in e, "restored default providers")
            assert tree["chat-input"]["text"] == "Stay in this window please"
            assert "chat-message-wiki-report" in tree
            print("Verified root, sidebar, tabbed lists, messages, composer, inspector opt-out, bad edits and drafts.")
        except Exception:
            win.snap(OUT / "component-error.png")
            print([e.get("text") for e in win.inspect()["tree"]["elements"] if "diagnostic" in e["path"]])
            raise


def panel(home, binary, daemon):
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    package = config / "extensions/cycle-planner"
    shutil.copytree(ROOT.parents[1] / "examples/rune/extensions/cycle-planner", package)
    repo = home / "demo"
    repo.mkdir()
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}", open_timeout=10, close_timeout=4) as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")
            sid = call(ws, "sessions.create", projectId=project["id"], kind="shell", title="Panel test")["id"]
            install = dict(op="install", id="cycle-planner", workspace=project["id"], editable=True)
            preview = call(ws, "packages.preview", **install)
            call(ws, "packages.apply", **install, approval=preview["approval"])
            args = ["--live", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)

            def cycles():
                return call(ws, "packages.read", id="cycle-planner", command="cycles", workspace=project["id"], args={})

            with Window(binary, home, args, 1536, 1050, env) as win:
                def press(key):
                    tree = wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
                    x, y, w, h = tree[key]["rect"]
                    if y+h/2 > win.height-20:
                        win.x("mousemove", 960, 860, "click", "--repeat",
                              max(2, round((y + h - win.height + 110) / 55)), "5")
                        win.wait(0.35)
                    click(win, key)

                def press_label(title):
                    tree = wait_for(win, lambda e: any(v.get("label") == title and not v.get("inert")
                                    for v in e.values()), title)
                    press(next(k for k, v in tree.items() if v.get("label") == title))

                try:
                    press("home-thread-" + sid)
                    press("rail-settings")
                    press("settings-plugins")
                    press("package-tab-local")
                    press("local-cycle-planner-info")
                    assert not any(e.get("label") == "Cycle Planner" for e in elements(win).values())
                    press("local-cycle-planner-develop")
                    press("local-cancel")
                    assert not cycles()
                    press("local-cycle-planner-develop")
                    press("local-confirm")
                    wait_for(win, lambda e: "local-cycle-planner-disable" in e, "desktop activation")
                    win.snap(OUT / "local-packages.png")
                    press_label("Cycle Planner")
                    wait_for(win, lambda e: "package-panel-cycles" in e, "new panel")
                    press_label("Name of the next cycle")
                    win.x("type", "--delay", "35", "Milestone")
                    press_label("Create cycle")
                    eventually(cycles, "create a cycle via the panel")
                    assert cycles()[0][1] == "Milestone"
                    press_label("New card title — choose a cycle below")
                    win.x("type", "--delay", "35", "Review approval flow")
                    press_label("Add card")
                    eventually(lambda: cycles()[0][3] == "Review approval flow", "create a card")
                    win.wait()
                    win.snap(OUT / "cycle-planner.png")
                    script = package / "ui.rn"
                    original = script.read_text()
                    replace(script, "pub fn layout(){broken")
                    win.wait(1.1)
                    assert "package-panel-cycles" in elements(win)
                    replace(script, original.replace("Cycle Planner", "Sprint Planner"))
                    wait_for(win, lambda e: e.get("package-panel-cycles", {}).get("label") == "Sprint Planner", "live panel edit")
                    assert len(cycles()) == 1
                    press("panel-split")
                    tree = wait_for(win, lambda e: "panel-close-cycles" in e and "terminal-grid" in e,
                                    "plugin alongside terminal")
                    assert tree["package-panel-cycles"]["rect"][0] > tree["terminal-grid"]["rect"][0]
                    # A second client writes data. The open panel must wake up
                    # from invalidation without a page change or manual reload.
                    call(ws, "packages.run", id="cycle-planner", command="create",
                         workspace=project["id"], args={"name": "Ready"})
                    wait_for(win, lambda e: any(v.get("label") == "Move here" for v in e.values()),
                             "new cycle from another client")
                    press_label("Move here")
                    eventually(lambda: len(cycles()) == 2 and cycles()[1][3] == "Review approval flow",
                               "moved card on the other client")
                    assert cycles()[0][3] is None
                    win.wait(0.35)
                    win.snap(OUT / "pinned-planner.png")
                    press("panel-close-cycles")
                    assert "terminal-grid" in elements(win)
                    assert "package-panel-cycles" not in elements(win)
                    print("Verified pinned panel, separate live terminal, database change from a second client and card move.")
                    press("rail-settings")
                    press("settings-plugins")
                    press("package-tab-local")
                    press("local-cycle-planner-disable")
                    wait_for(win, lambda e: "local-cycle-planner-enable" in e, "disable panel")
                    assert len(cycles()) == 2
                    press("local-saturn.sql-disable")
                    wait_for(win, lambda e: "local-saturn.sql-enable" in e, "disable editor plugin")
                    print("Verified independent desktop authorization, SQL view, user actions, live edits and opt-out.")
                except Exception:
                    win.snap(OUT / "panel-error.png")
                    print([k for k in elements(win) if k.startswith(("local-", "panel:", "submit-", "rail-link-"))])
                    raise

            (home / "rune.sock").unlink(missing_ok=True)
            with Window(binary, home, args, 1536, 1050, env) as win:
                wait_for(win, lambda e: "home-thread-" + sid in e, "same session")
                click(win, "rail-settings")
                click(win, "settings-plugins")
                click(win, "package-tab-local")
                wait_for(win, lambda e: "local-cycle-planner-enable" in e and "local-saturn.sql-enable" in e,
                         "disabled plugins stay off")
                assert cycles()[0][1] == "Milestone"
                assert cycles()[1][1:4] == ["Ready", 1, "Review approval flow"]
                print("Verified opt-out across restart and retained daemon data.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--only", choices=["panel", "sample"])
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    if args.only != "panel":
        with tempfile.TemporaryDirectory(prefix="saturn-component-") as root:
            sample(Path(root), args.binary)
    if args.only != "sample":
        with tempfile.TemporaryDirectory(prefix="saturn-panels-") as root:
            panel(Path(root), args.binary, args.daemon)
