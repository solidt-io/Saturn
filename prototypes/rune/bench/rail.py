#!/usr/bin/env python3
"""Verify keyboard, selection and local thread organization through a real Rune window."""
import argparse
import json
from pathlib import Path
import tempfile
import threading

from websockets.sync.server import serve

from live import Fixture, session
from native import Window
from workspace import ROOT, click, elements, wait_for


class Threads(Fixture):
    def __init__(self):
        super().__init__()
        self.entries = [dict(session("active", "Live conversation"),
                             prompt="Details\nhttps://fixture.invalid/issues/45\nReview")]
        for n in range(1, 4):
            self.entries.append(dict(session(f"extra{n}", f"Another thread {n}"), lastActivity=400-n))

    def reply(self, machine, method, args):
        if machine == "local" and method == "sessions.list":
            return self.entries
        if method == "board.list":
            [task] = super().reply(machine, method, args)
            subtask = dict(index=0, text="Discuss", done=False, review=False, sessionId="active", notes=[])
            return [dict(task, subtasks=[subtask, dict(subtask, index=1)],
                         pr=dict(forge="fixture", repo="org/saturn", number=29, title="Task PR",
                                 url="https://fixture.invalid/pulls/29", draft=False))]
        if method == "board.history":
            return []
        if method == "sessions.search":
            if args["query"] == "backstory":
                if machine == "remote":
                    return []
                return [dict(session=self.entries[2], snippet="Private \x01backstory\x02 from a message")]
            if machine == "local":
                return [] if args["query"] or args["settledOnly"] else [dict(session=row) for row in self.entries]
            row = dict(session("settled", "Release notes"), archived=True, summaryPath="summaries/release.md",
                       settledAt=5500, lastActivity=5550)
            return [dict(session=row, snippet="Release \x01needle\x02 details")]
        if method == "sessions.archive":
            assert machine == "remote" and args == {"id": "settled", "archived": False}
            return session("settled", "Release notes")
        if method == "agents.list":
            return [dict(name="codex", run="unused", models=["codex"], chat="codex")]
        if method == "projects.branches":
            return dict(current="main", branches=["main", "feature/fixture"])
        if method == "compose.preview":
            return {"display": "codex " + ", ".join(item["label"] for item in args["attachments"])}
        if machine == "remote" and method == "chat.get":
            result = super().reply(machine, method, args)
            result["items"] += [
                dict(kind="reasoning", id="private", text="Internal note"),
                dict(kind="user", id="linked", text="Prior message\n\n--- Linked Saturn threads (context only) ---\nUnrelated excerpt")]
            return result
        return super().reply(machine, method, args)


class Rail:
    def __init__(self, win, fixture):
        self.win = win
        self.fixture = fixture
        self.show("rail-thread-@1:active")
        self.show("rail-thread-extra1")

    def show(self, key):
        def find(rows):
            if self.fixture.errors:
                raise self.fixture.errors[0]
            return key in rows and not rows[key].get("inert")
        return wait_for(self.win, find, key)

    def press(self, key):
        self.show(key)
        click(self.win, key)

    def point(self, key, button, modifier=None):
        x, y, w, h = self.show(key)[key]["rect"]
        if modifier:
            self.win.x("keydown", modifier)
        try:
            self.win.x("mousemove", round(x + w * .5), round(y + h * .5), "click", button)
        finally:
            if modifier:
                self.win.x("keyup", modifier)
        self.win.wait(.18)

    def drag(self, source, target, fx=.5, fy=.5):
        sx, sy, sw, sh = self.show(source)[source]["rect"]
        tx, ty, tw, th = self.show(target)[target]["rect"]
        sx, sy = sx + sw * .5, sy + sh * .5
        tx, ty = tx + tw * fx, ty + th * fy
        self.win.x("mousemove", round(sx), round(sy), "mousedown", 1)
        try:
            for n in range(1, 9):
                self.win.x("mousemove", round(sx + (tx - sx) * n / 8), round(sy + (ty - sy) * n / 8))
                self.win.wait(.05)
        finally:
            self.win.x("mouseup", 1)
        self.win.wait(.25)

    def options(self):
        return {r.get("label"): k for k, r in self.show("rail-menu").items() if k.startswith("rail-option-")}

    def choose(self, title):
        labels = self.options()
        assert title in labels, (title, labels)
        self.press(labels[title])

    def command(self, session_id, title):
        self.point("rail-thread-" + session_id, 3)
        self.choose(title)

    def folder(self):
        rows = wait_for(self.win, lambda e: any(k.startswith("rail-folder-group:") for k in e), "named folder")
        return next(key for key in rows if key.startswith("rail-folder-group:"))

    def rows(self, restored=False):
        self.press("rail-display")
        self.choose("Customize thread rows…")
        self.show("rail-row-layout")
        title = "rail-row-field-title"
        branch = "rail-row-field-branch"

        def in_band(key, index):
            def matches(e):
                x, y, w, h = e["rail-row-band-" + str(index)]["rect"]
                return y <= e[key]["rect"][1] < y + h
            wait_for(self.win, matches, key + " in band " + str(index))

        if restored:
            in_band(title, 1)
            in_band(branch, 2)
            assert "wrap" in self.show(title)[title]["label"]
            self.press("rail-row-detailed")
            self.win.key("Escape")
            self.show("rail-display")
            print("PASS  custom thread rows persist within their named window")
            return

        self.press("rail-row-compact")
        in_band(title, 0)
        in_band(branch, 3)
        self.press(title)
        assert "wrap" in self.show(title)[title]["label"]
        self.win.key("Down")
        in_band(title, 1)
        self.drag(branch, "rail-row-band-2", .04, .5)
        in_band(branch, 2)
        self.press("rail-row-add-2")
        self.press("rail-row-spacer-2-1")
        self.press("rail-row-height")
        self.press("rail-row-done")
        self.show("rail-band-active-2")
        self.win.wait(.42)
        print("PASS  compact preset, arrow keys, drag, wrap, spacer controls and live thread layout")

    def recent(self):
        def activate(row):
            self.press(f"rail-thread-{row}")
            self.show("chat-input")
            if "close-editor" in elements(self.win):
                self.press("close-editor")
                wait_for(self.win, lambda e: "close-editor" not in e, "one pane")
        def hold(reverse=False):
            self.win.x("keydown", "ctrl")
            self.win.x("key", "shift+Tab" if reverse else "Tab")
            return self.show("recent-threads")
        def release():
            self.win.x("keyup", "ctrl")
            wait_for(self.win, lambda e: "recent-threads" not in e, "released recent switcher")
        activate("extra1")
        activate("@1:active")
        activate("active")
        remote = len(self.fixture.calls("chat.get", "remote"))
        try:
            rows = hold()
            assert rows["recent-0"]["label"] == "Live conversation"
            assert rows["recent-2"]["label"] == "Another thread 1"
            self.win.x("key", "Escape")
            wait_for(self.win, lambda e: "recent-threads" not in e, "Escape cancellation")
        finally:
            release()
        assert len(self.fixture.calls("chat.get", "remote")) == remote
        try:
            hold()
        finally:
            release()
        wait_for(self.win, lambda e: len(self.fixture.calls("chat.get", "remote")) > remote, "remote restored")
        self.show("chat-input")
        try:
            hold(True)
            self.win.x("key", "Return")
            wait_for(self.win, lambda e: "recent-threads" not in e, "Enter commits a recent thread")
        finally:
            release()
        wait_for(self.win, lambda e: self.fixture.calls("chat.get")[-1]["id"] == "extra1", "backwards visit")
        self.win.key("ctrl+Tab")
        wait_for(self.win, lambda e: len(self.fixture.calls("chat.get", "remote")) > remote+1, "quick toggle")
        activate("active")
        print("PASS  recent threads, Ctrl release, reverse, tap, cancel and scoped remote selection")

    def find(self):
        self.press("rail-find")
        self.show("rail-search-input")
        self.win.x("type", "--delay", "8", "backstory")
        rows = self.show("rail-snippet-extra2")
        assert rows["rail-snippet-extra2"]["label"] == "Private backstory from a message"
        assert "rail-thread-extra1" not in rows and "rail-thread-@1:active" not in rows
        self.win.key("Return")
        self.show("chat-input")
        assert self.fixture.calls("chat.get")[-1]["id"] == "extra2"
        self.press("rail-thread-active")
        print("PASS  transcript-only match, displayed excerpt and Enter navigation")

    def hover(self):
        before = len(self.fixture.calls("chat.get", "remote"))
        count = len(self.fixture.calls("chat.context", "remote"))
        x, y, w, h = self.show("rail-thread-@1:active")["rail-thread-@1:active"]["rect"]
        self.win.x("mousemove", round(x+w*.33), round(y+h*.6))
        wait_for(self.win, lambda e: "rail-thread-preview" in e, "thread hover")
        assert len(self.fixture.calls("chat.get", "remote")) == before
        assert len(self.fixture.calls("chat.context", "remote")) == count + 1
        self.win.x("mousemove", 865, 240)
        wait_for(self.win, lambda e: "rail-thread-preview" not in e, "hover exit")
        self.win.x("keydown", "ctrl")
        try:
            wait_for(self.win, lambda e: "rail-hint-rail-thread-active" in e, "delayed jump hints")
        finally:
            self.win.x("keyup", "ctrl")
        wait_for(self.win, lambda e: not any(k.startswith("rail-hint-") for k in e), "hint dismissal")
        print("PASS  hover reads context only, stays on the right machine and modifier hints leave on key-up")

    def references(self):
        repo = dict(forge="fixture", name="org/saturn", url="https://fixture.invalid/saturn",
                    cloneUrl="", pushedAt=0, projectId="local", attention=0)
        pull = dict(kind="pr", forge="fixture", repo="org/saturn", number=22,
                    url="https://fixture.invalid/pulls/22", title="Branch PR", updatedAt=0,
                    branch="feature/fixture", draft=False, fork=False, labels=[])
        issue = dict(pull, kind="issue", url="https://fixture.invalid/issues/45", number=45)
        self.fixture.emit("forge.changed", repos=[repo], items=[pull, issue], accounts=[], loading=False)
        self.win.wait(.3)
        self.point("rail-thread-active", 3)
        assert {"Open issue #45", "Open PR #22"} <= self.options().keys()
        self.win.key("Escape")
        self.point("rail-thread-@1:active", 3)
        assert "Open PR #22" not in self.options()
        self.win.key("Escape")
        assert not self.fixture.calls("board.list")
        self.press("rail-link-0")
        self.show("tasks-project")
        wait_for(self.win, lambda e: self.fixture.calls("board.list"), "local board")
        self.press("tasks-back")
        self.point("rail-thread-active", 3)
        labels = self.options()
        assert "Open PR #29" in labels and "Open PR #22" not in labels
        self.choose("Open task 1")
        assert self.show("task-title")["task-title"]["text"] == self.fixture.board_title
        self.press("task-cancel")
        self.press("tasks-back")
        count = len(self.fixture.calls("board.list"))
        self.fixture.emit("board.changed", projectId="local", ref="local/1")
        self.win.wait(.2)
        self.point("rail-thread-active", 3)
        labels = self.options()
        assert "Open task 1" not in labels and "Open PR #22" in labels
        self.win.key("Escape")
        assert len(self.fixture.calls("board.list")) == count and not self.fixture.calls("board.list", "remote")
        print("PASS  task references, PR precedence, issue links, stale invalidation and no hidden board request")

    def selection(self):
        self.press("rail-thread-active")
        self.point("rail-thread-extra1", 1, "ctrl")
        self.show("rail-selected-more")
        self.point("rail-thread-extra2", 1, "shift")
        self.press("rail-selected-more")
        self.choose("Group threads…")
        self.show("rail-dialog-input")
        self.win.x("type", "--delay", "18", "Testing")
        self.press("rail-dialog-ok")
        key = self.folder()
        self.press(key)
        rows = wait_for(self.win, lambda e: "rail-thread-extra1" not in e and "rail-thread-extra2" not in e,
                        "both grouped threads in the collapsed folder")
        assert "rail-thread-extra3" in rows and "rail-thread-active" in rows
        self.press(key)
        self.command("extra1", "Remove from group")
        self.press("rail-undo")
        self.press(key)
        wait_for(self.win, lambda e: "rail-thread-extra1" not in e, "restored group fold")
        self.press(key)
        self.command("extra3", "Mark as unread")
        self.point("rail-thread-extra3", 3)
        self.choose("Mark as read")
        print("PASS  Ctrl + Shift selection, grouping, fold, undo and read state")

    def pin(self):
        self.command("@1:active", "Pin session")
        self.show("rail-group-status:pinned")
        self.command("extra3", "Pin session")
        self.command("extra3", "Move pin down")
        tree = elements(self.win)
        assert tree["rail-thread-@1:active"]["rect"][1] < tree["rail-thread-extra3"]["rect"][1]
        self.drag("rail-thread-extra3", "rail-thread-@1:active", .33, .17)
        wait_for(self.win, lambda e: e["rail-thread-extra3"]["rect"][1] < e["rail-thread-@1:active"]["rect"][1],
                 "dragged first pin")
        self.press("rail-undo")
        wait_for(self.win, lambda e: e["rail-thread-@1:active"]["rect"][1] < e["rail-thread-extra3"]["rect"][1],
                 "undo pin drag")
        self.point("rail-thread-active", 3)
        assert "Pin session" in self.options()
        self.win.key("Escape")
        self.win.key("ctrl+1")
        self.show("chat-input")
        assert self.fixture.calls("chat.get", "remote")[-1]["id"] == "active"
        self.press("rail-thread-active")
        print("PASS  ordered pins and Ctrl+1 keep identical IDs on different machines separate")

    def sleep(self):
        self.command("extra3", "Snooze…")
        self.win.x("type", "--delay", "4", "2000-01-01 09:00")
        self.press("rail-dialog-ok")
        self.show("rail-dialog-input")
        self.press("rail-wake-0")
        self.show("rail-group-status:snoozed")
        self.fixture.emit("chat.status", sessionId="extra3", busy=True, approvals=[{"id": "safe"}])
        wait_for(self.win, lambda e: "rail-group-status:snoozed" not in e, "wake on approval")
        self.point("rail-thread-extra3", 3)
        assert "Snooze…" not in self.options()
        self.win.key("Escape")
        self.fixture.emit("chat.status", sessionId="extra3", busy=False, approvals=[])
        self.win.wait(.14)
        self.command("extra3", "Snooze…")
        self.press("rail-wake-0")
        self.show("rail-group-status:snoozed")
        self.win.wait(.42)
        print("PASS  invalid local time, scheduled wake, incoming approval and protected snooze")

    def links(self):
        before = len(self.fixture.calls("chat.get", "remote"))
        self.drag("rail-thread-@1:active", "chat-input")
        wait_for(self.win, lambda e: e["chat-input"].get("text", "").startswith("saturn://thread/"),
                 "drag a remote thread into the composer")
        assert len(self.fixture.calls("chat.get", "remote")) == before and not self.fixture.calls("chat.send")
        self.press("chat-input")
        self.win.key("ctrl+a")
        self.win.key("BackSpace")
        self.command("@1:active", "Copy thread")
        self.press("chat-input")
        self.win.x("type", "--delay", "12", "Compare ")
        self.win.key("ctrl+v")
        draft = self.show("chat-input")["chat-input"].get("text", "")
        assert draft.startswith("Compare saturn://thread/"), draft
        before = len(self.fixture.calls("chat.get", "remote"))
        self.press("chat-send")
        self.show("thread-link-review")
        assert not self.fixture.calls("chat.send")
        self.press("thread-link-cancel")
        assert len(self.fixture.calls("chat.get", "remote")) == before
        assert self.show("chat-input")["chat-input"]["text"] == draft
        self.press("chat-send")
        self.press("thread-link-include")
        wait_for(self.win, lambda e: self.fixture.calls("chat.send") and "thread-link-review" not in e, "one linked message")
        [sent] = self.fixture.calls("chat.send")
        assert sent["id"] == "active" and sent["text"].startswith(draft)
        assert "> Assistant: Remote transcript" in sent["text"] and "> User: Prior message" in sent["text"]
        assert "Internal note" not in sent["text"] and "Unrelated excerpt" not in sent["text"]
        assert not self.fixture.calls("chat.send", "remote")
        assert len(self.fixture.calls("chat.get", "remote")) == before + 1
        self.win.key("ctrl+shift+n")
        self.show("dialog-input")
        self.win.x("type", "--delay", "12", "Context saturn://thread/extra1")
        self.press("dialog-accept")
        self.show("thread-link-review")
        self.press("thread-link-cancel")
        self.press("dialog-cancel")
        assert not self.fixture.calls("compose.start")
        self.show("rail-draft-open-0")
        self.press("chat-input")
        self.win.x("type", "--delay", "7", "Only on the original connection")
        self.win.wait(.45)
        print("PASS  copied remote link, protected context, cancellation and scoped single send")

    def history(self):
        self.win.key("ctrl+shift+s")
        self.show("history-query")
        self.show("history-open-0")
        self.win.x("type", "--delay", "8", "needle")
        self.show("history-continue-0")
        self.win.key("Return")
        self.show("page-threads")
        assert not self.fixture.calls("sessions.archive", "remote")
        self.press("history-filter-4")
        self.show("history-continue-0")
        assert self.fixture.calls("sessions.search", "remote")[-1]["settledOnly"] is True
        self.press("history-project")
        self.press("history-project-@1:local")
        self.show("history-continue-0")
        assert self.fixture.calls("sessions.search", "remote")[-1]["projectId"] == "local"
        self.press("history-continue-0")
        self.show("dialog-summary")
        assert self.fixture.calls("projects.branches", "remote")[-1]["id"] == "local"
        self.press("dialog-terminal")
        self.show("dialog-copy-preview")
        [attachment] = self.fixture.calls("compose.preview", "remote")[-1]["attachments"]
        assert attachment["value"] == "summaries/release.md"
        self.press("dialog-summary-remove")
        self.show("dialog-copy-preview")
        assert self.fixture.calls("compose.preview", "remote")[-1]["attachments"] == []
        self.press("dialog-cancel")
        assert not self.fixture.calls("compose.start", "remote")
        self.press("history-open-0")
        self.show("chat-input")
        assert self.fixture.calls("chat.get", "remote")[-1]["id"] == "settled"
        assert not self.fixture.calls("sessions.archive")
        assert len(self.fixture.calls("sessions.archive", "remote")) == 1
        print("PASS  thread history, ranked snippets, project and settled filters, summary draft and explicit remote restoration")

    def drafts(self):
        self.press("rail-thread-active")
        assert self.show("chat-input")["chat-input"]["text"] == "Only on the original connection"
        self.press("rail-thread-@1:active")
        assert not self.show("chat-input")["chat-input"].get("text", "")
        self.press("rail-thread-active")
        self.press("rail-drafts-toggle")
        assert "rail-draft-open-0" not in elements(self.win)
        self.press("rail-drafts-toggle")
        self.press("rail-draft-discard-0")
        self.press("rail-undo")
        self.win.key("ctrl+1")
        assert self.show("dialog-input")["dialog-input"]["text"] == "Context saturn://thread/extra1"
        self.press("dialog-cancel")
        self.press("rail-draft-discard-0")
        wait_for(self.win, lambda e: "rail-drafts" not in e, "discarded draft")
        assert len(self.fixture.calls("chat.send")) == 1 and not self.fixture.calls("compose.start")
        print("PASS  draft recovery, per-machine identity, collapse, discard and undo without replay")

    def restored(self):
        self.show("rail-group-status:pinned")
        self.show("rail-group-status:snoozed")
        self.folder()
        self.command("extra3", "Wake now")
        self.command("@1:active", "Unpin session")
        self.command("extra3", "Unpin session")
        rows = elements(self.win)
        assert "rail-group-status:pinned" not in rows and "rail-group-status:snoozed" not in rows
        print("PASS  restored profile, explicit wake and unpin")


def run(binary, home):
    fixture = Threads()
    with serve(fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake, close_timeout=1) as server:
        url = f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        fixture.remotes = [dict(name="Mars", url=url + "/remote", token="fixture-only")]
        (home / "config").mkdir()
        (home / "config/config.toml").write_text(
            f'[machines.Mars]\nurl = "{url}/remote"\ntoken = "fixture-only"\n')
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()

        def window(name):
            root = home / name
            root.mkdir(exist_ok=True)
            (root / "rune.sock").unlink(missing_ok=True)
            flags = ["--live", "--profile", "standard", "--window-id", name,
                     "--inspect-socket", root / "rune.sock"]
            return Window(binary, root, flags, 1780, 1230,
                          dict(SATURN_HOME=str(home), SATURN_URL=url, SATURN_TOKEN="fixture-only"))

        try:
            with window("primary") as win:
                r = Rail(win, fixture)
                r.hover()
                r.recent()
                r.find()
                r.references()
                r.selection()
                r.pin()
                r.sleep()
                r.links()
                r.rows()
            files = list((home / "state/rune/workspaces").glob("*-primary.rail.json"))
            assert len(files) == 1
            prefs = json.loads(files[0].read_text())
            assert len(prefs["pinned"]) == 2 and len(prefs["snoozed"]) == 1
            assert len(prefs["groups"]) == 2
            assert prefs["layout"]["middle"] == ["title:wrap"] and prefs["layout"]["bottom"] == ["branch:wide"]
            assert files[0].stat().st_mode & 0o077 == 0
            assert all(text not in files[0].read_text() for text in
                       ("fixture-only", "Local transcript", "Remote transcript", "Another thread"))
            drafts = files[0].with_name(files[0].name.replace(".rail.", ".drafts."))
            assert drafts.stat().st_mode & 0o077 == 0
            assert len(json.loads(drafts.read_text())["entries"]) == 2
            assert all(text not in drafts.read_text() for text in
                       ("fixture-only", "Remote transcript", "Internal note", "Local transcript", "Unrelated excerpt"))
            with window("independent") as win:
                Rail(win, fixture)
                assert "rail-group-status:pinned" not in elements(win) and "rail-drafts" not in elements(win)
            with window("primary") as win:
                rail = Rail(win, fixture)
                rail.rows(restored=True)
                rail.restored()
                rail.drafts()
                rail.history()
            assert len(fixture.calls("chat.send")) == 1 and not fixture.calls("sessions.kill")
            assert not fixture.errors, fixture.errors
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-rail-") as directory:
        run(args.binary, Path(directory))
