#!/usr/bin/env python3
"""Exercise the installed Codex app-server with a loopback Responses fixture.

Temporarily overrides only the fixture's Codex command. No personal login,
configuration, hosted generation, tools or repository are used.
"""
from argparse import ArgumentParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shlex
import shutil
import tempfile
from threading import Thread

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from keyboard import Keyboard, review_work
from native import Window
from plans import setup
from workspace import ROOT


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        if not self.path.endswith("/responses"):
            self.send_error(404)
            return
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.server.responded = True
        text = "Offline refund check completed"
        model = dict(id="resp_test", model="gpt-5.4", object="response", created_at=1)
        item = dict(id="msg_test", type="message", role="assistant", phase="final_answer",
                    content=[dict(type="output_text", text=text, annotations=[])])
        events = [
            dict(type="response.created", response=dict(model, status="in_progress", output=[])),
            dict(type="response.output_item.added", output_index=0, item=dict(item, content=[])),
            dict(type="response.output_text.delta", output_index=0, content_index=0,
                 item_id=item["id"], delta=text),
            dict(type="response.output_item.done", output_index=0, item=item),
            dict(type="response.completed", response=dict(model, status="completed", output=[item],
                 usage=dict(input_tokens=700, output_tokens=10, total_tokens=710))),
        ]
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event in events:
            self.wfile.write(f"event: {event['type']}\ndata: {json.dumps(event)}\n\n".encode())


def exercise(args, home, server):
    _, repo = setup(home)
    tool = home / "fixture-codex"
    config = home / "codex"
    config.mkdir()
    (config / "config.toml").write_text(f"""
model_provider="fixture"
model_context_window=64000
check_for_update_on_startup=false
[analytics]
enabled=false
[model_providers.fixture]
name="Fixture"
base_url="http://127.0.0.1:{server.server_port}/v1"
wire_api="responses"
""")
    # Keep the app-server on stdio so it exits with this test.
    tool.write_text(f"""#!/bin/sh
export CODEX_HOME={shlex.quote(str(config))}
if [ "$2" = daemon ]; then exit 1; fi
exec {shlex.quote(args.codex)} "$@"
""")
    tool.chmod(0o700)
    (home / "config/config.toml").write_text(f"""
[daemon]
shell = '/bin/sh'
name = 'offline fixture'
[agents.codex]
run = '{tool} --model {{model}} {{prompt}}'
chat = 'codex'
models = ['gpt-5.4']
[worktrees]
cleanup = false
""")
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}") as ws:
            pid = call(ws, "projects.add", paths=[str(repo)], name="release")["id"]
            flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(args.binary, home, flags, 1352, 960, env) as win:
                k = Keyboard(win)
                k.show("project-home")
                k.choose("release", "space", "p")
                k.press("space", "a")
                k.focus("task-title")
                k.type("Refund amount")
                k.press("ctrl+s")
                task = eventually(lambda: next(iter(call(ws, "board.list")), None), "create")
                assert task["projectId"] == pid
                k.focus("task-card-" + task["ref"])
                k.press("a")
                k.focus("task-add-subtasks")
                k.type("Check refund fees")
                k.press("ctrl+s")
                k.focus("task-card-" + task["ref"])
                k.press("s")
                assert k.focus("subtask-agent")["text"] == "codex"
                k.press("Tab")
                k.focus("subtask-branch")
                k.type("codex-check")
                assert not call(ws, "sessions.list")
                k.press("ctrl+Return")
                session = eventually(lambda: next(iter(call(ws, "sessions.list")), None), "session")
                assert session["projectId"] == pid and session["agent"] == "codex"
                assert session["branch"] == "codex-check" and session["cwd"] != str(repo)
                assert Path(session["cwd"]).is_relative_to(home)
                k.show("chat-input")
                def answered():
                    state = call(ws, "chat.get", id=session["id"])
                    if any(i.get("tone") == "error" for i in state["items"]):
                        raise AssertionError(str(state["items"][-1])[:500])
                    return not state["busy"] and any(i.get("kind") == "assistant" and
                        i["text"] == "Offline refund check completed" for i in state["items"])
                eventually(answered, "the local Codex app-server finishes")
                assert server.responded
                review_work(k, ws, home, repo, Path(session["cwd"]), session["id"], task["ref"])
                print("PASS  keyboard task → isolated Git branch → local Codex app-server → Rune chat")


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--codex", default=shutil.which("codex"))
    args = parser.parse_args()
    if not args.codex:
        parser.error("Provide the installed Codex CLI")
    with tempfile.TemporaryDirectory() as root, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.responded = False
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            exercise(args, Path(root).resolve(), server)
        finally:
            server.shutdown()
            worker.join()
