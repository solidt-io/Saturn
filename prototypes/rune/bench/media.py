#!/usr/bin/env python3
"""Native screenshots and recording on an authenticated, disposable X display.

No personal microphone, speakers, screen, account or model is used. Audio
helpers are isolated fixtures. FFmpeg encodes only the pixels read from Xvfb.
"""
import argparse
import base64
import contextlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
from urllib.parse import urlsplit

from PIL import Image
from websockets.sync.client import connect
from websockets.sync.server import serve

from daemon import call, eventually, local_daemon
from live import Fixture
from native import Window
from workspace import ROOT, OUT


def helpers(root, *, multi_chunk=False, synthetic_audio=False, **env):
    tools = root / "helpers"
    tools.mkdir()

    def install(name, script):
        path = tools / name
        path.write_text(f"#!{sys.executable}\n" + script)
        path.chmod(0o700)

    # Always shadow microphone and speech helpers, even on developer machines
    # without PulseAudio. A mistaken FFmpeg audio request is denied too.
    install("parec", """import os,sys,time
assert '--rate=16000' in sys.argv and '--channels=1' in sys.argv
open('mic-started', 'w').close()
while True:
    os.write(1, bytes(3200))
    time.sleep(.10)
""")
    install("espeak-ng", """import sys,time
with open('spoken','a') as log:
    print(sys.argv[1:], sys.stdin.read(), file=log)
time.sleep(20)
""")
    binary = shutil.which("ffmpeg")
    if not binary or not shutil.which("ffprobe"):
        raise RuntimeError("The native media test requires FFmpeg and ffprobe")
    audio_socket = root / ("synthetic.socket" if synthetic_audio else "no-audio")
    server = "unix:" + str(audio_socket)
    install("ffmpeg", f"""import os,sys,stat
# Explicit audio tests either use our private synthetic source or replace
# the entire input before starting FFmpeg.
# Never pass a request to an actual audio device.
mode = {str(root / 'test-audio')!r}
if 'pulse' in sys.argv and os.path.isfile(mode):
    pos = sys.argv.index('pulse')
    assert sys.argv[pos-1:pos+3] == ['-f','pulse','-i','default']
    with open(mode) as f:
        kind = f.read()
    assert kind in ('silent', 'missing')
    sys.argv[pos-1:pos+3] = [] if kind == 'missing' else [
        '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=mono']
if 'pulse' in sys.argv:
    if not {synthetic_audio!r} or os.environ.get('PULSE_SERVER') != {server!r}:
        raise RuntimeError("Only fixture audio is permitted")
    if not stat.S_ISSOCK(os.stat({str(audio_socket)!r}).st_mode):
        raise RuntimeError("Private audio socket missing")
    os.environ['PULSE_SOURCE'] = 'ticks'
    with open({str(root / 'audio-encoder.pid')!r}, 'w') as f:
        print(os.getpid(), file=f)
if set(sys.argv[1:]) & {{'avfoundation','dshow','alsa','x11grab'}}:
    raise RuntimeError("Device input is disabled")
# Reserve valid MP4 header space to force a multi-chunk upload to the real
# daemon even when a short, nearly static Xvfb recording compresses well.
if {multi_chunk!r} and 'rawvideo' in sys.argv and sys.argv[-1].endswith('.mp4'):
    sys.argv[-1:-1] = ['-moov_size', str(3 << 20)]
os.execv({binary!r}, ['ffmpeg',*sys.argv[1:]])
""")
    # Also collect unfinished MP4s if a failed assertion terminates the
    # client mid-recording before its normal temporary-file cleanup.
    return dict(PATH=str(tools) + os.pathsep + os.environ["PATH"], TMPDIR=str(root),
                PULSE_SERVER=server,
                SDL_AUDIODRIVER="dummy", ALSA_CONFIG_PATH="/dev/null", **env)


class Controls:
    def __init__(self, win):
        self.win = win

    def nodes(self):
        return self.win.inspect()["tree"]["elements"]

    def show(self, key):
        return eventually(lambda: next((node for node in self.nodes()
                                        if node.get("key") == key and not node.get("inert")),
                                       None), key)

    def center(self, key):
        x, y, w, h = self.show(key)["rect"]
        assert 0 <= x < x + w <= self.win.width and 0 <= y < y + h <= self.win.height, (key, (x, y, w, h))
        return x + w / 2, y + h / 2

    def press(self, key):
        self.win.click(*self.center(key))

    def immediate(self, key):
        x, y = self.center(key)
        self.win.x("mousemove", round(x), round(y), "mousedown", "1", "mouseup", "1")

    def resize(self, width, height):
        self.win.x("windowsize", self.win.wid, width, height)
        self.win.width, self.win.height = width, height
        # A modal marks the root inert, but its layout still tracks resizes.
        eventually(lambda: any(n.get("key") == "saturn" and n["rect"][2:] == [width, height]
                               for n in self.nodes()), "window resize")

    def drag(self, start=(.10, .20), stop=(.63, .72), key="media-canvas"):
        x, y, w, h = self.show(key)["rect"]
        point = lambda p: (round(x + w * p[0]), round(y + h * p[1]))
        self.win.x("mousemove", *point(start), "mousedown", "1",
                   "mousemove", *point(stop), "mouseup", "1")
        self.win.wait(.3)


@contextlib.contextmanager
def window(args, root, env):
    flags = ["--live", "--bundled", "--inspect-socket", root / "rune.sock"]
    with Window(args.binary, root, flags, 1552, 1012, env) as win:
        try:
            assert win.env["DISPLAY"].startswith(":") and win.xvfb.poll() is None
            yield win, Controls(win)
        except Exception:
            win.snap(args.out / "media-error.png")
            nodes = Controls(win).nodes()
            print("Media controls", [e.get("key") for e in nodes if e.get("key", "").startswith(
                ("media-", "chat-", "settings-", "tool-", "menu-"))][-65:])
            print("Messages", [e.get("text", "")[:120] for e in nodes if e.get("text")][-14:])
            raise


def capture(args, root):
    (root / "config").mkdir()
    (root / "config/config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = root / "checkout"
    repo.mkdir()
    with local_daemon(args.daemon, root) as url:
        token = (root / "state/token").read_text().strip()
        env = helpers(root, multi_chunk=True, SATURN_URL=url, SATURN_TOKEN=token)
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")["id"]
            sid, other = (call(ws, "sessions.create", projectId=project, kind="shell", title=title)["id"]
                          for title in ("Capture demo", "Related session"))

            def saved(session=sid):
                return call(ws, "snapshots.list", session=session)

            with window(args, root, env) as (win, ui):
                press, show = ui.press, ui.show
                press("home-thread-" + sid)
                press("tool-more")
                press("menu-snapshots")
                show("media-source-1")
                win.snap(args.out / "media-sources.png")
                press("media-source-1")
                press("media-select")
                ui.drag()
                press("media-crop")
                press("media-mask")
                ui.drag((.4, .4), (.6, .6))
                press("media-undo")
                press("media-redo")
                win.snap(args.out / "media-review.png")
                assert not saved()
                press("media-keep")
                first = eventually(lambda: saved(), "snapshot persisted")[0]
                assert first["kind"] == "image"
                image = Path(first["path"])
                assert image.is_relative_to(root) and first["size"] == image.stat().st_size
                with Image.open(image) as saved_image:
                    width, height = saved_image.size
                    assert 400 < width < win.width and 200 < height < win.height, (width, height)
                    center = saved_image.convert("RGBA").getpixel((width // 2, height // 2))
                    assert center == (0, 0, 0, 255), center
                press("media-history")
                press("media-review-0")
                show("media-canvas")
                press("media-dismiss")
                print("Verified X11 window selection, crop, opaque mask, undo/redo and saved review.")

                press("media-source")
                press("media-source-0")
                press("media-select")
                ui.drag()
                press("media-use-area")
                press("media-record")
                press("media-start-recording")
                show("media-mark")
                win.wait(.8)
                press("media-mark")
                press("media-draw")
                press("media-ink-timed")
                ui.drag((.15, .35), (.85, .35), "media-ink")
                press("media-ink-undo")
                press("media-ink-redo")
                win.snap(args.out / "media-ink.png")
                press("media-ink-interact")
                win.wait(.55)
                win.snap(args.out / "media-recording.png")
                win.key("ctrl+alt+r")
                eventually(lambda: len(saved()) == 2, "recording stored")
                clip = next(row for row in saved() if row["kind"] == "video")
                assert Path(clip["path"]).is_relative_to(root)
                assert (3 << 20) < clip["size"] == Path(clip["path"]).stat().st_size
                streams = json.loads(win.run("ffprobe", "-v", "error", "-show_entries",
                                              "stream=codec_type,width,height,duration", "-of", "json",
                                              clip["path"]))["streams"]
                assert len(streams) == 1 and streams[0]["codec_type"] == "video"
                assert float(streams[0]["duration"]) > .1
                assert 400 < streams[0]["width"] < win.width
                assert 200 < streams[0]["height"] < win.height
                assert not (root / "mic-started").exists()
                # Decode a frame after leaving the drawing editor. The stroke
                # is baked into the selected stream, independent of the UI.
                frame = win.run("ffmpeg", "-v", "error", "-sseof", "-0.4", "-i", clip["path"],
                                "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1")
                w, h = streams[0]["width"], streams[0]["height"]
                assert len(frame) == w * h * 3
                def red(x, y):
                    i = (w*y + x) * 3
                    r, g, b = frame[i:i+3]
                    return r > 165 and g < 125 and b < 125
                assert any(sum(red(x, y) for x in range(w//4, w*3//4)) >= w * .4
                           for y in range(int(h * .35) - 5, int(h * .35) + 5))
                press("media-record")
                press("media-start-recording")
                press("media-discard-recording")
                show("media-shoot")
                assert len(saved()) == 2
                print("Verified multi-chunk region video, drawing in final frames, shortcut stop, default silence and discard.")

                press("media-history")
                press("media-thread-1")
                assert not saved(other)
                press("media-thread-0")
                show("media-review-1")
                win.snap(args.out / "media-history.png")
                press("media-remove-0")
                press("media-dismiss")
                assert len(saved()) == 2
                press("media-history")
                press("media-remove-0")
                press("media-confirm")
                eventually(lambda: saved() == [first], "delete confirmation")
                press("media-dismiss")
                press("media-close")
                win.key("ctrl+alt+s")
                press("media-source-0")
                press("media-settings")
                press("settings-snap_delay-3")
                eventually(lambda: call(ws, "app.get").get("snap_delay") == 3, "delay preference")
                press("settings-speech_language-da")
                eventually(lambda: call(ws, "app.get").get("speech_language") == "da", "language")
                print("Verified project history, delete confirmation, capture shortcut and saved preferences.")

            with window(args, root, env) as (win, ui):
                ui.press("home-thread-" + other)
                win.key("ctrl+alt+s")
                ui.press("media-source-0")
                ui.press("media-shoot")
                ui.press("media-cancel-countdown")
                ui.press("media-history")
                ui.press("media-thread-1")
                ui.press("media-review-0")
                ui.show("media-canvas")
                assert not saved(other) and saved() == [first]
                print("Verified snapshot recovery from a sibling thread after restart and timer cancellation.")


class SpeechFixture(Fixture):
    def __init__(self):
        super().__init__()
        self.snapshots = {"local": [], "remote": []}
        self.interrupted = True
        self.incomplete = False
        self.unconfirmed = False
        self.expect_silence = False

    def handle(self, ws):
        from websockets.exceptions import ConnectionClosed
        host = "remote" if urlsplit(ws.request.path).path == "/remote" else "local"
        if host == "remote":
            self.remote_socket = ws
        else:
            self.socket = ws
        try:
            for raw in ws:
                call_data = json.loads(raw)
                method, args = call_data["method"], call_data["params"]
                self.requests.append((host, method, args))
                answer = dict(id=call_data["id"])
                if method == "snapshots.write" and self.interrupted:
                    self.interrupted = False
                    answer["error"] = "Upload interrupted"
                elif method == "snapshots.write" and self.incomplete:
                    self.incomplete = False
                    answer["result"] = dict(name=args["name"], size=1)
                elif method == "snapshots.send" and self.unconfirmed:
                    self.unconfirmed = False
                    answer["error"] = "Delivery receipt unavailable"
                else:
                    answer["result"] = self.reply(host, method, args)
                ws.send(json.dumps(answer))
        except ConnectionClosed:
            pass
        except Exception as error:
            self.errors.append(error)

    def reply(self, machine, method, params):
        if method == "app.get":
            return dict(speech_language="da")
        if method == "voice.transcribe":
            pcm = base64.b64decode(params["data"])
            assert 3200 <= len(pcm) <= 1_920_000 and not any(pcm)
            assert params["language"] == "da"
            return "Simulated " + machine + " transcript"
        if method.startswith("snapshots."):
            assert params["session"] == "active"
            rows = self.snapshots[machine]
            if method == "snapshots.list":
                return rows
            if method == "snapshots.write":
                image = params["name"].endswith(".png")
                assert params["eof"] and params["offset"] == 0
                body = base64.b64decode(params["data"])
                if image:
                    assert body.startswith(b"\x89PNG")
                else:
                    assert body[4:8] == b"ftyp"
                row = dict(name=params["name"], path="/private/" + params["name"],
                           at=len(rows) + 1, size=len(body), kind="image" if image else "video")
                rows.append(row)
                return row
            if method == "snapshots.send":
                assert params["marks"]
                if params["microphone"]:
                    assert self.expect_silence
                    self.expect_silence = False
                assert params["language"] == "da" and params["name"] == rows[-1]["name"]
                if params["cleanup"]:
                    rows.pop()
                    return True
                return None
        return super().reply(machine, method, params)


def voice(args, root):
    fixture = SpeechFixture()
    with serve(fixture.handle, "127.0.0.1", 0, close_timeout=1, max_size=6 << 20) as server:
        url = f"ws://127.0.0.1:{server.socket.getsockname()[1]}"
        fixture.remotes = [dict(name="Mars", url=f"{url}/remote", token="stub")]
        (root / "config").mkdir()
        (root / "config/config.toml").write_text(
            f'[machines.Mars]\nurl = "{url}/remote"\ntoken = "stub"\n')
        env = helpers(root, SATURN_URL=url, SATURN_TOKEN="stub")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with window(args, root, env) as (win, ui):
                press, show = ui.press, ui.show
                calls = fixture.calls
                press("rail-thread-active")
                show("chat-input")
                win.key("ctrl+alt+v")
                show("media-dictation-start")
                assert not (root / "mic-started").exists()
                press("media-dictation-start")
                press("media-dictation-discard")
                assert not calls("voice.transcribe")
                press("chat-dictate")
                press("media-dictation-start")
                win.wait(.3)
                win.key("ctrl+alt+v")
                eventually(lambda: "Simulated local transcript" in show("chat-input").get("text", ""),
                           "insert dictation draft")
                assert len(calls("voice.transcribe")) == 1 and not calls("chat.send")
                print("Verified explicit microphone start, discard, shortcut stop and draft-only transcription.")

                message = next(e for e in ui.nodes() if e.get("text") == "Local transcript")
                x, y, w, h = message["rect"]
                win.x("mousemove", round(x + w * .5), round(y + h * .5))
                win.wait(.35)
                press("chat-Read aloud-answer")
                log = root / "spoken"
                eventually(log.exists, "speech provider")
                assert "Local transcript" in log.read_text()
                press("media-speech-pause")
                press("media-speech-rate")
                press("media-speech-pause")
                eventually(lambda: len(log.read_text().splitlines()) == 2, "resume local speech")
                press("media-speech-stop")
                print("Verified speech playback, pause, speed and stop with a silent helper.")

                press("rail-thread-@1:active")
                show("chat-input")
                press("chat-dictate")
                press("media-remote")
                win.snap(args.out / "media-dictation.png")
                press("media-dictation-start")
                press("media-dictation-stop")
                eventually(lambda: "Simulated remote transcript" in show("chat-input").get("text", ""),
                           "remote dictation")
                assert len(calls("voice.transcribe", "remote")) == 1
                press("chat-dictate")
                press("media-dictation-start")
                press("rail-thread-active")
                assert "Simulated local transcript" in show("chat-input")["text"]
                assert len(calls("voice.transcribe")) == 1
                press("rail-thread-@1:active")
                show("chat-input")
                print("Verified selected-machine transcription and cancellation when switching duplicated session IDs.")

                win.key("ctrl+alt+s")
                press("media-source-1")
                press("media-quick")
                show("chat-remove-0")
                assert not calls("snapshots.write", "remote") and not calls("chat.send", "remote")
                press("media-shoot")
                press("media-keep")
                show("media-retry")
                ui.resize(480, 760)
                ui.center("media-drop-upload")
                press("media-retry")
                eventually(lambda: len(fixture.snapshots["remote"]) == 1, "retry upload")
                ui.resize(1552, 1012)
                uploads = calls("snapshots.write", "remote")
                assert len(uploads) == 2 and uploads[0] == uploads[1]
                assert not calls("snapshots.write")
                press("media-record-send")
                press("media-start-recording")
                press("media-draw")
                press("media-ink-box")
                ui.drag(key="media-ink")
                fixture.incomplete = True
                press("media-ink-stop")
                show("media-retry")
                assert not calls("snapshots.send", "remote")
                press("media-retry")
                eventually(lambda: calls("snapshots.send", "remote"), "recording delivered")
                missed, retried = calls("snapshots.write", "remote")[-2:]
                assert missed == retried
                assert not calls("snapshots.send") and len(fixture.snapshots["remote"]) == 1
                assert not calls("chat.send", "remote")
                print("Verified draft-only attachment, exact interrupted upload retry and scoped delivery with markers.")

                # The display keeps its geometry while the application changes
                # size. Start and stop without the harness's normal click delay.
                press("media-source")
                press("media-source-0")
                ui.resize(480, 760)
                ui.center("media-record")
                press("media-record-send")
                ui.immediate("media-start-recording")
                for key in ("media-stop", "media-discard-recording", "media-draw", "media-mark"):
                    ui.center(key)
                ui.immediate("media-stop-keep")
                eventually(lambda: len(fixture.snapshots["remote"]) == 2, "short recording kept")
                assert len(calls("snapshots.send", "remote")) == 1
                ui.resize(1552, 1012)
                print("Verified narrow-window controls, immediate stop and Keep only without sending.")

                press("media-record-send")
                press("media-start-recording")
                press("media-mark")
                press("rail-thread-active")
                win.key("ctrl+alt+s")
                assert not any(n.get("key") == "media-dialog" for n in ui.nodes())
                win.key("ctrl+shift+p")
                show("palette-search")
                fixture.unconfirmed = True
                win.key("ctrl+alt+r")
                eventually(lambda: len(calls("snapshots.send", "remote")) == 2, "stop under command palette")
                show("palette-search")
                win.key("Escape")
                assert not calls("snapshots.send") and not calls("snapshots.write")
                press("rail-thread-@1:active")
                win.key("ctrl+alt+s")
                press("media-source-0")
                press("media-history")
                press("media-frames-0")
                assert any("Check this chat before sending again" in n.get("text", "") for n in ui.nodes())
                assert len(calls("snapshots.send", "remote")) == 2
                press("media-confirm")
                eventually(lambda: len(calls("snapshots.send", "remote")) == 3, "confirmed resend")
                first, retry = calls("snapshots.send", "remote")[-2:]
                assert first["marks"] and first["cleanup"] and retry == dict(first, cleanup=False)
                eventually(lambda: not any("Delivery unconfirmed" in n.get("text", "") for n in ui.nodes()),
                           "clear failed delivery warning after success")
                assert len(fixture.snapshots["remote"]) == 3
                print("Verified stop under a modal after a thread switch and manual retry with original marks.")

                fixture.emit("keys.changed", path="/fixture/keys.toml",
                             bindings={"recording.stop": "Ctrl+Alt+Y", "recording.mark": "Ctrl+Alt+M",
                                       "recording.draw": "Ctrl+Alt+D"}, custom=[])
                press("media-record")
                eventually(lambda: any("ctrl+alt+y" in n.get("text", "").lower() for n in ui.nodes()),
                           "recording hint follows the new shortcut")
                press("media-start-recording")
                show("media-mark")
                win.key("ctrl+alt+m")
                eventually(lambda: any(n.get("text") == "Mark · 1" for n in ui.nodes()), "mark with shortcut")
                win.key("ctrl+alt+d")
                show("media-ink-stop")
                win.key("ctrl+alt+r")
                assert any(n.get("key") == "media-ink-stop" for n in ui.nodes())
                win.key("ctrl+alt+y")
                eventually(lambda: len(fixture.snapshots["remote"]) == 4, "custom stop while drawing")
                assert len(calls("snapshots.send", "remote")) == 3
                print("Verified that the drawing editor follows a remapped stop shortcut.")

                press("media-mic")
                fixture.expect_silence = True
                (root / "test-audio").write_text("silent")
                press("media-record-send")
                press("media-start-recording")
                press("media-mark")
                win.wait(0.8)
                win.key("ctrl+alt+y")
                eventually(lambda: not fixture.expect_silence, "narrated clip with a synthetic silent track")
                assert len(calls("snapshots.send", "remote")) == 4
                (root / "test-audio").write_text("missing")
                press("media-record-send")
                press("media-start-recording")
                press("media-mark")
                win.wait(0.6)
                win.key("ctrl+alt+y")
                eventually(lambda: len(fixture.snapshots["remote"]) == 5, "save clip with missing audio")
                eventually(lambda: any("Microphone track missing" in n.get("text", "") for n in ui.nodes()),
                           "missing audio warning")
                assert len(calls("snapshots.send", "remote")) == 4
                print("Verified delivery with synthetic audio and recovery without a requested microphone track.")
                assert not fixture.errors
        finally:
            server.shutdown()
            thread.join(timeout=3)
            if fixture.errors:
                raise fixture.errors[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--only", choices=["capture", "voice"])
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.only != "voice":
        with tempfile.TemporaryDirectory(prefix="saturn-media-") as directory:
            capture(args, Path(directory))
    if args.only != "capture":
        with tempfile.TemporaryDirectory(prefix="saturn-audio-") as directory:
            voice(args, Path(directory))


if __name__ == "__main__":
    main()
