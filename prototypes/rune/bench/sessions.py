#!/usr/bin/env python3
"""Exercise native session controls and writable review drafts against a temporary daemon."""
import argparse
import tempfile
from pathlib import Path

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from environments import repositories, setup
from native import Window
from workspace import ROOT, click, wait_for, elements


def exercise(win, daemon, repo, chat):
    sid = chat["id"]

    def shown(key):
        return wait_for(win, lambda e: key in e and not e[key].get("inert"), key)

    def press(key):
        shown(key)
        click(win, key)

    def command(action):
        press("tool-more")
        press("menu-session." + action)

    def sessions():
        return {s["id"]: s for s in call(daemon, "sessions.list")}

    shown("rail-thread-" + sid)
    command("changes")
    press("workspace-file-0")
    tree = shown("live-split")
    added = next(k for k, item in tree.items() if k.startswith("live-line-")
                 and item.get("label", "").startswith("Comment on added line"))
    removed = next(k for k, item in tree.items() if k.startswith("live-line-")
                   and item.get("label", "").startswith("Comment on removed line"))
    press("live-split")
    press("live-range")
    press(removed)
    press(added)
    assert not elements(win)["chat-input"].get("text")
    press(added)
    press(added)
    draft = elements(win)["chat-input"].get("text", "")
    assert "readme:1" in draft and "> edited" in draft and "unchanged" not in draft, draft
    press("workspace-file-1")
    press("live-line-0")
    draft = elements(win)["chat-input"].get("text", "")
    assert "added:1" in draft and "readme:1" in draft, draft
    assert sum(1 for item in call(daemon, "chat.get", id=sid)["items"] if item.get("kind") == "user") == 1
    press("workspace-refresh")
    wait_for(win, lambda e: "live-line-0" not in e and "workspace-file-1" in e, "patch invalidation")
    print("Verified live changes, side-by-side numbering, range checks and draft-only review quotes.")

    press("tool-more")
    press("menu-terminal")
    press("terminal-grid")
    shell = eventually(lambda: next((s for s in sessions().values() if s["kind"] == "shell"), None), "shell")
    key = shell["id"]
    command("stop")
    press("process-cancel")
    assert sessions()[key]["status"] == "running"
    command("stop")
    press("process-confirm")
    eventually(lambda: sessions()[key]["status"] == "exited", "focused shell exit")
    assert sid in sessions() and key in sessions()
    command("restart")
    press("process-confirm")
    eventually(lambda: sessions()[key]["status"] == "running", "focused shell restart")
    press("terminal-grid")
    win.x("type", "--delay", "20", "printf restarted > proof")
    win.key("Return")
    eventually(lambda: (repo / "proof").exists(), "reopened shell input")
    assert (repo / "proof").read_text() == "restarted"
    print("Verified cancel, stop, restart and keyboard input to the original split shell.")

    command("archive")
    press("process-confirm")
    eventually(lambda: key not in sessions(), "archive")
    assert set(sessions()) == {sid}
    assert any(r["id"] == key for r in call(daemon, "sessions.list", archived=True))
    press("rail-settled:" + chat["projectId"])
    press("rail-archive-" + key)
    eventually(lambda: key in sessions(), "restore from archive")
    assert set(sessions()) == {sid, key}
    assert not call(daemon, "sessions.list", archived=True)
    press("rail-thread-" + sid)
    assert shown("chat-input")["chat-input"].get("text") == draft
    print("Verified archive and explicit reopening preserve the chat draft and unrelated session.")


def run(binary, daemon):
    with tempfile.TemporaryDirectory(prefix="saturn-lifecycle-") as directory:
        folder = Path(directory)
        first = setup(folder, "origin")
        second = setup(folder, "copy")
        repositories(folder, first, second)
        repo = first / "demo"
        with local_daemon(daemon, first) as url:
            token = (first / "state/token").read_text().strip()
            with connect(f"{url}/?token={token}") as ws:
                project = call(ws, "projects.add", paths=[str(repo)], name="Original")
                chat = call(ws, "compose.start", projectId=project["id"], worktree=False,
                            agent="fake", model="", prompt="A project update", access="ask", view="chat")
                eventually(lambda: len(call(ws, "chat.get", id=chat["id"])["items"]) >= 2, "agent reply")
                flags = ["--live", "--bundled", "--inspect-socket", first / "rune.sock"]
                with Window(binary, first, flags, 1680, 1150, dict(SATURN_URL=url, SATURN_TOKEN=token)) as win:
                    try:
                        exercise(win, ws, repo, chat)
                    except Exception:
                        print("Visible controls", [k for k in elements(win) if k.startswith((
                            "workspace-", "live-", "menu-", "process-", "rail-", "tool-", "terminal-"))])
                        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    run(args.binary, args.daemon)
