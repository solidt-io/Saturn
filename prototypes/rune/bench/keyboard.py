#!/usr/bin/env python3
"""Drive a real project, board, agent worktree and terminal without a pointer.

Only the agent transport is a fixture. It never uses an installed personal
agent, project, display, clipboard, repository or server.
"""
import argparse
from pathlib import Path
import tempfile

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from native import Window
from plans import setup
from workspace import ROOT


class Keyboard:
    def __init__(self, win):
        self.win = win

    def rows(self):
        return [r for r in self.win.inspect()["tree"]["elements"]
                if r.get("key") and not r.get("inert") and not r.get("exiting")]

    def show(self, key):
        return eventually(lambda: next((r for r in self.rows() if r["key"] == key), None), key)

    def focus(self, key):
        return eventually(lambda: next((r for r in self.rows()
                                       if r["key"] == key and r.get("focused")), None), "focus " + key)

    def press(self, *keys):
        self.win.x("key", "--delay", "45", *keys)
        self.win.wait(0.13)

    def type(self, text):
        self.win.x("type", "--delay", "16", "--", text)
        self.win.wait(0.14)

    def choose(self, query, *keys):
        self.press(*keys)
        self.focus("palette-search")
        self.type(query)
        self.show("palette-choice-0")
        self.press("Return")


def exercise(k, ws, home, repo, project):
    k.show("project-home")
    k.press("space", "p")
    k.focus("palette-search")
    k.press("F6")
    k.focus("palette-results")
    k.press("j", "k", "shift+g", "g", "g", "slash")
    k.focus("palette-search")
    k.type("release")
    k.press("F6", "Return")
    k.press("ctrl+shift+b")
    k.show("page-tasks")
    k.press("c")
    k.focus("task-title")
    k.type("Refund flow")
    k.press("F6")
    k.focus("page-close")
    k.press("j")
    k.focus("task-project")
    k.press("shift+g")
    k.focus("task-save")
    k.press("g", "g")
    k.focus("page-close")
    k.press("shift+slash")
    # Help is visible but inert outside the modal focus trap.
    assert any(r.get("key") == "navigation-help" for r in k.win.inspect()["tree"]["elements"])
    k.press("Escape", "i")
    assert k.focus("task-title")["text"] == "Refund flow"
    assert not call(ws, "board.list")
    k.press("ctrl+s")
    task = eventually(lambda: next((r for r in call(ws, "board.list") if r["title"] == "Refund flow"), None),
                      "save task from the title")
    assert task["projectId"] == project
    ref = task["ref"]
    card = "task-card-" + ref
    k.focus(card)

    def read():
        return call(ws, "board.get", ref=ref)

    k.press("a")
    k.focus("task-add-subtasks")
    k.type("Check refund fees")
    k.press("ctrl+s")
    eventually(lambda: read()["subtasks"], "save one subtask")
    k.focus(card)
    k.press("slash")
    k.focus("tasks-search")
    k.type("refund")
    k.press("Return")
    k.focus(card)
    k.press("s")
    assert k.focus("subtask-agent")["text"] == "codex"
    assert not call(ws, "sessions.list")
    k.press("ctrl+a")
    k.type("fake")
    k.press("Tab")
    k.focus("subtask-branch")
    k.type("refund-check")
    assert not call(ws, "sessions.list")
    k.press("ctrl+Return")
    sid = eventually(lambda: read()["subtasks"][0].get("sessionId"), "agent accepted the subtask")
    session = next(s for s in call(ws, "sessions.list") if s["id"] == sid)
    assert session["projectId"] == project and session["agent"] == "fake"
    assert session["branch"] == "refund-check" and session["cwd"] != str(repo)
    checkout = Path(session["cwd"])
    assert checkout.is_relative_to(home)
    assert "Check refund fees" in session["prompt"]
    eventually(lambda: (home / "agent-argv").is_file(), "fixture ran in worktree")
    k.show("chat-input")
    # The fixture requests permission for a harmless tool. Navigating to
    # it must not decide anything until the user explicitly presses Enter.
    approval = eventually(lambda: next(iter(call(ws, "chat.get", id=sid)["approvals"]), None),
                          "agent asks permission")
    k.choose("chat.approval", "ctrl+shift+p")
    k.focus("chat-decide-" + approval["id"] + "-deny")
    assert call(ws, "chat.get", id=sid)["approvals"]
    k.press("Return")
    eventually(lambda: not call(ws, "chat.get", id=sid)["busy"], "fixture completes after rejection")
    assert not (checkout / "x").exists()
    print("PASS  keyboard project → task → checklist → explicit handoff in a new branch")

    review_work(k, ws, home, repo, checkout, sid, ref)

    k.choose("refund flow", "ctrl+shift+k")
    k.focus("task-title")
    k.press("Escape")
    k.focus(card)
    print("PASS  global task lookup")

    # Documents and files use scoped RPCs. Nothing from a different project
    # should open just because a page number or title is repeated.
    page = dict(id=0, version=0, parent=None, task=ref, title="Billing charter", body="Private draft")
    call(ws, "board.docs", project="project:" + project, request=dict(action="save", page=page))
    k.choose("bllngchrtr", "ctrl+shift+k")
    k.show("docs-preview")
    assert any(r.get("text") == page["title"] for r in k.win.inspect()["tree"]["elements"])
    k.choose("check refund fees", "ctrl+shift+k")
    k.show("chat-input")
    k.choose("turn-example.txt", "ctrl+shift+k")
    k.show("editor-code")
    (checkout / "turn-extra.txt").write_text("extra\n")
    k.press("ctrl+p")
    k.focus("editor-query")
    k.type("turn-")
    k.show("editor-hit-1")
    k.press("F6")
    k.focus("editor-results")
    k.press("g", "g", "v", "j")
    assert "VISUAL · 2 files" in k.show("editor-results-keys")["text"]
    k.press("y", "slash")
    k.focus("editor-query")
    assert "VISUAL" not in k.show("editor-results-keys")["text"]
    k.press("Escape")
    k.focus("input")  # Code pane's nested text input
    k.press("F6", "i")
    k.focus("input")
    print("PASS  file picker preserves input, selects multiple paths and restores editor focus")
    k.press("F6", "space", "s")
    k.focus("rail-thread-" + sid)
    k.press("v", "Escape")
    k.focus("rail-thread-" + sid)
    k.press("Return")
    k.choose("focus_input", "ctrl+shift+p")
    k.focus("chat-input")
    k.type("jk hi / g")
    k.press("F6", "shift+g", "v", "k", "q")
    quote = k.focus("chat-input")["text"]
    assert "jk hi / g" in quote and "> declined" in quote and "Check refund fees" in quote
    assert len(call(ws, "chat.get", id=sid)["items"]) == 2, "quoting must not send a message"
    print("PASS  fuzzy project doc, thread and file, thread selection, message range and unsent quote")

    k.press("F6", "space", "b")
    k.show("page-tasks")
    k.choose(">task.work", "ctrl+shift+k")
    k.focus(card)
    k.win.x("windowsize", k.win.wid, "540", "820")
    k.win.wait(0.35)
    k.press("slash")
    k.focus("tasks-search")
    k.type("fees")
    k.press("Return")
    k.focus(card)
    assert not any(r["key"] == "tasks-search" for r in k.rows())
    k.press("shift+slash")
    k.show("navigation-help")
    k.press("Escape")
    k.focus(card)
    print("PASS  compact board opens and closes the filter drawer and shows contextual help")


def review_work(k, ws, home, repo, checkout, sid, ref):
    card = "task-card-" + ref

    def read():
        return call(ws, "board.get", ref=ref)

    k.choose("pane.shell", "ctrl+shift+p")
    k.show("terminal-grid")
    k.focus("terminal-grid")
    k.type("echo jk hilg")
    k.press("F6", "space")
    k.show("keys-continuations")
    k.press("Escape", "i")
    k.focus("terminal-grid")
    k.type(" >> turn-example.txt")
    k.press("Return")
    proof = checkout / "turn-example.txt"
    eventually(lambda: "jk hilg" in proof.read_text(), "normal mode preserves terminal typing")
    assert (repo / proof.name).read_text() == "existing draft\n"
    k.type('grep -qx "jk hilg" turn-example.txt && echo ok > "$HOME/check-passed"')
    k.press("Return")
    eventually(lambda: (home / "check-passed").is_file(), "run a shell test in the worktree")
    assert (home / "check-passed").read_text().strip() == "ok"
    print("PASS  terminal input, leave, cancel, resume, worktree isolation and test command")

    k.choose("focus_input", "ctrl+shift+p")
    k.focus("chat-input")
    k.choose("session.changes", "ctrl+shift+p")
    k.show("workspace-file-0")
    k.press("ctrl+shift+h")
    k.focus("palette-search")
    k.type("workspace-file-0")
    k.show("palette-choice-0")
    k.press("F6", "y")
    k.focus("palette-results")
    k.press("slash", "ctrl+a", "ctrl+v")
    assert k.focus("palette-search")["text"] == "focus:workspace-file-0"
    k.press("Return")
    k.focus("workspace-file-0")
    k.press("Return")
    eventually(lambda: any("jk hilg" in str(r.get("text", "")) for r in k.win.inspect()["tree"]["elements"]),
               "read the actual worktree diff")
    # Simulate the agent’s MCP task_review event, never a user approval.
    call(ws, "board.review", session=sid, note="Please check fees")
    k.press("ctrl+shift+b")
    k.focus(card)
    k.choose("task.review", "ctrl+shift+p")
    k.focus("subtask-check-0")
    assert not read()["subtasks"][0]["done"]
    k.press("Return")
    eventually(lambda: read()["subtasks"][0]["done"], "explicit review confirmation")
    k.press("Escape")
    k.focus(card)
    assert read()["status"] == "review"
    k.press("shift+Right")
    eventually(lambda: read()["status"] == "done", "move reviewed task to Done")
    k.focus(card)
    print("PASS  worktree diff, explicit subtask approval and keyboard move to Done")

def run(args, home):
    scratch, repo = setup(home)
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        with connect(f"{url}/?token={token}") as ws:
            call(ws, "projects.add", paths=[str(scratch)], name="scratch")
            project = call(ws, "projects.add", paths=[str(repo)], name="release")["id"]
            flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
            env = dict(SATURN_URL=url, SATURN_TOKEN=token)
            with Window(args.binary, home, flags, 1552, 1024, env) as win:
                keys = Keyboard(win)
                try:
                    exercise(keys, ws, home, repo, project)
                except Exception:
                    rows = keys.rows()
                    print("Focus", [r["key"] for r in rows if r.get("focused")])
                    print("Keys", [r["key"] for r in rows][-35:])
                    print("UI", [r["text"][:150] for r in win.inspect()["tree"]["elements"]
                                  if r.get("text")][-12:])
                    raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as root:
        run(args, Path(root).resolve())
