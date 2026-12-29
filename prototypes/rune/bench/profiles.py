#!/usr/bin/env python3
"""Switch distributions on a live PTY and reopen a named desktop profile."""
import argparse
import json
from pathlib import Path
import tempfile
from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from workspace import ROOT, OUT, click, wait_for, replace, elements
from native import Window


def exercise(home, binary, daemon):
    config = home / "config"
    profile = config / "profiles/studio"
    profile.mkdir(parents=True)
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    (profile / "desktop.toml").write_text("profile='standard'\n")
    script = profile / "ui.rn"
    original = (ROOT / "examples/right.rn").read_text()
    script.write_text(original)
    project = home / "work"
    project.mkdir()
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}",open_timeout=10,close_timeout=4) as ws:
            item = call(ws, "projects.add", paths=[str(project)], name="Profiles")
            sid = call(ws, "sessions.create", projectId=item["id"], kind="shell", title="Profile change")["id"]
            original_catalog = call(ws, "packages.list")["revision"]

            def window(*more):
                (home / "rune.sock").unlink(missing_ok=True)
                args=["--live", "--window-id","main-workspace",*more,"--inspect-socket",home / "rune.sock"]
                return Window(binary,home,args,1710,1060,dict(SATURN_URL=url,SATURN_TOKEN=token))

            def enter(win):
                key="home-thread-"+sid
                wait_for(win, lambda e:key in e, "shell entry")
                click(win,key)
                wait_for(win, lambda e:"terminal-grid" in e, "open shell")

            def at(win,rail):
                return wait_for(win, lambda e:"terminal-grid" in e and
                    e.get("rail-slot",{}).get("rect",[0,0,0])[2] == rail, f"{rail}px sidebar")

            def settings(win):
                if "rail-settings" in elements(win):
                    click(win,"rail-settings")
                    click(win,"settings-layout")
                else:
                    click(win,next(k for k,v in elements(win).items() if v.get("label")=="Layout"))
                return wait_for(win, lambda e:"settings-source" in e, "layout editor")

            with window("--profile","studio") as win:
                try:
                    enter(win)
                    at(win,340)
                    click(win,"terminal-grid")
                    win.x("type","--delay","22","echo pinned > sta")
                    settings(win)
                    click(win,"script-right")
                    click(win,"profile-minimal")
                    at(win,250)
                    assert "titlebar" not in elements(win)
                    click(win,"terminal-grid")
                    win.x("type","--delay","22","te")
                    win.key("Return")
                    eventually(lambda:(project/"state").is_file(), "terminal input across profile switch")
                    assert (project/"state").read_text()=="pinned\n"
                    before=call(ws,"sessions.list")
                    assert len(before)==1 and before[0]["id"]==sid
                    settings(win)
                    win.snap(OUT / "desktop-profiles.png")
                    click(win,"script-right")
                    click(win,"script-preview")
                    at(win,340)
                    win.key("ctrl+shift+r")
                    at(win,250)
                    settings(win)
                    click(win,"profile-standard")
                    at(win,270)
                    replace(script,"pub fn layout() { broken")
                    settings(win)
                    click(win,"profile-studio")
                    wait_for(win,lambda e:"notice" in e and "settings-source" in e,"rejected invalid profile")
                    assert elements(win)["rail-slot"]["rect"][2]==270
                    replace(script,original)
                    click(win,"profile-studio")
                    at(win,340)
                    assert call(ws,"packages.list")["revision"]==original_catalog
                    assert not call(ws,"hello").get("rune")
                    assert script.read_text()==original
                    assert not (config/"ui.rn").exists()
                    print("Named, minimal and standard layouts switched without changing local files, daemon or PTY.")
                except Exception:
                    win.snap(OUT / "profile-error.png")
                    print("Available controls",[k for k in elements(win) if k.startswith(
                        ("profile-","notice","script-","settings-","rail-","diagnostic","terminal-"))][:45])
                    raise

            state=home/"state/rune"
            for name in ("minimal","standard","studio"):
                lock=json.loads((state/f"desktop-packages-{name}.json").read_text())
                assert lock["packages"]["saturn.sql"]["enabled"]==(name!="minimal")
            with window("--profile","standard") as win:
                enter(win)
                at(win,270)
                assert [s["id"] for s in call(ws,"sessions.list")]==[sid]
            print("Independent locks, recovery from preview and startup with an existing session passed.")


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",type=Path,default=ROOT/"target/debug/saturn-rune-demo")
    parser.add_argument("--daemon",type=Path,default=ROOT.parents[1]/"target/debug/saturnd")
    args=parser.parse_args()
    OUT.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-profiles-") as root:
        exercise(Path(root),args.binary,args.daemon)
