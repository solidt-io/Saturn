#!/usr/bin/env python3
"""Paste, edit, send and retrieve images on an isolated X display.

Requires python-xlib and Pillow in addition to bench/plans.py prerequisites.
The clipboard owner is a sub-process restricted to Window's private Xauthority.
"""
import argparse
import base64
import contextlib
import io
import os
from pathlib import Path
import selectors
import socket
import subprocess
import sys
import tempfile
import threading

from PIL import Image, ImageDraw
from websockets.sync.client import connect
from websockets.sync.server import serve

from daemon import call, eventually, local_daemon
from live import Fixture
from native import Window
from plans import Controls, setup
from workspace import OUT, ROOT, elements, wait_for


def clipboard_owner(mime):
    from Xlib import X, Xatom, display, protocol

    home = Path(os.environ["HOME"])
    assert home.name.startswith("saturn-images-")
    assert Path(os.environ["XAUTHORITY"]) == home / "Xauthority"
    assert os.environ["SATURN_RUNE_DIR"] == str(home)
    assert os.environ["DISPLAY"].startswith(":") and os.environ["DISPLAY"][1:].isdigit()
    data = sys.stdin.buffer.read()
    # python-xlib 0.33 only accepts a host-specific entry. Window owns
    # a private FamilyWild cookie for Xvfb. Reuse it for this connection.
    fields = (socket.gethostname().encode(), b"", b"MIT-MAGIC-COOKIE-1",
              Path(os.environ["XAUTHORITY"]).read_bytes()[-16:])
    with tempfile.NamedTemporaryFile(dir=home) as local:
        local.write(b"\x01\x00" + b"".join(len(p).to_bytes(2, "big") + p for p in fields))
        local.flush()
        os.environ["XAUTHORITY"] = local.name
        conn = display.Display()
    root = conn.screen().root
    window = root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
    clipboard, targets, atom = [conn.intern_atom(s) for s in ["CLIPBOARD", "TARGETS", mime]]
    window.set_selection_owner(clipboard, X.CurrentTime)
    conn.sync()
    print("ready", flush=True)
    while True:
        event = conn.next_event()
        if event.type == X.SelectionClear:
            break
        if event.type != X.SelectionRequest:
            continue
        prop = event.property or event.target
        if event.target == targets:
            event.requestor.change_property(prop, Xatom.ATOM, 32, [targets, atom])
        elif event.target == atom:
            event.requestor.change_property(prop, atom, 8, data)
        else:
            prop = X.NONE
        event.requestor.send_event(protocol.event.SelectionNotify(
            time=event.time, requestor=event.requestor, selection=clipboard, target=event.target, property=prop))
        conn.flush()


def paste(win, mime, body):
    owner = subprocess.Popen([sys.executable, "-B", __file__, "--offer", mime], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, env=win.env)
    try:
        owner.stdin.write(body)
        owner.stdin.close()
        with selectors.DefaultSelector() as poll:
            poll.register(owner.stdout, selectors.EVENT_READ)
            assert poll.select(8) and owner.stdout.readline().strip() == b"ready"
        win.key("ctrl+v")
    finally:
        owner.terminate()
        owner.wait(timeout=4)


def image_bytes():
    picture = Image.new("RGB", (880, 452), "#f8fafc")
    draw = ImageDraw.Draw(picture)
    draw.rounded_rectangle((62, 52, 813, 398), radius=22, fill="white", outline="#cbd5e1", width=2)
    draw.rounded_rectangle((100, 91, 305, 352), radius=12, fill="#ede9fe")
    for n in range(3):
        draw.rounded_rectangle((130, 131 + n * 68, 270, 153 + n * 68), radius=6, fill="#a78bfa")
    for n in range(4):
        draw.rounded_rectangle((350, 105 + n * 39, 754 - 54 * (n % 2), 125 + n * 39), radius=6, fill="#e2e8f0")
    draw.rounded_rectangle((605, 295, 737, 335), radius=10, fill="#6d28d9")
    buffer = io.BytesIO()
    picture.save(buffer, "PNG")
    return buffer.getvalue()


@contextlib.contextmanager
def window(args, home, env):
    flags = ["--live", "--bundled", "--inspect-socket", home / "rune.sock"]
    with Window(args.binary, home, flags, 1552, 1104, env) as win:
        try:
            yield Controls(win)
        except Exception:
            if not args.no_snapshots:
                win.snap(args.out / "images-failed.png")
            tree = elements(win)
            print("Controls", [k for k in tree if k.startswith(
                ("dialog-", "chat-", "image-", "choose-"))][-80:])
            print("Text", [e.get("text", "")[:145] for e in win.inspect()["tree"]["elements"]
                           if e.get("text")][-25:])
            raise


def canvas(ui, start, end=None):
    x, y, w, h = ui.show("image-canvas")["rect"]

    def point(p):
        return round(x + w * p[0]), round(y + h * p[1])

    if end is None:
        ui.win.click(*point(start))
    else:
        ui.win.x("mousemove", *point(start), "mousedown", "1",
                 "mousemove", *point(end), "mouseup", "1")
        ui.win.wait(.18)


def workflow(args, home):
    plain, _ = setup(home)
    source = image_bytes()
    path = plain / "reference.png"
    path.write_bytes(source)
    with local_daemon(args.daemon, home) as url:
        token = (home / "state/token").read_text().strip()
        env = dict(SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(plain)], name=plain.name)["id"]
            with window(args, home, env) as ui:
                win = ui.win
                ui.compose(project)
                ui.show("dialog-no-git")
                ui.text("dialog-input", "Initial")
                paste(win, "image/png", source)
                ui.press("dialog-preview-0")
                ui.show("chat-lightbox")
                win.key("Escape")
                ui.press("dialog-annotate-0")
                ui.show("image-canvas")
                canvas(ui, (.36, .44), (.6, .54))
                ui.press("image-cancel")
                ui.press("dialog-accept")
                sid = eventually(lambda: next((s["id"] for s in call(ws, "sessions.list")
                                              if s["projectId"] == project), None), "thread started")

                def turns():
                    result = call(ws, "chat.get", id=sid)
                    if result.get("busy"):
                        return []
                    return [i for i in result["items"] if i["kind"] == "user" and i.get("images")]

                def stored(position):
                    row = eventually(lambda: (items[position] if len(items := turns()) > position else None),
                                     f"image message {position + 1}")
                    upload = call(ws, "images.get", id=row["images"][0])
                    return base64.b64decode(upload["data"])

                assert stored(0) == source
                print("Verified clipboard image in a new thread, modal dismissal and original PNG bytes.")
                ui.text("chat-input", "Review")
                paste(win, "image/png", source)
                ui.press("chat-annotate-0")
                ui.show("image-canvas")
                win.key("a")
                canvas(ui, (.45, .8), (.68, .69))
                ui.press("image-text")
                ui.text("image-label", "Try this")
                canvas(ui, (.47, .72))
                ui.press("image-mask")
                canvas(ui, (.15, .29), (.3, .35))
                ui.press("image-erase")
                canvas(ui, (.2, .32))
                ui.press("image-undo")
                win.key("ctrl+shift+z")
                win.key("ctrl+z")
                if not args.no_snapshots:
                    win.snap(args.out / "images-annotation.png")
                ui.press("image-apply")
                wait_for(win, lambda e: "image-annotation" not in e, "successful local PNG edit")
                assert len(turns()) == 1
                ui.press("chat-send")
                edited = Image.open(io.BytesIO(stored(1))).convert("RGBA")
                assert edited.size == (880, 452)
                assert edited.getpixel((170, 142)) == (0, 0, 0, 255)
                assert edited.getpixel((26, 22)) == (248, 250, 252, 255)
                for region in [(400, 270, 565, 326), (402, 331, 505, 369)]:
                    seen = edited.crop(region).getcolors(100_000)
                    assert any(r > 220 and g < 95 and b < 95 for _, (r, g, b, _) in seen), region
                key = wait_for(win, lambda e: sum(k.startswith("chat-image-") for k in e) >= 2,
                               "stored thumbnails")
                ui.press([k for k in key if k.startswith("chat-image-")][-1])
                ui.show("chat-lightbox")
                win.key("Escape")
                print("Verified label, arrow, black mask, targeted erase and history against the stored PNG.")
                ui.text("chat-input", "Original")
                paste(win, "text/uri-list", (path.as_uri() + "\r\n").encode())
                ui.press("chat-annotate-0")
                ui.show("image-canvas")
                canvas(ui, (.38, .4), (.67, .42))
                ui.press("image-apply")
                wait_for(win, lambda e: "image-annotation" not in e, "file edit")
                ui.press("chat-send")
                assert stored(2) != source and path.read_bytes() == source
                assert len(turns()) == 3
                print("Verified a file URI paste, local annotation and unchanged workspace file.")
                ui.text("chat-input", "![Screen](reference.png)")
                ui.press("chat-send")
                rows = wait_for(win, lambda e: any(k.startswith("chat-picture-") and
                                 v.get("label", "").startswith("Open image") for k, v in e.items()),
                                "workspace-restricted images.file")
                ui.press(next(k for k, v in rows.items() if k.startswith("chat-picture-") and
                              v.get("label", "").startswith("Open image")))
                ui.show("chat-lightbox")
                win.key("Escape")
                print("Verified workspace image reference resolution on the owning daemon.")


class Interruptions(Fixture):
    def __init__(self):
        super().__init__()
        self.pending = threading.Event()
        self.release = threading.Event()

    def reply(self, machine, method, args):
        if method == "upload.begin":
            return f"staging-{len(self.calls(method))}"
        if method == "upload.chunk":
            if args["upload"] == "staging-1":
                self.pending.set()
                if not self.release.wait(10):
                    raise AssertionError("Cancel was not available mid-upload")
            elif args["upload"] == "staging-2":
                self.offline.set()
                self.socket.close(1011, "Connection lost while receiving a file")
            return None
        if method == "upload.cancel":
            return None
        return super().reply(machine, method, args)


def interrupted(args, home):
    fixture = Interruptions()
    path = home / "documentation.txt"
    data = b"User-approved attachment. " * 92000
    path.write_bytes(data)
    with serve(fixture.handle, "127.0.0.1", 0, process_request=fixture.handshake,
               close_timeout=1, max_size=8 << 20) as server:
        env = dict(SATURN_URL=f"ws://127.0.0.1:{server.socket.getsockname()[1]}", SATURN_TOKEN="fixture-only")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with window(args, home, env) as ui:
                win = ui.win
                ui.text("chat-input", "Keep my document")
                paste(win, "text/uri-list", (path.as_uri() + "\r\n").encode())
                ui.show("chat-remove-0")
                ui.press("chat-send")
                assert fixture.pending.wait(5)
                ui.show("chat-progress")
                ui.press("chat-stop-upload")
                fixture.release.set()
                eventually(lambda: fixture.calls("upload.cancel") == [{"upload": "staging-1"}],
                           "one cancellation after a late acknowledgment")
                assert not fixture.calls("chat.send")
                ui.press("chat-edit-queued-0")
                ui.show("chat-remove-0")
                assert ui.show("chat-input")["text"] == "Keep my document"
                ui.press("chat-send")
                assert fixture.offline.wait(5)
                count = len(fixture.calls("chat.get"))
                fixture.offline.clear()
                eventually(lambda: len(fixture.calls("chat.get")) > count, "reconnect")
                ui.show("chat-now-0")
                assert len(fixture.calls("upload.begin")) == 2 and not fixture.calls("chat.send")
                if not args.no_snapshots:
                    win.snap(args.out / "images-interrupted.png")
                ui.press("chat-now-0")
                delivered = eventually(lambda: fixture.calls("chat.send"), "explicit retry")
                assert delivered == [dict(id="active", text="Keep my document", upload="staging-3")], delivered
                chunks = [c for c in fixture.calls("upload.chunk") if c["upload"] == "staging-3"]
                assert [c["offset"] for c in chunks] == [0, 2 * 1024 * 1024]
                assert b"".join(base64.b64decode(c["data"]) for c in chunks) == data
                assert not fixture.errors, fixture.errors
                print("Verified cancel, retained draft, connection loss, no auto-replay and byte-exact explicit retry.")
        finally:
            fixture.release.set()
            server.shutdown()
            thread.join(timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--no-snapshots", action="store_true")
    args = parser.parse_args()
    if not args.no_snapshots:
        args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="saturn-images-") as directory:
        interrupted(args, Path(directory))
    with tempfile.TemporaryDirectory(prefix="saturn-images-") as directory:
        workflow(args, Path(directory))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--offer":
        clipboard_owner(sys.argv[2])
    else:
        main()
