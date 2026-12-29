#!/usr/bin/env python3
"""Exercise the Rune UI owner controls and a separate, restricted MCP socket."""
import argparse
import json
from pathlib import Path
import shutil
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import ROOT, OUT, click, wait_for, elements


def exercise(home, binary, daemon):
    config = home / "config"
    config.mkdir()
    (config / "config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = home / "demo"
    repo.mkdir()
    for name in ["team-summary", "team-mcp"]:
        shutil.copytree(ROOT.parents[1] / "examples/rune/extensions" / name, config / "extensions" / name)
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        address = f"{url}/?token={token}"
        with connect(address, close_timeout=3) as ws, connect(address, close_timeout=3) as peer:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")
            sid, other = (call(ws, "sessions.create", projectId=project["id"], kind="shell", title=title)["id"]
                          for title in ["Patch review", "Unrelated thread"])
            for name in ["team-summary", "team-mcp"]:
                params = dict(op="install", id=name)
                if name == "team-mcp":
                    params.update(workspace=project["id"])
                preview = call(ws, "packages.preview", **params)
                call(ws, "packages.apply", **params, approval=preview["approval"])

            def policy(thread=sid):
                return call(ws, "mcp.inspect", sessionId=thread)

            def findings():
                return call(ws, "packages.run", id="team-mcp", command="findings", sessionId=sid)

            def issue(ident):
                peer.send(json.dumps(dict(id=ident, method="mcp.request", params=dict(
                    connectionId=connection, requestId=ident, method="tools/call",
                    params=dict(name="report_finding", arguments=dict(path="server.rs", message="Review this."))))))
                return eventually(lambda: policy()["approvals"], "one pending approval")[0]

            def receive(ident):
                while True:
                    data = json.loads(peer.recv(timeout=10))
                    if data.get("id") == ident:
                        return data["result"]

            def effective(name):
                return wait_for(win, lambda e: e.get("mcp-effective", {}).get("label")==name and
                                "package-review" not in e, f"{name} as effective profile")

            args = ["--live", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(binary, home, args, 1600, 1150, env) as win:
                def press(key):
                    for step in range(10):
                        tree = wait_for(win, lambda e: key in e and not e[key].get("inert"), key)
                        x, y, w, h = tree[key]["rect"]
                        if 22 < y+h/2 < win.height-45 or not key.startswith(("mcp-", "package-")):
                            click(win, key)
                            return
                        win.x("mousemove", 1220, 570, "click", "--repeat", "3", "5" if y>22 else "4")
                        win.wait(0.16)
                    raise AssertionError(f"{key} not in view")
                try:
                    press("home-thread-" + sid)
                    press("rail-settings")
                    press("settings-plugins")
                    press("package-tab-mcp")
                    effective("standard")
                    win.snap(OUT / "mcp.png")
                    press("mcp-role")
                    win.key("ctrl+a")
                    win.x("type", "--delay", "20", "reviewer")
                    press("mcp-assign")
                    press("package-confirm")
                    eventually(lambda: policy()["role"] == "reviewer", "role assignment")
                    press("mcp-scope-role")
                    press("mcp-profile-team-mcp:reviewer")
                    press("package-cancel")
                    assert policy()["profile"] == "standard"
                    press("mcp-profile-team-mcp:reviewer")
                    press("package-confirm")
                    effective("team-mcp/reviewer")
                    assert policy(other)["profile"]=="standard"
                    assert [t["name"] for t in policy()["tools"]]==["read_patch","report_finding"]
                    press("mcp-tool-report_finding")
                    connection = call(peer, "mcp.open", sessionId=sid)["connectionId"]
                    listing = call(peer,"mcp.request",connectionId=connection, requestId=2,method="tools/list",params={})
                    assert len(listing["result"]["tools"])==2
                    denied=issue(3)
                    press("mcp-deny-"+denied["id"])
                    rejected=receive(3)
                    assert "error" in rejected or rejected["result"]["isError"]
                    assert not findings()
                    approved=issue(4)
                    wait_for(win, lambda e: "mcp-allow-"+approved["id"] in e,"the new approval")
                    win.snap(OUT / "mcp-approval.png")
                    press("mcp-allow-"+approved["id"])
                    assert "error" not in receive(4)
                    assert findings()==[[1,"server.rs","Review this."]]
                    eventually(lambda: not policy()["approvals"], "approval removed")
                    press("mcp-history")
                    press("mcp-inherit")
                    press("package-confirm")
                    effective("standard")
                    assert findings()==[[1,"server.rs","Review this."]]
                    print("Verified role policy, preview/cancel, two tools, explicit deny and exactly one approved SQL write.")
                except Exception:
                    win.snap(OUT / "mcp-error.png")
                    print("MCP controls", [(k, int(v["rect"][1])) for k,v in elements(win).items()
                                           if k.startswith(("package-","mcp-"))][:40])
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-mcp-") as root:
        exercise(Path(root), args.binary, args.daemon)
