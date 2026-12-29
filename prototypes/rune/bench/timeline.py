#!/usr/bin/env python3
"""Exercise a long real transcript through a clean native desktop restart."""

import argparse
import json
import tempfile
from pathlib import Path

from daemon import call, eventually, local_daemon
from markdown import setup
from native import Window
from plans import Controls
from websockets.sync.client import connect
from workspace import OUT, ROOT, elements, wait_for


def exercise(home, args):
    repo = setup(home)
    (repo / "CHANGELOG.md").write_text("Release notes\nAnother entry\n")
    layout = home / "ui.rn"
    layout.write_text((ROOT / "ui.rn").read_text())
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = {"SATURN_URL": url, "SATURN_TOKEN": token}
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Timeline")

            def send(prompt, answer):
                sid = call(
                    ws,
                    "compose.start",
                    agent="fake",
                    projectId=project["id"],
                    worktree=False,
                    model="small",
                    access="auto",
                    view="chat",
                    prompt=prompt,
                )["id"]

                def replied():
                    chat = call(ws, "chat.get", id=sid)
                    if (
                        not chat["busy"]
                        and chat["items"]
                        and chat["items"][-1].get("text") == answer
                    ):
                        return chat["items"]

                return sid, eventually(replied, "complete " + prompt)

            def window():
                sock = home / "rune.sock"
                sock.unlink(missing_ok=True)
                return Window(
                    args.binary,
                    home,
                    ["--live", "--ui", layout, "--window-id", "reading", "--inspect-socket", sock],
                    1530,
                    960,
                    env,
                )

            def snap(win, filename):
                if not args.no_snapshots:
                    win.snap(OUT / f"timeline-{filename}.png")

            def visit(win, sid):
                ui = Controls(win)
                ui.press(f"rail-thread-{sid}")
                ui.show("chat-input")
                ui.show("chat-log")
                return ui

            def at_top(win, key):
                def near_top(tree):
                    if key not in tree or "chat-log" not in tree:
                        return False
                    y = tree[key]["rect"][1] - tree["chat-log"]["rect"][1]
                    return 0 <= y < 100

                return wait_for(win, near_top, "visible older result at top " + key)

            sid, items = send("Scroll history fixture", "Reached the end of history.")
            assert len(items) >= 242, len(items)
            old_id = next(item["id"] for item in items if item.get("text") == "History row #45.")
            old, latest = f"chat-message-{old_id}", f"chat-message-{items[-1]['id']}"
            other, work = send("Review the release notes", "The release notes are up to date.")
            with window() as win:
                ui = visit(win, sid)
                ui.show(latest)
                assert old not in elements(win)
                ui.press("chat-input")
                win.key("ctrl+f")
                ui.text("chat-find", "History row #45.")
                at_top(win, old)
                snap(win, "older")
                win.key("Escape")
                ui.show("chat-latest")
                at_top(win, old)
                win.wait(0.65)
                path = next((home / "state/rune/workspaces").glob("*.positions.json"))
                raw = path.read_text()
                positions = json.loads(raw)["entries"]
                assert positions and next(iter(positions.values()))[1]["anchor"], raw
                for private in [sid, old_id, token, "History row", str(home)]:
                    assert private not in raw
                print("Verified 240 virtual replies, search reveal, Escape and private anchors.")

            with window() as win:
                ui = visit(win, sid)
                at_top(win, old)
                ui.press("chat-latest")
                ui.show(latest)
                wait_for(win, lambda e: "chat-latest" not in e and old not in e, "return to end")
                win.wait(0.6)
                assert not json.loads(path.read_text())["entries"]
                print("Verified old position across a native restart and explicit return to latest.")

            with window() as win:
                ui = visit(win, sid)
                ui.show(latest)
                assert old not in elements(win)
                print("Verified latest after a second restart with the stored anchor cleared.")
                ui = visit(win, other)

                def text(value):
                    return any(
                        n.get("text") == value for n in win.inspect()["tree"]["elements"]
                    )

                turn = "chat-turn-" + work[0]["id"]
                progress = "chat-message-" + work[1]["id"]
                tool = next(item for item in work if item["kind"] == "tool")["id"]
                ui.show(turn)
                assert progress not in elements(win)
                ui.press(turn)
                ui.show(progress)
                ui.press("chat-tool-" + tool)
                key = "chat-read-" + tool + "-"
                assert ui.show(key + "1")["label"] == "Open line 1"
                assert ui.show(key + "2")["label"] == "Open line 2"
                ui.press("chat-read-copy-" + tool)
                ui.press("chat-input")
                win.key("ctrl+v")
                assert ui.show("chat-input")["text"] == "Release notes\nAnother entry"
                win.key("ctrl+a", "BackSpace")
                ui.press("chat-read-raw-" + tool)
                ui.show("chat-output-copy-" + tool)
                snap(win, "tool")
                ui.press(key + "2")
                eventually(lambda: text("CHANGELOG.md · 2:1"), "Open line 2 in editor")
                ui.press(turn)
                assert progress not in elements(win)
                ui.press("chat-input")
                win.key("ctrl+f")
                ui.text("chat-find", "changelog")
                ui.show(progress)
                win.key("Escape")
                assert progress not in elements(win)
                print("Verified folded progress, line-number navigation, copy, raw data and Find.")

                ui.text("chat-input", "do the steps")
                win.key("Return")

                def calls():
                    items = call(ws, "chat.get", id=other)["items"]
                    batch = [item for item in items if item.get("name") == "Bash"]
                    return batch if len(batch) == 3 else None

                batch = eventually(calls, "three simulated commands")
                group = "chat-group-" + batch[0]["id"]
                assert ui.show(group)["label"] == "Working…"
                assert text("sleep 1")
                assert "chat-working" not in elements(win)
                ui.press(group)
                for item in batch:
                    ui.show("chat-tool-" + item["id"])
                eventually(lambda: text("all steps done"), "completion")
                assert ui.show(group)["label"].startswith("Worked for ")
                assert text("3 steps") and text("1 failed")
                ui.press("chat-tool-" + batch[1]["id"])
                eventually(lambda: text("output of cat missing"), "complete failed output")
                snap(win, "steps")
                ui.press(group)
                assert all("chat-tool-" + item["id"] not in elements(win) for item in batch)
                print("Verified live batch key, latest action, duration, count and failed output.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--no-snapshots", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="saturn-timeline-") as temp:
        exercise(Path(temp), args)
