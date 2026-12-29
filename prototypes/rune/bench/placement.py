#!/usr/bin/env python3
"""Exercise opt-in automatic chat placement without a network or vendor CLI."""
from argparse import ArgumentParser
from pathlib import Path
import json
import tempfile
import threading
import time

from websockets.sync.client import connect
from websockets.sync.server import serve

from compare import window
from daemon import call, eventually, local_daemon
from environments import repositories
from images import paste
from live import Fixture, session
from plans import setup
from workspace import ROOT, elements, wait_for


def machines(ui):
    ui.press("rail-settings")
    ui.press("settings-environments")
    ui.press("setting-link-machines")
    ui.press("machines-autochat-1")


def finish_settings(ui):
    ui.press("environments-done")
    ui.press("settings-close")


def launch(ui, project):
    # A grouped rail entry may point at either daemon depending on which
    # socket's project inventory arrived first. Explicitly select the source.
    rails = wait_for(ui.win, lambda e: any(k.startswith("rail-compose-") for k in e), "projects")
    key = "rail-compose-" + project
    if key in rails:
        ui.compose(project)
    else:
        ui.press(next(k for k in rails if k.startswith("rail-compose-")))
        ui.press("choose-project")
        tree = wait_for(ui.win, lambda e: any(
            key.startswith("choose-project-") and v.get("label") == "Source" for key, v in e.items()),
            "source project")
        ui.press(next(k for k, v in tree.items() if k.startswith("choose-project-") and v.get("label") == "Source"))
        from compare import agent
        agent(ui, "fake")
        ui.text("dialog-model", "small")
    ui.show("choose-placement")


def choose(ui, mode):
    ui.press("choose-placement")
    ui.press("choose-placement-" + mode)


def actual(binary, daemon, root):
    local, remote = root / "saturn-images-client", root / "server"
    for home, machine in ((local, "laptop"), (remote, "desktop")):
        home.mkdir()
        setup(home)
        cfg = home / "config/config.toml"
        cfg.write_text(cfg.read_text().replace("offline fixture", machine))
    repositories(root, local, remote)
    # The source has unrelated unstaged edits. Routing uses the destination's
    # branch and must leave both original checkouts alone.
    doc = local / "notes.txt"
    doc.write_text("Prepared for the reviewed environment")
    with local_daemon(daemon, local) as url, local_daemon(daemon, remote) as addr:
        token = (local / "state/token").read_text().strip()
        other = (remote / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}") as src, connect(f"{addr}/?token={other}") as dst:
            project = call(src, "projects.add", name="Source", paths=[str(local / "demo")])["id"]
            destination = call(dst, "projects.add", name="Remote", paths=[str(remote / "demo")])["id"]
            call(src, "machines.add", name="destination", url=addr, token=other)
            with window(binary, local, url, token, "placement") as ui:
                machines(ui)
                ui.press("placement-enabled")
                assert "placement-limit" not in elements(ui.win)
                ui.press("placement-enabled")
                ui.press("placement-always")
                ui.press("placement-less")
                ui.press("placement-cpu-95")
                ui.press("placement-memory-2")
                assert ui.show("placement-limit")["text"] == "3"
                # Real runner utilization is variable. Leave CPU and RAM
                # unrestricted, with deterministic edge cases in the fixture.
                ui.press("placement-cpu-0")
                ui.press("placement-memory-0")
                finish_settings(ui)
                launch(ui, project)
                ui.show("dialog-compare")
                choose(ui, "always")
                wait_for(ui.win, lambda e: "desktop" in e.get("placement-hint", {}).get("text", "").lower()
                         or "destination" in e.get("placement-hint", {}).get("text", "").lower(),
                         "online eligible machine")
                assert "dialog-compare" not in elements(ui.win)
                ui.text("dialog-input", "Inspect this document")
                paste(ui.win, "text/uri-list", (doc.as_uri() + "\r\n").encode())
                ui.show("dialog-remove-0")
                ui.press("dialog-accept")
                assert "destination" in ui.show("placement-destination")["text"].lower()
                assert "Remote" in ui.show("placement-repo")["text"] and "main" in ui.show("placement-repo")["text"]
                assert ui.show("placement-file-0")["text"] == "notes.txt"
                ui.win.key("Escape")
                ui.show("dialog-accept")
                assert not call(src, "sessions.list") and not call(dst, "sessions.list")
                assert not list((remote / "state").rglob("notes.txt"))
                print("PASS  machine limits, always-on filtering, reviewed destination and cancellation without upload")
                ui.press("dialog-accept")
                ui.press("placement-confirm")
                ui.show("chat-input")
                launches = call(dst, "sessions.list")
                assert len(launches) == 1 and not call(src, "sessions.list"), launches
                row = launches[0]
                assert row["projectId"] == destination and row["agent"] == "fake"
                assert Path(row["cwd"]).is_relative_to(remote) and Path(row["cwd"]) != remote / "demo"
                sid = row["id"]
                assert (remote / "state/tmp" / sid / "files/notes.txt").read_bytes() == doc.read_bytes()
                assert not list((local / "state").rglob("notes.txt"))
                assert (local / "demo/readme").read_text() == "edited\n"
                assert (remote / "demo/readme").read_text() == "unchanged\n"
                eventually(lambda: len(call(dst, "chat.get", id=sid)["items"]) >= 2, "remote agent reply")
                ui.win.wait(.6)
            # Same profile and window across a real process restart.
            (local / "rune.sock").unlink(missing_ok=True)
            with window(binary, local, url, token, "placement") as ui:
                machines(ui)
                assert ui.show("placement-limit")["text"] == "3"
                assert "✓" in ui.show("placement-always")["label"]
                finish_settings(ui)
                launch(ui, project)
                assert "Always on only" in ui.show("choose-placement")["label"]
                choose(ui, "manual")
                ui.show("dialog-compare")
                ui.text("dialog-input", "Local request")
                ui.press("dialog-accept")
                ui.show("chat-input")
                assert len(call(src, "sessions.list")) == 1 and len(call(dst, "sessions.list")) == 1
                launch(ui, project)
                assert "placement-hint" not in elements(ui.win)
                ui.press("dialog-cancel")
                paths = list((local / "state").rglob("*.rail.json"))
                assert paths
                for path in paths:
                    assert token not in path.read_text() and other not in path.read_text()
                print("PASS  remote-only upload and chat, persisted policies and return to manual placement")


class PlacementFixture(Fixture):
    def __init__(self):
        super().__init__()
        self.remote_run = "reviewed-agent"
        self.capacity = []
        self.remote_active = 0
        self.hold = False
        self.release = threading.Event()
        self.created = []

    def reply(self, machine, method, args):
        other = machine == "remote"
        if method == "projects.list":
            repo = dict(name="mirror" if other else "demo", path="/other" if other else "/source",
                        remote="git@example.invalid:team/proj.git" if other else "https://example.invalid/team/proj")
            return [dict(id="same", name="Remote" if other else "Source", repos=[repo], createdAt=7)]
        if method == "sessions.list":
            return [row for host, row in self.created if host == machine]
        if method == "agents.list":
            return [dict(name="fake", run=self.remote_run if other else "fake", models=["small"], chat="claude")]
        if method == "usage.get":
            return dict(machine=dict(cpu=28))
        if method == "projects.branches":
            assert args["id"] == "same", args
            if other:
                assert args["repo"] == "mirror"
            return dict(current="main", default="main", branches=["main", "release"])
        if method == "workers.capacity":
            if other:
                self.capacity.append(time.monotonic())
                if self.hold and not self.release.wait(9):
                    raise AssertionError("slow probe fixture was not released")
                return dict(cpu=None if len(self.capacity) == 1 else 59, active=self.remote_active, freeMiB=2048)
            return dict(cpu=18, active=1, freeMiB=8192)
        if method == "compose.start":
            row = session("winner", "A reviewed chat", project="same")
            row.update(agent="fake", model="small", repo=args["repo"], branch="saturn/new",
                       cwd="/new/worktree", driver="claude")
            self.created.append((machine, row))
            return row
        return super().reply(machine, method, args)


def controlled(binary, home):
    fixture = PlacementFixture()
    with serve(fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake, close_timeout=1) as server:
        url = f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        fixture.remotes = [dict(name="Mars", url=f"{url}/remote", token="credential-a")]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with window(binary, home, url, "fixture-only") as ui:
                eventually(lambda: fixture.calls("sessions.list", "remote"), "matching environment")
                machines(ui)
                ui.press("placement-always")
                ui.press("placement-cpu-60")
                ui.press("placement-memory-2")
                finish_settings(ui)
                launch(ui, "same")
                choose(ui, "always")
                ui.text("dialog-input", "Local until approved")
                ui.press("dialog-accept")
                assert "Mars" in ui.show("placement-destination")["text"]
                assert "mirror" in ui.show("placement-repo")["text"]
                assert len(fixture.capacity) == 2 and fixture.capacity[1] - fixture.capacity[0] >= 1
                assert not fixture.calls("workers.capacity")
                # An incompatible provider update after review must stop the launch.
                fixture.remote_run = "unreviewed-agent"
                ui.press("placement-confirm")
                ui.show("dialog-accept")
                assert not fixture.created
                assert ui.show("dialog-input")["text"] == "Local until approved"
                ui.press("dialog-accept")
                ui.show("placement-confirm")
                fixture.remote_active = 4
                ui.press("placement-confirm")
                ui.show("dialog-accept")
                assert not fixture.created
                print("PASS  CPU resampling, matching origins with renamed repo, stale agent and capacity checks")
                fixture.remote_active = 0
                ui.press("dialog-accept")
                ui.show("placement-confirm")
                before = len(fixture.calls("sessions.list", "remote"))
                fixture.remotes[0]["token"] = "credential-b"
                fixture.socket.send(json.dumps(dict(event="machines.changed", data=fixture.remotes)))
                eventually(lambda: len(fixture.calls("sessions.list", "remote")) > before, "new endpoint")
                ui.show("dialog-accept")
                assert "No eligible machine" in ui.show("placement-hint")["text"]
                assert not fixture.created
                assert "placement-confirm" not in elements(ui.win)
                choose(ui, "online")
                ui.press("dialog-accept")
                assert "Mars" in ui.show("placement-destination")["text"]
                ui.press("placement-back")
                print("PASS  replacement credential invalidates approval and does not inherit trusted limits")
                fixture.hold = True
                start = time.monotonic()
                ui.press("dialog-accept")
                assert "this machine" in ui.show("placement-destination")["text"]
                assert time.monotonic() - start >= 3.8
                fixture.release.set()
                ui.win.wait(.3)
                assert "this machine" in ui.show("placement-destination")["text"]
                assert not fixture.created and all("prompt" not in p for _, _, p in fixture.requests)
                ui.press("placement-confirm")
                ui.show("chat-input")
                assert len(fixture.created) == 1 and fixture.created[0][0] == "local"
                assert fixture.calls("compose.start")[0]["prompt"] == "Local until approved"
                assert not fixture.calls("compose.start", "remote") and not fixture.errors, fixture.errors
                print("PASS  slow host timeout, ignored late reply and exactly one launch on the reviewed machine")
        finally:
            fixture.release.set()
            server.shutdown()
            thread.join(2)


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--only", choices=("fixture", "daemon"))
    args = parser.parse_args()
    if args.only != "daemon":
        with tempfile.TemporaryDirectory(prefix="saturn-auto-fixture-") as directory:
            controlled(args.binary, Path(directory))
    if args.only != "fixture":
        with tempfile.TemporaryDirectory(prefix="saturn-auto-") as directory:
            actual(args.binary, args.daemon, Path(directory))
