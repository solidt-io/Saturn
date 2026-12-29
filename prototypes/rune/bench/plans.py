#!/usr/bin/env python3
"""Exercise Saturn's real plan and command paths on a private X display.

Only the agent is a fixture. It is the same Claude stream-json adapter used by
the legacy desktop end-to-end suite. No user login, project or API key is read.
"""
from argparse import ArgumentParser
from contextlib import contextmanager
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from workspace import OUT, ROOT, click, elements, wait_for


PROMPT = "Draft a release checklist"
PLAN = "# Release checklist\n\n1. Read notes\n2. Test the build"


def setup(home):
    plain, repo = home / "scratch", home / "release"
    plain.mkdir()
    repo.mkdir()
    (repo / "turn-example.txt").write_text("existing draft\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), GIT_CONFIG_NOSYSTEM="1")
    for args in [["init", "-b", "main"], ["add", "."],
                 ["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-m", "fixture"]]:
        subprocess.run(["git", *args], cwd=repo, env=env, check=True, stdout=subprocess.DEVNULL)
    runtime = shutil.which("node") or shutil.which("bun")
    if runtime is None:
        raise RuntimeError("The test-only Claude stream fixture needs node or bun")
    fake = home / "fake"
    adapter = ROOT.parents[1] / "tests/fake-claude.mjs"
    fake.write_text(
        '#!/bin/sh\nexport CLAUDE_CONFIG_DIR="$HOME/.claude"\n'
        'printf "%s\\n" "$*" >>"$HOME/agent-argv"\n'
        f'exec {shlex.quote(runtime)} {shlex.quote(str(adapter))} "$@"\n')
    fake.chmod(0o700)
    (home / "config").mkdir()
    (home / "config/config.toml").write_text(f"""
[daemon]
shell = '/bin/sh'
name = 'offline fixture'
[agents.fake]
run = '{fake} --model {{model}} {{prompt}}'
chat = 'claude'
models = ['small']
[worktrees]
cleanup = false
""")
    return plain, repo


@contextmanager
def window(args, home, env):
    flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
    with Window(args.binary, home, flags, 1552, 1104, env) as win:
        try:
            yield Controls(win)
        except Exception:
            if not args.no_snapshots:
                win.snap(args.out / "plans-failed.png")
            tree = elements(win)
            print("Controls", [k for k in tree if k.startswith(
                ("dialog-", "chat-", "rail-", "choose-", "terminal-"))][-80:])
            print("Text", [e.get("text", "")[:145] for e in win.inspect()["tree"]["elements"]
                           if e.get("text")][-25:])
            print((home / "daemon.log").read_text(errors="replace")[-800:])
            raise


class Controls:
    def __init__(self, win):
        self.win = win

    def show(self, key):
        return wait_for(self.win, lambda e: key in e and not e[key].get("inert"), key)[key]

    def press(self, key):
        x, y, w, h = self.show(key)["rect"]
        assert 0 < x + w / 2 < self.win.width and 0 < y + h / 2 < self.win.height, (key, (x, y, w, h))
        click(self.win, key)
        self.win.wait(.1)

    def text(self, key, value):
        self.press(key)
        self.win.key("ctrl+a", "BackSpace")
        if value:
            self.win.x("type", "--delay", "8", value)
        wait_for(self.win, lambda e: e.get(key, {}).get("text", "") == value, value)

    def compose(self, project):
        self.press("rail-compose-" + project)
        self.press("choose-agent")
        agents = wait_for(self.win, lambda e: any(k.startswith("choose-agent-") and v.get("label") == "fake"
                                                  for k, v in e.items()), "installed fixture agent")
        self.press(next(k for k, v in agents.items() if k.startswith("choose-agent-") and v.get("label") == "fake"))
        self.text("dialog-model", "small")


def workflow(args, home):
    plain, repo = setup(home)
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}") as ws:
            scratch, release = [call(ws, "projects.add", paths=[str(folder)], name=folder.name)["id"]
                                for folder in (plain, repo)]

            def sessions():
                return call(ws, "sessions.list")

            def session_for(project):
                return eventually(lambda: next((s for s in sessions() if s["projectId"] == project), None),
                                  "new session in correct project")

            with window(args, home, env) as ui:
                win = ui.win
                ui.compose(scratch)
                ui.show("dialog-no-git")
                assert elements(win)["choose-worktree"]["label"] == "Current folder"
                ui.press("dialog-terminal")
                ui.text("dialog-input", "check alpha")
                command = wait_for(win, lambda e: "check alpha" in e.get("dialog-command-preview", {}).get("label", ""),
                                   "command preview")["dialog-command-preview"]["label"]
                expected = call(ws, "compose.preview", agent="fake", model="small", prompt="check alpha",
                                attachments=[], access="auto")["display"]
                assert command == expected, (command, expected)
                ui.text("dialog-input", "check beta")
                wait_for(win, lambda e: "check beta" in e.get("dialog-command-preview", {}).get("label", ""),
                         "preview refreshed")
                if not args.no_snapshots:
                    win.snap(args.out / "plans-preview.png")
                assert not sessions() and not (home / "agent-argv").exists(), "preview launched the agent"
                ui.press("dialog-accept")
                first = session_for(scratch)
                assert first["view"] == "terminal" and Path(first["cwd"]) == plain
                eventually(lambda: (home / "agent-argv").exists() and "check beta" in (home / "agent-argv").read_text(),
                           "the selected terminal prompt was launched")
                print("Verified command preview without execution, refresh, terminal launch and a non-Git folder.")

                ui.compose(release)
                assert ui.show("choose-worktree")["label"] == "New worktree"
                ui.press("choose-worktree")
                ui.press("dialog-plan")
                ui.text("dialog-input", PROMPT)
                assert "choose-access" not in elements(win)
                ui.press("dialog-accept")
                session = session_for(release)
                sid = session["id"]
                assert session["view"] == "chat" and Path(session["cwd"]) == repo
                assert session["access"] == "auto", session["access"]
                turns = lambda: call(ws, "chat.turns", id=sid)
                history = eventually(turns, "completed plan")
                assert len(history) == 1 and history[0]["plan"] is True, history
                assert "--tools Read,Glob,Grep" in (home / "agent-argv").read_text()
                plan_id = history[0]["id"]
                key = lambda name: f"chat-plan-{name}-{plan_id}"
                assert ui.show(key("title"))["label"] == "Release checklist"
                assert not (repo / "release-checklist.md").exists()
                win.wait(.3)
                if not args.no_snapshots:
                    win.snap(args.out / "plans-proposed.png")
                plain_text = [e.get("text", "") for e in win.inspect()["tree"]["elements"]]
                assert PROMPT in plain_text and not any("Plan only." in t for t in plain_text)
                ui.press("chat-input")
                win.key("Up")
                wait_for(win, lambda e: e.get("chat-input", {}).get("text") == PROMPT, "recall the original user prompt")
                win.key("Down")
                wait_for(win, lambda e: "chat-input" in e and not e["chat-input"].get("text"), "clear past newest")
                assert "90% context" in ui.show("chat-context")["label"]
                ui.press("chat-context")
                ui.press("chat-menu-cancel")
                ui.press(key("save"))
                ui.press(key("cancel"))
                path = repo / "release-checklist.md"
                assert not path.exists(), "cancelling Save wrote the plan"
                ui.press(key("save"))
                ui.press(key("confirm"))
                eventually(path.exists, "saved plan")
                assert path.read_text() == PLAN + "\n"
                path.write_text("Existing plan\n")
                ui.press(key("save"))
                ui.press(key("confirm"))
                ui.show("chat-dismiss")
                assert path.read_text() == "Existing plan\n"
                ui.press("chat-dismiss")
                ui.text("chat-input", "Keep this draft")
                ui.press(key("revise"))
                assert ui.show("chat-input")["text"] == f"Keep this draft\n\nRevise this plan:\n\n{PLAN}\n\nRequested changes:\n"
                assert len(turns()) == 1
                ui.text("chat-input", "")
                ui.press(key("implement"))
                assert ui.show("chat-input")["text"] == "PLEASE IMPLEMENT THIS PLAN:\n" + PLAN
                proof = repo / "turn-example.txt"
                assert proof.read_text() == "existing draft\n" and len(turns()) == 1
                ui.press("chat-send")
                eventually(lambda: proof.read_text() == "existing draft\nrelease ready\n", "confirmed implementation")
                eventually(lambda: [turn["plan"] for turn in turns()] == [True, False], "plan and implementation history")
                ui.show("chat-changes-" + turns()[-1]["id"])
                print("Verified read-only planning, exclusive save, preserved drafts and editable implementation.")

                ui.text("chat-input", "simulate quota")
                ui.press("chat-send")
                eventually(lambda: sid in call(ws, "chat.limited"), "usage limit event")
                wait_for(win, lambda e: "Reset / retry" in e.get("chat-limited", {}).get("label", ""),
                         "reset time while auto-resume is off")
                ui.press("chat-resume")
                ui.press("chat-menu-once")
                eventually(lambda: call(ws, "chat.resume", id=sid)["mode"] == "once", "resume once")
                wait_for(win, lambda e: "Retry" in e.get("chat-limited", {}).get("label", ""), "planned retry time")
                if not args.no_snapshots:
                    win.snap(args.out / "plans-limited.png")

            with window(args, home, env) as ui:
                ui.press("rail-thread-" + sid)
                ui.show("chat-limited")
                ui.press("chat-resume")
                ui.press("chat-menu-off")
                ui.text("chat-input", "continue")
                ui.press("chat-send")
                eventually(lambda: sid not in call(ws, "chat.limited"), "provider limit cleared")
                wait_for(ui.win, lambda e: "chat-limited" not in e, "active limit cleared")
                print("Verified rate limit event, retry preference, initial snapshot on reconnect and clear.")


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true", help="Run without ImageMagick")
    args = parser.parse_args()
    if not args.no_snapshots:
        args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-plans-") as directory:
        workflow(args, Path(directory))


if __name__ == "__main__":
    main()
