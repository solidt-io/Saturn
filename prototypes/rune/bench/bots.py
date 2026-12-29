#!/usr/bin/env python3
"""Exercise real bot profiles, scheduled/manual settings, history and pin ownership with two isolated daemons."""
from argparse import ArgumentParser
from contextlib import contextmanager
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from plans import Controls, setup
from workspace import ROOT, elements, wait_for


@contextmanager
def machine(binary, home):
    home.mkdir()
    plain, repo = setup(home)
    with local_daemon(binary, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}") as ws:
            scratch = call(ws, "projects.add", paths=[str(plain)], name=plain.name)["id"]
            release = call(ws, "projects.add", paths=[str(repo)], name=repo.name)["id"]
            wiki = home / "wiki"
            call(ws, "wiki.setup", path=str(wiki))
            call(ws, "wiki.write", path=f"{home.name}.md", text=f"{home.name} knowledge", updatedAt=0)
            yield url, token, ws, scratch, release


@contextmanager
def window(binary, home, url, token):
    root = home / "work"
    root.mkdir(exist_ok=True)
    socket = root / "rune.sock"
    socket.unlink(missing_ok=True)
    flags = ["--live", "--profile", "standard", "--window-id", "bots", "--inspect-socket", socket]
    env = dict(SATURN_HOME=str(home), SATURN_URL=url, SATURN_TOKEN=token)
    with Window(binary, root, flags, 1580, 1300, env) as win:
        try:
            yield Controls(win)
        except Exception:
            print("Controls", [k for k in elements(win) if k.startswith(("bot-", "rail-bot", "rail-link"))])
            print("Text", [e.get("text", "")[:130] for e in win.inspect()["tree"]["elements"]
                           if e.get("text")][-20:])
            raise


def pick(ui):
    ui.press("bot-picker")
    ui.text("bot-search", "fake")
    ui.press("bot-fake-1")
    assert ui.show("bot-model").get("text") == "small"


def create(ui, ws, project):
    ui.press("rail-link-1")
    ui.press("bot-create")
    ui.text("bot-name", "Local reviewer")
    ui.press("bot-project")
    ui.press("bot-project-" + project)
    pick(ui)
    ui.text("bot-instructions", "Check release notes")
    ui.text("bot-memory", "Local private note")
    ui.press("bot-wiki")
    ui.text("bot-wiki-search", "first")
    ui.press("bot-wiki-first.md")
    ui.text("bot-task", "Default review")
    ui.press("bot-hours-6")
    assert not call(ws, "bots.list"), "Merely choosing a schedule must not save it"
    ui.press("bot-save")
    bot = eventually(lambda: next(iter(call(ws, "bots.list")), None), "New profile")
    key = bot["id"]
    timing = ui.show("bot-timing-" + key)
    assert "Next" in timing["text"] and "Every 6 hours" in timing["text"]
    assert bot["projectId"] == project and bot["agent"] == "fake" and bot["model"] == "small"
    assert bot["intervalHours"] == 6 and bot["nextRun"] and bot["wikiPage"] == "first.md"
    assert not call(ws, "sessions.list")
    ui.press("bot-edit-" + key)
    assert "bot-project" not in elements(ui.win), "Existing project profiles cannot be silently retargeted"
    ui.press("bot-hours-0")
    ui.press("bot-save")
    eventually(lambda: call(ws, "bots.list")[0]["nextRun"] is None, "Clearing a schedule")
    ui.press("bot-pin-" + key)
    ui.show("rail-bot-0")
    print("PASS  selected project, installed model, private memory, linked local page and schedule round trip")
    return key


def run(ui, ws, key, custom, expected):
    def sessions():
        return call(ws, "sessions.list")
    previous = {s["id"] for s in sessions()}
    if custom:
        ui.text("bot-prompt-" + key, custom)
    ui.press("bot-run-" + key)
    sid = eventually(lambda: next((s["id"] for s in sessions() if s["id"] not in previous), None),
                     "The run created exactly one new chat")
    eventually(lambda: len(call(ws, "chat.get", id=sid)["items"]) >= 2, "Fixture agent turn")
    rows = call(ws, "chat.get", id=sid)["items"]
    users = [m for m in rows if m.get("kind") == "user"]
    assert len(users) == 1 and all(t in users[0]["text"] for t in expected), str(rows)[:480]
    assert len(sessions()) == len(previous) + 1
    ui.show("chat-input")
    return sid


def exercise(args, folder):
    home = folder / "first"
    with machine(args.daemon, home) as local, machine(args.daemon, folder / "second") as peer:
        url, token, ws, _scratch, release = local
        remote_url, remote_token, other, remote_scratch, _ = peer
        call(ws, "machines.add", name="peer", url=remote_url, token=remote_token)
        with window(args.binary, home, url, token) as ui:
            key = create(ui, ws, release)
            first = run(ui, ws, key, "One off", ["Check release notes", "Local private note", "first knowledge", "One off"])
            ui.press("rail-bot-menu-0")
            ui.press("rail-bot-view-0")
            ui.show("bot-all")
            assert not ui.show("bot-prompt-" + key).get("text")
            second = run(ui, ws, key, "", ["Default review", "first knowledge"])
            ui.press("rail-link-1")
            ui.press("bot-history-" + key)
            ui.press("bot-thread-" + key + "-1")
            ui.show("chat-input")
            assert call(ws, "bots.list")[0]["threads"] == [second, first]
            print("PASS  one-off and default tasks, exactly one message, scoped history and latest thread")
            ui.press("rail-link-1")
            ui.text("bot-prompt-" + key, "Unsent local task")
            ui.press("bot-machine")
            ui.press("bot-create")
            ui.text("bot-name", "Peer reviewer")
            ui.press("bot-project")
            tree = wait_for(ui.win, lambda e: any(k.startswith("bot-project-@") and k.endswith(":" + remote_scratch) for k in e),
                            "qualified remote project")
            ui.press(next(k for k in tree if k.startswith("bot-project-@") and k.endswith(":" + remote_scratch)))
            pick(ui)
            ui.text("bot-instructions", "Read peer notes")
            ui.press("bot-wiki")
            ui.show("bot-wiki-second.md")
            assert "bot-wiki-first.md" not in elements(ui.win)
            ui.press("bot-wiki-second.md")
            ui.press("bot-save")
            remote = eventually(lambda: next(iter(call(other, "bots.list")), None), "New peer profile")
            assert remote["projectId"] == remote_scratch
            peer_id = remote["id"]
            ui.press("bot-pin-" + peer_id)
            sid = run(ui, other, peer_id, "Peer task", ["second knowledge", "Peer task"])
            assert len(call(ws, "sessions.list")) == 2 and call(other, "bots.list")[0]["threads"] == [sid]
            ui.press("rail-link-1")
            ui.show("bot-" + peer_id)
            ui.press("bot-machine")
            assert ui.show("bot-prompt-" + key)["text"] == "Unsent local task"
            ui.press("bot-create")
            ui.press("bot-orchestrator")
            assert ui.show("bot-name")["text"] == "J.A.R.V.I.S"
            pick(ui)
            ui.press("bot-save")
            ui.show("rail-bot-2")
            orchestrator = next(b for b in call(ws, "bots.list") if b["orchestrator"])
            assert not orchestrator["projectId"] and not orchestrator["threads"]
            print("PASS  remote project and wiki ownership, local draft preserved, explicit orchestrator access and auto-pin")
        files = list((home / "state/rune/workspaces").glob("*-bots.rail.json"))
        assert len(files) == 1
        data = files[0].read_text()
        assert "Local reviewer" in data and "Peer reviewer" in data
        assert not any(t in data for t in (token, remote_token, "Local private note", "Unsent local task"))
        with window(args.binary, home, url, token) as ui:
            ui.show("rail-bot-2")
            ui.press("rail-bot-menu-1")
            ui.press("rail-bot-view-1")
            ui.show("bot-" + peer_id)
            ui.press("bot-delete-" + peer_id)
            ui.press("bot-cancel")
            assert len(call(other, "bots.list")) == 1
            ui.press("bot-delete-" + peer_id)
            ui.press("bot-confirm-delete")
            eventually(lambda: not call(other, "bots.list"), "Deleted peer bot")
            assert call(other, "sessions.list")[0]["id"] == sid
            ui.press("rail-bot-menu-0")
            ui.press("rail-bot-unpin-0")
            wait_for(ui.win, lambda e: "rail-bot-0" in e and "rail-bot-1" not in e, "One remaining pin")
            assert len(call(ws, "bots.list")) == 2
            print("PASS  private pin restoration, cancellation, peer-only deletion, retained chat and manual unpin")


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    with tempfile.TemporaryDirectory(prefix="saturn-bots-") as directory:
        exercise(parser.parse_args(), Path(directory))
