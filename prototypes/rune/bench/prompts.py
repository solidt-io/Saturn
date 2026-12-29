#!/usr/bin/env python3
"""Exercise prompts on the native Rune desktop with an isolated real daemon.

Requires the same dependencies as bench/images.py. All bytes, credentials and
CLI transcripts stay under a temporary SATURN_HOME and Xauthority cookie.
"""
import base64
from argparse import ArgumentParser
from pathlib import Path
import tempfile
import threading

from websockets.sync.client import connect
from websockets.sync.server import serve

from live import Fixture, session

from daemon import call, eventually, local_daemon
from images import image_bytes, paste, window
from plans import setup
from workspace import OUT, ROOT, elements, wait_for


def changed(win, key, value):
    return wait_for(win, lambda e: key in e and e[key].get("text", "") == value
                    and "prompt-stash" not in e, f"{key} to be {value!r} with the stash closed")


def save(ui, key):
    ui.press(key + "-stash")
    ui.press("stash-save")
    changed(ui.win, key + "-input", "")


def workflow(args, home):
    plain, repo = setup(home)
    (plain / "design").mkdir()
    (plain / "design" / "alpha.txt").write_text("Alpha")
    (plain / "design" / "beta.txt").write_text("Beta")
    (plain / "product launch.md").write_text("Notes")
    source = image_bytes()
    attachment = plain / "meeting notes.txt"
    data = b"# Notes\n" + b"ab12" * 550_000
    attachment.write_bytes(data)
    prompt = "Check the change before publishing"
    scratch = "Keep this next question"
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}") as ws:
            wiki = home / "wiki"
            call(ws, "wiki.setup", path=str(wiki), syncAt=None)
            skill = wiki / "skills" / "release-check" / "SKILL.md"
            skill.parent.mkdir(parents=True, exist_ok=True)
            skill.write_text("Review the release notes")
            assert any(row["name"] == "release-check" for row in call(ws, "wiki.guide")["skills"])
            first, second = [call(ws, "projects.add", paths=[str(folder)], name=folder.name)["id"]
                             for folder in (plain, repo)]
            with window(args, home, env) as ui:
                win = ui.win
                ui.compose(first)
                ui.text("dialog-input", "@des")
                assert "design" in ui.show("prompt-option-0")["label"]
                win.key("Tab")
                changed(win, "dialog-input", "@design/")
                ui.show("prompt-option-1")
                win.key("Up", "Return")
                changed(win, "dialog-input", "@design/beta.txt ")
                ui.text("dialog-input", "Read @prod")
                ui.press("prompt-option-0")
                changed(win, "dialog-input", 'Read @"product launch.md" ')
                ui.text("dialog-input", "$relea")
                ui.show("prompt-option-0")
                win.key("Escape")
                wait_for(win, lambda e: "prompt-options" not in e and "dialog-input" in e, "Escape closed just the menu")
                ui.text("dialog-input", "/plan")
                ui.show("prompt-option-0")
                win.key("Return")
                changed(win, "dialog-input", "")
                assert ui.show("dialog-accept")["label"] == "Create plan"
                ui.press("dialog-chat")
                assert not call(ws, "sessions.list")
                print("Verified folder completion, arrow wrap, quoted filenames, dismissal and local slash commands.")
                ui.text("dialog-input", "Meeting notes")
                win.key("ctrl+a")
                ui.press("dialog-format")
                ui.press("format-heading")
                ui.press("dialog-format")
                changed(win, "dialog-input", "## Meeting notes")
                win.key("ctrl+z")
                changed(win, "dialog-input", "Meeting notes")
                ui.text("dialog-input", prompt)
                paste(win, "image/png", source)
                ui.show("dialog-preview-0")
                ui.press("dialog-input")
                paste(win, "text/uri-list", (attachment.as_uri() + "\r\n").encode())
                ui.show("dialog-remove-1")
                save(ui, "dialog")
                assert not call(ws, "sessions.list")
                assert "dialog-remove-0" not in elements(win)
                ui.press("dialog-cancel")
                assert not (home / "agent-argv").exists()
                attachment.unlink()
            print("Stashed a clipboard image, file and new-thread prompt without launching an agent.")
            with window(args, home, env) as ui:
                win = ui.win
                ui.compose(second)
                ui.press("choose-worktree")
                ui.text("dialog-input", "Initial")
                ui.press("dialog-accept")
                sid = eventually(lambda: next((s["id"] for s in call(ws, "sessions.list")
                                              if s["projectId"] == second), None), "thread started")

                def turns():
                    result = call(ws, "chat.get", id=sid)
                    if result.get("busy"):
                        return []
                    return [i for i in result["items"] if i["kind"] == "user"]

                eventually(lambda: len(turns()) == 1, "initial chat prompt")
                ui.text("chat-input", "$rel")
                assert "release-check" in ui.show("prompt-option-0")["label"]
                win.key("Return")
                changed(win, "chat-input", "$release-check ")
                assert len(turns()) == 1
                ui.text("chat-input", "@turn")
                assert "turn-example.txt" in ui.show("prompt-option-0")["label"]
                win.key("Tab")
                changed(win, "chat-input", "@turn-example.txt ")
                ui.text("chat-input", "/")
                ui.show("prompt-option-2")
                if not args.no_snapshots:
                    win.snap(args.out / "prompts-commands.png")
                win.x("type", "--delay", "8", "model")
                wait_for(win, lambda e: "/model" in e.get("prompt-option-0", {}).get("label", ""), "model command")
                win.key("Return")
                ui.show("chat-model-id")
                win.key("Escape")
                wait_for(win, lambda e: "chat-popup" not in e, "model picker closed")
                ui.press("chat-input")
                changed(win, "chat-input", "")
                assert len(turns()) == 1
                print("Verified the installed skill, owning session paths and /model without sending a message.")
                ui.text("chat-input", " Review   changes ")
                ui.press("chat-format")
                win.key("ctrl+a")
                ui.press("format-bold")
                ui.press("chat-format")
                changed(win, "chat-input", " **Review   changes** ")
                ui.press("chat-format")
                ui.press("format-undo")
                ui.press("chat-format")
                changed(win, "chat-input", " Review   changes ")
                ui.text("chat-input", "Send checklist")
                ui.press("chat-format")
                win.key("ctrl+a")
                ui.press("format-task")
                ui.press("format-check")
                win.key("ctrl+End", "Return")
                win.x("type", "--delay", "8", "Run tests")
                wait_for(win, lambda e: "Run tests" in e.get("chat-input", {}).get("text", ""), "formatted checklist")
                if not args.no_snapshots:
                    win.snap(args.out / "prompts-rich.png")
                ui.press("chat-format")
                changed(win, "chat-input", "- [x] Send checklist\n- [ ] Run tests")
                ui.text("chat-input", "let value = 5;")
                ui.press("chat-format")
                ui.press("format-code")
                ui.press("format-language")
                ui.press("format-lang-rust")
                ui.press("chat-format")
                changed(win, "chat-input", chr(96) * 3 + "rust\nlet value = 5;\n" + chr(96) * 3)
                assert len(turns()) == 1
                print("Verified editable rich text, exact Markdown, undo, checkboxes, Enter and code language.")
                ui.text("chat-input", scratch)
                ui.press("chat-stash")
                row = ui.show("stash-open-0")
                assert prompt in row["label"] and attachment.name in row["label"], row
                ui.text("stash-search", "nonexistent")
                wait_for(win, lambda e: "stash-open-0" not in e, "empty search result")
                ui.text("stash-search", "NOTES")
                ui.show("stash-open-0")
                if not args.no_snapshots:
                    win.snap(args.out / "prompts-stash.png")
                ui.press("stash-open-0")
                changed(win, "chat-input", prompt)
                ui.show("chat-preview-0")
                assert attachment.name in ui.show("chat-remove-1")["label"]
                ui.press("chat-annotate-0")
                ui.show("image-canvas")
                ui.press("image-cancel")
                assert len(turns()) == 1
                ui.press("chat-send")
                rows = eventually(lambda: rows if len(rows := turns()) == 2 else None, "one explicit send")
                assert prompt in rows[1]["text"]
                image = call(ws, "images.get", id=rows[1]["images"][0])
                assert base64.b64decode(image["data"]) == source
                assert any(f.read_bytes() == data for f in (home / "state").rglob("*")
                           if f.is_file() and f.stat().st_size == len(data)), "document bytes not uploaded"
                assert not attachment.exists()
                print("Restored across launches and projects, preserved the active draft and sent both original files once.")
                ui.press("chat-stash")
                assert scratch in ui.show("stash-open-0")["label"]
                ui.press("stash-close")
                ui.compose(first)
                ui.text("dialog-input", "@thread:")
                ui.show("prompt-option-0")
                win.key("Tab")
                changed(win, "dialog-input", "saturn://thread/" + sid + " ")
                ui.text("dialog-input", "")
                ui.press("dialog-stash")
                ui.press("stash-open-0")
                changed(win, "dialog-input", scratch)
                save(ui, "dialog")
                ui.press("dialog-stash")
                ui.press("stash-delete-0")
                ui.press("stash-keep")
                ui.press("stash-delete-0")
                ui.press("stash-confirm")
                wait_for(win, lambda e: e.get("stash-count", {}).get("text") == "0 / 100", "verified delete")
                assert not list((home / "state/rune/prompt-stash").glob("*/*prompt-*"))
                win.key("Escape")
                changed(win, "dialog-input", "")
                ui.press("dialog-cancel")
                assert len(turns()) == 2
                print("Restored to a new thread, canceled deletion, then deleted the prompt and its local bytes.")

                # Verify /clear cancels cleanly, then starts a fresh chat in the same workspace.
                original = next(s for s in call(ws, "sessions.list") if s["id"] == sid)
                for cancel in (True, False):
                    ui.text("chat-input", "/clear")
                    assert "Start fresh" in ui.show("prompt-option-0")["label"]
                    ui.press("prompt-option-0")
                    ui.show("chat-fresh")
                    if cancel:
                        ui.press("chat-fresh-cancel")
                        wait_for(win, lambda e: "chat-fresh" not in e, "fresh banner closed")
                ui.text("chat-input", "fresh session example")
                win.key("Return")
                created = eventually(
                    lambda: next((s for s in call(ws, "sessions.list")
                                  if s["id"] != sid and s["title"] == "fresh session example"), None),
                    "fresh session created",
                )
                assert created["cwd"] == original["cwd"], (created, original)

                def fresh_turns():
                    state = call(ws, "chat.get", id=created["id"])
                    if state.get("busy"):
                        return []
                    return [i for i in state["items"] if i["kind"] == "user"]

                eventually(lambda: len(fresh_turns()) == 1, "fresh reply")
                fresh_state = call(ws, "chat.get", id=created["id"])
                assert [i["text"] for i in fresh_state["items"] if i["kind"] == "user"] == ["fresh session example"]
                assert any(i["kind"] == "assistant" and "echo: fresh session example" in i["text"]
                           for i in fresh_state["items"]), fresh_state
                assert len(turns()) == 2
                print("Verified /clear cancellation, fresh session in the same workspace and preserved original history.")

                # Verify side-chat handoff preserves the main draft and appends only selected messages.
                ui.text("chat-input", "Preserve my draft.")
                ui.press("add-pane")
                ui.press("menu-side_chat")
                ui.text("dialog-input", "Choose the blue theme")
                ui.press("dialog-accept")
                side = eventually(
                    lambda: next((s for s in call(ws, "sessions.list")
                                  if s["id"] not in (sid, created["id"])
                                  and s["title"].startswith("Choose the blue theme")), None),
                    "side chat started",
                )
                eventually(
                    lambda: not (st := call(ws, "chat.get", id=side["id"])).get("busy")
                    and any(i["kind"] == "assistant" and "echo: Choose the blue theme" in i["text"]
                            for i in st["items"]),
                    "side chat reply",
                )
                ui.press("chat-handoff")
                ui.show("handoff-review")
                ui.press("handoff-cancel")
                wait_for(win, lambda e: "handoff-review" not in e, "handoff canceled")
                ui.text("chat-input", "/handoff Implement the chosen theme")
                ui.press("chat-send")
                ui.show("handoff-review")
                ui.press("handoff-item-0")
                ui.press("handoff-accept")
                wait_for(win, lambda e: "handoff-review" not in e, "handoff accepted")
                found = wait_for(
                    win,
                    lambda e: "Implement the chosen theme" in e.get("chat-input", {}).get("text", ""),
                    "main draft updated with handoff",
                )
                draft = found["chat-input"]["text"]
                assert draft.startswith("Preserve my draft."), draft
                assert "Assistant: echo: Choose the blue theme" in draft, draft
                assert "User: Choose the blue theme" not in draft, draft
                assert len(fresh_turns()) == 1
                ui.press("chat-send")
                rows = eventually(lambda: r if len(r := fresh_turns()) == 2 else None, "main chat sent handoff")
                sent = rows[1]["text"]
                assert sent.startswith("Preserve my draft."), sent
                assert "Implement the chosen theme" in sent, sent
                assert "> Assistant: echo: Choose the blue theme" in sent, sent
                assert "User: Choose the blue theme" not in sent, sent
                print("Verified side-chat handoff button, /handoff review, partial selection and preserved main draft.")


class Choice(Fixture):
    def __init__(self):
        super().__init__()
        self.pending = threading.Event()
        self.confirm = threading.Event()
        self.row = session("active", "Live conversation")

    def reply(self, machine, method, args):
        if method == "hello":
            return dict(machine="Local", rune=1, capabilities={"chat.expectedTarget": 1})
        if method == "agents.list":
            return [dict(name="codex", run="unused", installed=True, chat="codex",
                         models=["gpt-6.3-astra", "gpt-6.2-sol"])]
        if method == "projects.branches":
            return dict(branches=["main"], current="main", default="main")
        if method == "sessions.list":
            return [self.row]
        if method == "chat.switch":
            self.pending.set()
            assert self.confirm.wait(15), "Rune did not present a cancellable held send"
            self.row = dict(self.row, agent=args["agent"], model=args["model"])
            if args["model"] == "disconnected":
                self.offline.set()
                self.socket.close(1011, "Connection lost during switch")
            return self.row
        return super().reply(machine, method, args)


def choices(args, home):
    fixture = Choice()
    with serve(fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake,
               close_timeout=1, max_size=8 << 20) as server:
        env = dict(SATURN_URL=f"ws://127.0.0.1:{server.socket.getsockname()[1]}", SATURN_TOKEN="fixture-only")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with window(args, home, env) as ui:
                win = ui.win
                ui.press("rail-compose-local")
                ui.press("choose-model")
                ui.press("choose-model-0")
                ui.press("choose-effort-persistent")
                ui.press("choose-model")
                ui.press("choose-model-1")
                ui.show("choose-effort-ultra")
                assert "choose-effort-persistent" not in elements(win)
                ui.press("dialog-cancel")
                assert not fixture.calls("compose.start")
                print("Verified Persistent for Astra and its removal for Sol.")
                for model in ["edited", "canceled", "confirmed", "disconnected"]:
                    draft = "Test " + model
                    fixture.confirm.clear()
                    fixture.pending.clear()
                    ui.text("chat-input", draft)
                    ui.press("chat-model")
                    ui.text("chat-model-id", model)
                    ui.press("chat-menu-model")
                    assert fixture.pending.wait(5)
                    win.key("Return")
                    ui.show("cancel-held-send")
                    if model == "edited":
                        ui.text("chat-input", draft + " again")
                    elif model == "canceled":
                        ui.press("cancel-held-send")
                    elif model == "confirmed":
                        win.key("Return")
                        if not args.no_snapshots:
                            win.snap(args.out / "prompts-confirm.png")
                    assert len(fixture.calls("chat.send")) == int(model == "disconnected")
                    fixture.confirm.set()
                    wait_for(win, lambda e: "chat-wait-choice" not in e, "choice finished")
                    if model == "confirmed":
                        delivered = eventually(lambda: fixture.calls("chat.send"), "confirmed send")
                        assert len(delivered) == 1 and delivered[0]["text"] == draft, delivered
                        expected = delivered[0]["expectedTarget"]
                        assert expected["model"] == model and expected["access"] == "ask", expected
                        changed(win, "chat-input", "")
                        fixture.emit("chat.status", sessionId="active", busy=False, approvals=[])
                    else:
                        changed(win, "chat-input", draft + (" again" if model == "edited" else ""))
                ui.press("chat-send")
                changed(win, "chat-input", draft)
                count = len(fixture.calls("chat.get"))
                fixture.offline.clear()
                eventually(lambda: len(fixture.calls("chat.get")) > count, "reconnect")
                changed(win, "chat-input", draft)
                assert [r["text"] for r in fixture.calls("chat.send")] == ["Test confirmed"]
                assert not fixture.errors, fixture.errors
                print("Verified late replies, editing, canceled and disconnected switches and one confirmed delivery.")
        finally:
            fixture.confirm.set()
            server.shutdown()
            thread.join(timeout=3)


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true")
    args = parser.parse_args()
    if not args.no_snapshots:
        args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-images-choices-") as directory:
        choices(args, Path(directory))
    with tempfile.TemporaryDirectory(prefix="saturn-images-prompts-") as directory:
        workflow(args, Path(directory))


if __name__ == "__main__":
    main()
