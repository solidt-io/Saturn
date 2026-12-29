#!/usr/bin/env python3
"""Compare real local chats and worktrees with only the model CLI replaced."""
from argparse import ArgumentParser
import base64
from contextlib import contextmanager
import os
from pathlib import Path
import subprocess
import tempfile
import threading

from websockets.sync.client import connect
from websockets.sync.server import serve

from daemon import call, eventually, local_daemon
from images import image_bytes, paste
from live import Fixture, session
from native import Window
from plans import Controls, PROMPT, setup
from workspace import ROOT, elements, wait_for


@contextmanager
def window(binary, home, url, token, name=None):
    mode = ["--profile", "standard", "--window-id", name] if name else ["--bundled"]
    flags = ["--live", *mode, "--inspect-socket", home / "rune.sock"]
    with Window(binary, home, flags, 1670, 1440, dict(SATURN_URL=url, SATURN_TOKEN=token)) as win:
        try:
            yield Controls(win)
        except Exception:
            print("Choices", [k for k in elements(win) if k.startswith(("compare-", "placement-", "machines-", "dialog-", "choose-"))])
            print("Text", [e.get("text", "")[:130] for e in win.inspect()["tree"]["elements"]
                           if e.get("text")][-20:])
            raise


def agent(ui, name):
    ui.press("choose-agent")
    tree = wait_for(ui.win, lambda e: any(k.startswith("choose-agent-") and v.get("label") == name
                                         for k, v in e.items()), "installed agent " + name)
    ui.press(next(k for k, v in tree.items() if k.startswith("choose-agent-") and v.get("label") == name))


def git(folder, *args):
    return subprocess.check_output(["git", *args], cwd=folder, text=True, env={
        "PATH": os.environ["PATH"], "HOME": str(folder), "GIT_CONFIG_NOSYSTEM": "1"
    }).strip()


def compare(ui, ws, home, repo, config, project):
    prompt = "Review workspace notes"
    doc = home / "guide.txt"
    original = b"Local document\n" * 250
    doc.write_bytes(original)
    png = image_bytes()
    ui.compose(project)
    ui.show("dialog-compare")
    ui.press("choose-worktree")
    assert "dialog-compare" not in elements(ui.win)
    ui.press("choose-worktree")
    ui.press("dialog-terminal")
    assert "dialog-compare" not in elements(ui.win)
    ui.press("dialog-chat")
    ui.text("dialog-input", prompt)
    paste(ui.win, "text/uri-list", (doc.as_uri() + "\r\n").encode())
    ui.show("dialog-remove-0")
    ui.press("dialog-input")
    paste(ui.win, "image/png", png)
    ui.show("dialog-preview-1")
    ui.press("dialog-compare")
    ui.show("compare-remove-0")
    assert elements(ui.win)["dialog-accept"].get("inert")
    ui.win.key("ctrl+Return")
    assert "compare-review" not in elements(ui.win)
    assert not call(ws, "sessions.list")
    ui.press("compare-remove-0")
    ui.press("dialog-compare")
    agent(ui, "reviewer")
    ui.text("dialog-branch", "main")
    ui.press("dialog-accept")
    assert ui.show("compare-target-0") and ui.show("compare-target-1")
    ui.press("compare-back")
    assert ui.show("dialog-input")["text"] == prompt
    assert not call(ws, "sessions.list") and not (home / "agent-argv").exists()
    assert len(git(repo, "worktree", "list").splitlines()) == 1
    print("PASS  comparison availability, duplicate guard, removal, review and zero launches on cancellation")
    ui.press("dialog-accept")
    ui.show("compare-review")
    # Simulate the second provider being removed between review and dispatch.
    initial = config.read_text()
    config.write_text(initial.replace("[agents.fake]", "[agents.removed]"))
    ui.press("compare-confirm")
    wait_for(ui.win, lambda e: "1 started" in e.get("compare-count", {}).get("text", "")
             and not e["dialog-accept"].get("inert"), "only the second model remains after a partial launch")
    sessions = call(ws, "sessions.list")
    assert len(sessions) == 1 and sessions[0]["agent"] == "reviewer", sessions
    first = sessions[0]["id"]
    assert ui.show("dialog-input")["text"] == prompt
    assert ui.show("dialog-model")["text"] == "small"
    ui.show("dialog-preview-1")
    # Retry must use the bytes actually confirmed and sent to the first model.
    doc.write_text("changed on disk")
    config.write_text(initial)
    ui.press("dialog-accept")
    ui.show("compare-review")
    assert "compare-target-1" not in elements(ui.win)
    ui.press("compare-confirm")
    ui.show("compare-results")
    assert "reviewer" in ui.show("compare-result-0")["label"]
    assert "fake" in ui.show("compare-result-1")["label"]
    sessions = call(ws, "sessions.list")
    assert len(sessions) == 2 and sum(s["id"] == first for s in sessions) == 1
    assert {(s["agent"], s["model"]) for s in sessions} == {("reviewer", "large"), ("fake", "small")}
    assert len({s["cwd"] for s in sessions}) == 2
    assert len({s["branch"] for s in sessions}) == 2
    for row in sessions:
        sid = row["id"]
        cwd = Path(row["cwd"])
        assert cwd != repo and cwd.is_relative_to(home)
        assert git(cwd, "branch", "--show-current") == row["branch"]
        assert git(cwd, "rev-parse", "HEAD") == git(repo, "rev-parse", "main")
        assert (home / "state/tmp" / sid / "files/guide.txt").read_bytes() == original
        def transcript():
            chat = call(ws, "chat.get", id=sid)
            return chat["items"] if not chat.get("busy", True) and len(chat["items"]) >= 2 else []
        items = eventually(transcript, "Agent did not answer after launch")
        users = [m for m in items if m.get("kind") == "user"]
        assert len(users) == 1 and prompt in users[0]["text"] and "guide.txt" in users[0]["text"]
        assert base64.b64decode(call(ws, "images.get", id=users[0]["images"][0])["data"]) == png
    assert len(git(repo, "worktree", "list").splitlines()) == 3
    assert git(repo, "branch", "--show-current") == "main" and not git(repo, "status", "--porcelain")
    ui.press("compare-result-1")
    ui.press("compare-result-0")
    ui.press("compare-dismiss")
    ui.show("chat-input")
    print("PASS  separate worktrees, isolated uploads, immutable bytes and retry of only the remaining model")


def plans(ui, ws, repo, project):
    initial = {s["id"] for s in call(ws, "sessions.list")}
    ui.compose(project)
    ui.press("dialog-plan")
    ui.text("dialog-input", "/compare")
    assert "/compare" in ui.show("prompt-option-0")["label"]
    ui.win.key("Return")
    ui.show("compare-remove-0")
    assert not ui.show("dialog-input").get("text")
    ui.text("dialog-input", PROMPT)
    agent(ui, "reviewer")
    ui.text("dialog-branch", "missing-base")
    ui.press("dialog-accept")
    ui.show("compare-target-1")
    ui.press("compare-confirm")
    ui.show("dialog-accept")
    assert ui.show("dialog-input")["text"] == PROMPT
    assert {s["id"] for s in call(ws, "sessions.list")} == initial
    assert len(git(repo, "worktree", "list").splitlines()) == len(initial) + 1
    ui.text("dialog-branch", "main")
    ui.press("dialog-accept")
    ui.press("compare-confirm")
    ui.show("compare-results")
    sessions = [s for s in call(ws, "sessions.list") if s["id"] not in initial]
    assert len(sessions) == 2 and len({s["cwd"] for s in sessions}) == 2, sessions
    for s in sessions:
        sid = s["id"]
        turns = eventually(lambda: call(ws, "chat.turns", id=sid), "completed comparison plan")
        assert len(turns) == 1 and turns[0]["plan"] is True, turns
        if s["agent"] == "reviewer":
            assert ui.show("chat-plan-title-" + turns[0]["id"])["label"] == "Release checklist"
        assert not (Path(s["cwd"]) / "release-checklist.md").exists()
    assert len(git(repo, "worktree", "list").splitlines()) == len(initial) + 3
    assert not git(repo, "status", "--porcelain")
    print("PASS  /compare, invalid base with no launch, two independent plans and first chat focus")


class LostLaunch(Fixture):
    """The middle of three launches loses its acknowledgement on the wire."""

    def __init__(self):
        super().__init__()
        self.created = []

    def reply(self, machine, method, args):
        if method == "agents.list":
            return [dict(name="fake", run="fake", models=["small", "large", "medium"], chat="claude")]
        if method == "projects.branches":
            return dict(current="main", default="main", branches=["main"])
        if method == "sessions.list":
            return list(self.created)
        if method == "compose.start":
            n = len(self.calls(method))
            if n == 2:
                self.offline.set()
                self.socket.close(1011, "Lost launch acknowledgement")
                return None
            row = session("run-" + str(n), args["model"] + " result")
            row.update(agent="fake", model=args["model"], driver="claude", createdAt=n,
                       branch=f"saturn/check-{n}", cwd=f"/fixture/worktree-{n}")
            self.created.append(row)
            return row
        return super().reply(machine, method, args)


def offline(binary, home):
    fixture = LostLaunch()
    calls = lambda: [p["model"] for p in fixture.calls("compose.start")]
    with serve(fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake,
               close_timeout=1, max_size=8 << 20) as server:
        addr = f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with window(binary, home, addr, "fixture-only") as ui:
                ui.compose("local")
                ui.text("dialog-input", "Keep this draft")
                ui.press("dialog-compare")
                ui.text("dialog-model", "medium")
                ui.press("dialog-compare")
                ui.text("dialog-model", "large")
                ui.press("dialog-accept")
                ui.show("compare-target-2")
                ui.press("compare-confirm")
                assert fixture.offline.wait(6), fixture.errors
                ui.show("dialog-accept")
                assert calls() == ["large", "small"]
                assert ui.show("dialog-input")["text"] == "Keep this draft"
                assert ui.show("dialog-model")["text"] == "small"
                before = len(fixture.calls("sessions.list"))
                fixture.offline.clear()
                eventually(lambda: len(fixture.calls("sessions.list")) > before, "reconnected")
                ui.press("dialog-accept")
                ui.show("compare-target-1")
                assert "compare-target-2" not in elements(ui.win)
                assert "I checked" in ui.show("compare-confirm")["label"]
                ui.press("compare-back")
                assert calls() == ["large", "small"]
                ui.press("dialog-accept")
                ui.press("compare-confirm")
                ui.show("compare-results")
                assert calls() == ["large", "small", "small", "medium"]
                assert len(fixture.created) == 3 and not fixture.errors, fixture.errors
                print("PASS  lost launch acknowledgement, no replay after reconnect and explicit partial retry")
        finally:
            fixture.offline.clear()
            server.shutdown()
            thread.join(2)


def exercise(binary, daemon, home):
    plain, repo = setup(home)
    config = home / "config/config.toml"
    with config.open("a") as out:
        out.write(f"""
[agents.reviewer]
run = '{home / "fake"} --model {{model}} {{prompt}}'
chat = 'claude'
models = ['large']
""")
    with local_daemon(daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}") as ws:
            scratch, project = [call(ws, "projects.add", paths=[str(folder)], name=folder.name)["id"]
                                for folder in (plain, repo)]
            with window(binary, home, url, token) as ui:
                ui.compose(scratch)
                ui.show("dialog-no-git")
                assert "dialog-compare" not in elements(ui.win)
                ui.press("dialog-cancel")
                compare(ui, ws, home, repo, config, project)
                plans(ui, ws, repo, project)


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--only", choices=("offline", "daemon"))
    args = parser.parse_args()
    if args.only != "daemon":
        with tempfile.TemporaryDirectory(prefix="saturn-images-offline-") as directory:
            offline(args.binary, Path(directory))
    if args.only != "offline":
        with tempfile.TemporaryDirectory(prefix="saturn-images-compare-") as directory:
            exercise(args.binary, args.daemon, Path(directory))
