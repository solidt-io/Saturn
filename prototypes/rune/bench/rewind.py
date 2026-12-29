#!/usr/bin/env python3
"""Native chat, a real private Git project and a fake offline agent."""
import argparse
import struct
import tempfile
import zlib
from pathlib import Path

from websockets.sync.client import connect

from daemon import call, eventually, local_daemon
from plans import setup, window
from workspace import OUT, ROOT, elements, wait_for


def pattern():
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    pixels = b"".join(b"\0" + b"".join(bytes((50 + x, 39 + y, 134)) for x in range(160)) for y in range(80))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 160, 80, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))


def exercise(home, args):
    _, repo = setup(home)
    path = repo / "turn-example.txt"
    original = path.read_text()
    prompt = "PLEASE IMPLEMENT THIS PLAN:\n# Release checklist"
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Rewind test")
            assert call(ws, "hello")["capabilities"]["chat.rewindBranch"] == 1
            row = call(ws, "compose.start", agent="fake", projectId=project["id"], worktree=False,
                       model="small", access="auto", view="chat", prompt=prompt)
            sid = row["id"]
            turns = eventually(lambda: call(ws, "chat.turns", id=sid), "record the agent's turn")
            assert len(turns) == 1 and turns[0]["changes"]["total"] == 1, turns
            changed = path.read_text()
            assert changed == original + "release ready\n"
            item = turns[0]["id"]
            user = next(i["id"] for i in call(ws, "chat.get", id=sid)["items"] if i["kind"] == "user")
            restore = f"restore-{item}-{path.name}"
            for params in (dict(messages=[item], branchBefore="missing"), dict(messages=["unseen"], branchBefore=user)):
                try:
                    call(ws, "chat.rewindFiles", id=sid, **params)
                    raise AssertionError("an invalid checkpoint was accepted")
                except RuntimeError as err:
                    assert "selected turns changed" in str(err)
            assert path.read_text() == changed

            def branches():
                return [s for s in call(ws, "sessions.list") if s["id"] != sid and s["view"] == "chat"]

            with window(args, home, env) as ui:
                win = ui.win

                def shot(name):
                    if not args.no_snapshots:
                        win.snap(args.out / f"rewind-{name}.png")

                def action(name, message):
                    key = f"chat-{name}-{message}"
                    x, y, w, h = ui.show(key)["rect"]
                    win.x("mousemove", round(x + w + 160), round(y + h / 2))
                    win.wait(.2)
                    win.x("mousemove", round(x + w / 2), round(y + h / 2))
                    win.wait(.2)
                    shot("hover")
                    ui.press(key)

                ui.show("rail-thread-" + sid)
                ui.press("chat-changes-" + item)
                ui.press(f"chat-file-{item}-{path.name}")
                assert ui.show(restore)["label"] == "Undo change"
                shot("patch")
                ui.press(restore)
                ui.press("checkpoint-cancel")
                assert changed == path.read_text()
                ui.press(restore)
                path.write_text("Newer edits\n")
                ui.press("checkpoint-confirm")
                assert "newer edits" in ui.show("diagnostic")["label"]
                assert path.read_text() == "Newer edits\n"
                ui.press("diagnostic")
                path.write_text(changed)
                ui.press(restore)
                ui.press("checkpoint-confirm")
                eventually(lambda: path.read_text() == original, "undo one file")
                assert ui.show(restore)["label"] == "Redo change"
                ui.press(restore)
                ui.press("checkpoint-confirm")
                eventually(lambda: path.read_text() == changed, "redo one file")
                print("Verified cancellation, rejection of a stale file, single-file undo and redo.")

                ui.press("chat-changes-" + item)
                action("Rewind to prompt", user)
                ui.press("checkpoint-files")
                shot("review")
                ui.press("checkpoint-cancel")
                assert not branches() and path.read_text() == changed
                action("Rewind to prompt", user)
                ui.press("checkpoint-files")
                ui.press("checkpoint-confirm")
                result = eventually(branches, "a new conversation at the previous prompt")
                assert len(result) == 1 and path.read_text() == original
                wait_for(win, lambda e: e.get("chat-input", {}).get("text") == prompt, "the editable draft")
                assert call(ws, "chat.get", id=result[0]["id"])["items"] == []
                assert len(call(ws, "chat.get", id=sid)["items"]) >= 2
                shot("branch")
                print("Rewind kept the source conversation, restored the workspace and left the new draft unsent.")

                (repo / "shot.png").write_bytes(pattern())
                ui.text("chat-input", "picture please")
                win.key("Return")
                wait_for(win, lambda e: any(k.startswith("chat-Quote reply-") for k in e), "assistant reply")
                key = next(k for k in wait_for(win, lambda e: any(k.startswith("chat-picture-") for k in e),
                                               "Markdown image") if k.startswith("chat-picture-"))
                wait_for(win, lambda e: "Open image" in e.get(key, {}).get("label", ""), "loaded image")
                ui.press(key)
                ui.show("chat-lightbox")
                shot("picture")
                win.key("Escape")
                assert "chat-lightbox" not in elements(win)
                print("Verified the branch can continue, load a local Markdown image, zoom and close it.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true")
    options = parser.parse_args()
    options.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-rewind-") as root:
        exercise(Path(root), options)
