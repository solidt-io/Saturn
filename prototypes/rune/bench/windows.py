#!/usr/bin/env python3
"""Check named windows, v1 import, keyboard navigation and multiple real PTYs."""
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
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = home / "test"
    repo.mkdir()
    layout = home / "ui.rn"
    original = (ROOT / "ui.rn").read_text()
    layout.write_text(original)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}",open_timeout=10,close_timeout=4) as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Test")
            sid = call(ws, "sessions.create", projectId=project["id"], kind="shell", title="Main PTY")["id"]
            legacy = home / "state/rune/workspace-v1.json"
            legacy.parent.mkdir(exist_ok=True)
            data = json.dumps({sid:dict(active="main", panes=["main","editor","invalid/path"],
                                         mode="columns", ratio=38, zoom=False)})
            legacy.write_text(data)

            def window(slot):
                host=home / slot
                host.mkdir(exist_ok=True)
                (host / "rune.sock").unlink(missing_ok=True)
                args=["--live","--ui",layout,"--window-id",slot,"--inspect-socket",host/"rune.sock"]
                return Window(binary,host,args,1850,1080,dict(
                    SATURN_HOME=str(home),SATURN_URL=url,SATURN_TOKEN=token,SATURN_RUNE_DIR=str(home)))

            def enter(win):
                key="home-thread-"+sid
                wait_for(win, lambda e:key in e, "shell entry")
                click(win,key)
                wait_for(win, lambda e:"terminal-grid" in e, "live shell")

            def send(win,grid,command):
                click(win,grid)
                win.x("type","--delay","22",command)
                win.key("Return")

            def grids(count):
                def available(e):
                    return len([k for k in e if k.startswith("terminal-grid")])==count
                tree = wait_for(one, available, str(count)+" PTY grids")
                return {k:v["rect"] for k,v in tree.items() if k.startswith("terminal-grid")}

            def ratio(win):
                e = elements(win)
                return (e["pane-divider"]["rect"][0]-270)/(1850-270-2)

            with window("primary") as one, window("secondary") as two:
                try:
                    enter(one)
                    enter(two)
                    assert abs(ratio(one)-0.38)<0.01 and abs(ratio(two)-0.38)<0.01
                    click(two,"pane-layout")
                    click(two,"menu-rows")
                    assert elements(two)["pane-divider"]["rect"][3]==2
                    assert elements(one)["pane-divider"]["rect"][2]==2
                    print("Imported old layout. Windows can change independently.")
                    send(one,"terminal-grid","role=primary")
                    click(one,"tool-terminal")
                    ids=grids(2)
                    second=next(k for k in ids if k!="terminal-grid")
                    send(one,second,"role=split")
                    click(one,"tool-terminal")
                    ids=grids(3)
                    third=next(k for k in ids if k not in ("terminal-grid",second))
                    send(one,third,"role=extra")
                    before=grids(3)
                    one.key("ctrl+shift+space")
                    wait_for(one,lambda e:"keys-continuations" in e, "window commands")
                    one.key("shift+h","Escape")
                    after=grids(3)
                    assert after[third][0]<before[third][0], (before,after)
                    one.snap(OUT/"multi-pty.png")
                    for key,label in [("terminal-grid","primary"),(second,"split"),(third,"extra")]:
                        send(one,key,"echo $role >> "+label)
                        eventually(lambda:(repo / label).is_file(),label)
                        assert (repo / label).read_text()==label+"\n"
                    click(one,second)
                    one.x("type","--delay","18","echo $role > re")
                    replace(layout,'pub fn layout(){broken')
                    wait_for(one,lambda e:"diagnostic" in e,"intentional syntax error")
                    replace(layout,(ROOT / "examples/right.rn").read_text())
                    wait_for(one, lambda e:"diagnostic" not in e and e["rail-slot"]["rect"][0]>1000,
                             "live layout change with partial PTY input")
                    one.x("type","--delay","18","load")
                    one.key("Return")
                    eventually(lambda:(repo/"reload").is_file(), "PTY focus after reload")
                    assert (repo/"reload").read_text()=="split\n"
                    replace(layout,original)
                    wait_for(one,lambda e:e["rail-slot"]["rect"][0]<1,"standard UI")
                    one.wait(0.7)
                    assert legacy.read_text()==data
                    count=len(call(ws,"sessions.list"))
                    assert count==3
                    print("Three PTYs retained independent variables and focus through move and bad/good edits.")
                except Exception:
                    one.snap(OUT/"windows-error.png")
                    print("Window state",[(k,v.get("rect")) for k,v in elements(one).items() if
                            k.startswith(("pane-","terminal-","diagnostic","notice","focus-"))][:26])
                    raise

            legacy.write_text("{}")
            with window("secondary") as two, window("primary") as one:
                enter(two)
                enter(one)
                assert elements(two)["pane-divider"]["rect"][3]==2
                assert len(grids(3))==3
                assert len(call(ws,"sessions.list"))==count
                print("Verified named window storage after reversed startup order without re-import or extra processes.")


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",type=Path,default=ROOT/"target/debug/saturn-rune-demo")
    parser.add_argument("--daemon",type=Path,default=ROOT.parents[1]/"target/debug/saturnd")
    args=parser.parse_args()
    OUT.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-windows-") as root:
        exercise(Path(root),args.binary,args.daemon)
