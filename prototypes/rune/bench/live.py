"""Socket regression test for the native Rune desktop, using a local fake daemon.

Build the debug binary, then run python3 bench/live.py from prototypes/rune.
Requires Xvfb, xdotool and the Python websockets package (14 or later).
"""
import argparse
import json
from http import HTTPStatus
from pathlib import Path
import tempfile
import threading
import time
from urllib.parse import urlsplit

from native import Window
from websockets.exceptions import ConnectionClosed
from websockets.sync.server import serve


def session(key, title, *, project="local", view="chat"):
    return dict(id=key, title=title, projectId=project, repo="saturn", branch="feature/fixture",
                cwd="/fixture", kind="agent", agent="codex", model="codex", command=[],
                titleLocked=False, status="idle", archived=False, createdAt=0,
                lastActivity=1000 if key == "active" else 1, view=view, driver="codex", access="ask")


def assistant(text):
    return dict(kind="assistant", id="answer", text=text)


class Fixture:
    """A second endpoint verifies that machine-scoped requests are routed correctly."""

    def __init__(self):
        self.socket = None
        self.remote_socket = None
        self.remotes = []
        self.offline = threading.Event()
        self.requests = []
        self.errors = []
        self.revision = 1
        self.board_title = "Live work item"

    def handshake(self, connection, request):
        if self.offline.is_set() and urlsplit(request.path).path != "/remote":
            return connection.respond(HTTPStatus.SERVICE_UNAVAILABLE, "Test disconnect")

    def calls(self, method, machine="local"):
        return [args for host, name, args in self.requests if (host, name) == (machine, method)]

    def emit(self, event, **data):
        self.socket.send(json.dumps(dict(event=event, data=data)))

    def handle(self, ws):
        machine = "remote" if urlsplit(ws.request.path).path == "/remote" else "local"
        if machine == "local":
            self.socket = ws
        else:
            self.remote_socket = ws
        try:
            for raw in ws:
                data = json.loads(raw)
                method, args = data["method"], data["params"]
                self.requests.append((machine, method, args))
                # Lose the first acknowledgement after receipt. The client must
                # show an unconfirmed turn even after the socket comes back.
                if (method == "chat.send" and args["text"] == "uncertain"
                        and len(self.calls("chat.send")) == 2):
                    self.offline.set()
                    ws.close(1011, "Fixture lost reply")
                    return
                result = self.reply(machine, method, args)
                ws.send(json.dumps({"id": data["id"], "result": result}))
        except ConnectionClosed:
            pass
        except Exception as error:
            self.errors.append(error)

    def reply(self, machine, method, args):
        remote = machine == "remote"
        if method == "hello":
            return dict(machine="Mars" if remote else "Local", rune=1)
        if method == "machines.list" and not remote:
            return self.remotes
        if method == "hub.settings" and not remote:
            return dict(joined=None, enabled=False, organization="", members=[])
        if method == "projects.list":
            return [dict(id="local", name="Release" if remote else "Saturn", repos=[], createdAt=0)]
        if method == "sessions.list":
            if remote:
                # Deliberately reuse both local IDs, as with a cloned Saturn profile.
                return [session("active", "A different machine", project="local")]
            return [session("active", "Live conversation"), session("pty", "Terminal", view="terminal")]
        if method == "sessions.changes":
            return dict(total=0, files=[])
        if method in ("sessions.search", "chat.turns", "chat.statuses", "chat.limited", "composer.paths"):
            return []
        if method == "config.repo":
            return dict(path="/fixture", hasConfig=True, setup=[], commands=[], tests=[], services=dict(ports={}), errors=[])
        if method == "forge.get":
            return dict(items=[], repos=[], accounts=[], loading=False)
        if method == "board.list":
            return [{"id": "1", "ref": "local/1", "title": self.board_title, "projectId": "local",
                     "body": "", "path": "local/tasks/1.md", "updatedAt": 1, "column": "doing",
                     "status": "doing", "blockedBy": [], "waitingOn": [], "subtasks": []}]
        if method == "rune.status":
            return dict(enabled=True, revision=self.revision, commands=[
                dict(id="user.fixture", label="Run fixture", keys="ctrl+shift+j")])
        if method == "rune.run":
            return dict(message="Fixture command ran")
        if method == "chat.get":
            text = "Remote transcript" if remote else "Local transcript"
            return dict(sessionId=args["id"], items=[assistant(text)], ready=True, busy=False, approvals=[])
        if method == "plugins.get":
            return dict(dir="/fixture/plugins", plugins=[], code=[], theme=None)
        if method in ("app.get", "chat.resume", "chat.context"):
            return {}
        if method == "chat.send":
            item = dict(kind="user", id=f"turn-{len(self.requests)}", text=args["text"], images=[])
            self.emit("chat.item", sessionId=args["id"], item=item)
            return item
        if method == "editor.list":
            return [dict(name="fixture.rs", directory=False)]
        if method == "editor.read":
            return dict(text="fn fixture() {}\n", revision="fixture-v1")
        if method == "pty.attach":
            return dict(scrollback="Local terminal\r\n$ ")
        if method in ("pty.detach", "pty.input", "pty.resize"):
            return None
        raise AssertionError(f"Unexpected RPC {machine}.{method} {args}")


def exercise(window, fixture):
    def tree():
        if fixture.errors:
            raise fixture.errors[0]
        return window.inspect()["tree"]["elements"]

    def wait_for(description, predicate):
        end = time.monotonic() + 12
        while time.monotonic() < end:
            if fixture.errors:
                raise fixture.errors[0]
            result = predicate()
            if result:
                return result
            window.wait(.08)
        visible = [e.get("text", "") for e in tree() if e.get("text")]
        window.fail(f"Timed out waiting for {description}. Visible text: {visible!r}")

    def contains(text):
        wait_for(text, lambda: any(text in e.get("text", "") for e in tree()))

    def element(key):
        return wait_for(key, lambda: next((e for e in tree() if e.get("key") == key), None))

    def click(key):
        x, y, w, h = element(key)["rect"]
        window.click(x + w / 2, y + h / 2)

    def submit(text):
        click("chat-input")
        window.x("type", "--delay", "8", text)
        wait_for("the full draft", lambda: element("chat-input").get("text") == text)
        window.key("Return")

    calls = fixture.calls
    element("rail-thread-active")
    element("rail-thread-@1:active")
    click("rail-thread-active")
    contains("Local transcript")
    assert calls("sessions.list") and calls("sessions.list", "remote")
    assert calls("app.get") and not calls("app.get", "remote")
    assert calls("plugins.get") and not calls("plugins.get", "remote")
    assert calls("chat.get")[-1]["id"] == "active"
    assert not calls("rune.run") and not calls("chat.send")
    fixture.revision = 2
    fixture.emit("rune.changed")
    wait_for("refreshed command registry", lambda: len(calls("rune.status")) >= 2)
    window.wait(.25)
    window.key("ctrl+shift+j")
    contains("Fixture command ran")
    assert calls("rune.run") == [dict(id="user.fixture", revision=2, sessionId="active")]

    fixture.emit("chat.item", sessionId="active", item=dict(kind="assistant", id="push", text="New event"))
    fixture.emit("chat.delta", sessionId="active", itemId="push", text=" was streamed")
    contains("New event was streamed")
    click("editor-file-fixture.rs")
    wait_for("editor.read", lambda: calls("editor.read"))
    assert calls("editor.read")[-1]["path"] == "fixture.rs"
    contains("fixture.rs")

    click("rail-thread-pty")
    wait_for("pty.attach", lambda: calls("pty.attach"))
    assert calls("pty.attach")[-1]["id"] == "pty"
    click("rail-thread-@1:active")
    contains("Remote transcript")
    assert calls("pty.detach")[-1]["id"] == "pty"
    assert calls("chat.get", "remote")[-1]["id"] == "active"
    fixture.remote_socket.send(json.dumps(dict(event="chat.item", data=dict(
        sessionId="active", item=dict(id="remote-only", kind="assistant", text="Second host update")))))
    contains("Second host update")
    click("editor-file-fixture.rs")
    wait_for("remote editor read", lambda: calls("editor.read","remote"))
    assert calls("editor.read", "remote")[-1]["sessionId"] == "active"
    window.key("ctrl+shift+j")
    contains("Choose a local thread")
    assert len(calls("rune.run")) == 1 and not calls("rune.run","remote")
    click("diagnostic")
    assert not calls("chat.send", "remote") and not calls("rune.status", "remote")
    click("rail-thread-active")
    contains("Local transcript")
    assert all("Second host update" not in e.get("text", "") for e in tree())
    print("PASS  same IDs on two hosts, local-only commands, pushed events, editor routing, PTY detach")

    submit("explicit")
    wait_for("first chat.send", lambda: calls("chat.send"))
    assert calls("chat.send") == [dict(id="active", text="explicit")]
    count = len(calls("chat.get"))
    submit("uncertain")
    wait_for("dropped connection", fixture.offline.is_set)
    contains("Not confirmed")
    contains("uncertain")
    contains("Connection lost")
    fixture.offline.clear()
    wait_for("history reload after reconnect", lambda: len(calls("chat.get")) > count)
    contains("Local transcript")
    fixture.emit("chat.status", sessionId="active", busy=False, approvals=[])
    window.wait(.4)
    contains("Not confirmed")
    assert [r["text"] for r in calls("chat.send")] == ["explicit", "uncertain"]
    click("chat-now-0")
    wait_for("explicit retry", lambda: len(calls("chat.send")) == 3)
    wait_for("retry acknowledged", lambda: not any(e.get("key") == "chat-now-0" for e in tree()))
    assert [r["text"] for r in calls("chat.send")] == ["explicit", "uncertain", "uncertain"]
    assert len(calls("rune.run")) == 1
    print("PASS  send, offline state, reconnect, no implicit retry, explicit retry")

    assert not calls("board.list")
    click("rail-link-0")
    contains("Live work item")
    fixture.board_title = "Changed work item"
    fixture.emit("board.changed", projectId="local", ref="local/1")
    contains("Changed work item")
    click("tasks-back")
    count = len(calls("board.list"))
    fixture.emit("board.changed", projectId="local", ref="local/1")
    # A subsequent event on the same socket proves the first one was consumed.
    fixture.emit("chat.item", sessionId="active", item=dict(kind="assistant", id="end", text="Still connected"))
    contains("Still connected")
    assert len(calls("board.list")) == count and not calls("board.list", "remote")
    assert not fixture.errors
    print("PASS  tasks fetch on navigation, live update, no hidden refresh")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path(__file__).resolve().parents[1]
                        / "target/debug/saturn-rune-demo")
    args = parser.parse_args()
    fixture = Fixture()
    with tempfile.TemporaryDirectory(prefix="saturn-live-") as directory, serve(
        fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake, close_timeout=1
    ) as server:
        root = Path(directory)
        url = f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        fixture.remotes = [dict(name="Mars", url=f"{url}/remote", token="fixture-only")]
        (root / "config").mkdir()
        (root / "config/config.toml").write_text(
            f'[machines.Mars]\nurl = "{url}/remote"\ntoken = "fixture-only"\n')
        env = dict(SATURN_URL=url, SATURN_TOKEN="fixture-only")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            flags = ["--live", "--bundled", "--inspect-socket", str(root / "rune.sock")]
            with Window(args.binary, root, flags, 1440, 900, env) as window:
                exercise(window, fixture)
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    main()

