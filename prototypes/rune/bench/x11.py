#!/usr/bin/env python3
"""Measure decoded X11 motion, including the path without MIT-SHM.

Run like bench/media.py with python-xlib installed. The default exercise is
2560x1440 at 60 fps. Use --no-shm for the 1080p fallback on older X servers.
--synthetic-audio adds a private PulseAudio server with a synthetic source.
No desktop, microphone or system audio server is used.
"""
import argparse
import json
import os
import shutil
import socket
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, nullcontext
from itertools import accumulate, pairwise
from pathlib import Path
from unittest.mock import patch

import synthetic_audio
from daemon import call, eventually, local_daemon
from media import Controls, helpers
from native import Window
from websockets.sync.client import connect
from workspace import ROOT
from Xlib import X, display

BAR = 32


def private_display(win):
    name = win.env["DISPLAY"]
    auth = Path(win.env["XAUTHORITY"])
    assert win.xvfb.poll() is None and name.startswith(":") and name[1:].isdigit()
    assert auth == win.root / "Xauthority"
    # python-xlib 0.33 needs a host-specific copy of Window's FamilyWild cookie.
    fields = (socket.gethostname().encode(), b"", b"MIT-MAGIC-COOKIE-1", auth.read_bytes()[-16:])
    with tempfile.NamedTemporaryFile(dir=win.root) as local:
        local.write(b"\x01\x00" + b"".join(len(p).to_bytes(2, "big") + p for p in fields))
        local.flush()
        with patch.dict(os.environ, XAUTHORITY=local.name):
            return display.Display(name)


def animate(conn, ready, done, start):
    screen = conn.screen()
    width, height = screen.width_in_pixels, screen.height_in_pixels // 4
    window = screen.root.create_window(0, screen.height_in_pixels - height, width, height,
                                       0, X.CopyFromParent, override_redirect=True)
    dark, text, white = (window.create_gc(foreground=color, graphics_exposures=False)
                         for color in (0x000000, 0x71879D, 0xFFFFFF))
    page = window.create_pixmap(width, 2 * height, screen.root_depth)
    page.fill_rectangle(dark, 0, 0, width, 2 * height)
    for y in range(0, 2 * height, 24):
        for x in range(20, width - 260, 260):
            page.fill_rectangle(text, x, y, 80 + (x + 7 * y) % 158, 10)
    pixels = window.create_pixmap(width, height, screen.root_depth)
    window.map()
    ticks = 0
    while not done.is_set():
        # Scroll synthetic text and move a white bar at one pixel per ms.
        # Present both in one request. Wait for Xvfb before submitting more.
        ms = round(1000 * (time.monotonic() - start))
        pixels.copy_area(dark, page, 0, (ms // 3) % height, width, height - 48, 0, 0)
        pixels.fill_rectangle(dark, 0, height - 48, width, 48)
        pixels.fill_rectangle(white, ms % (width - BAR), height - 48, BAR, 48)
        window.copy_area(dark, pixels, 0, 0, width, height, 0, 0)
        conn.sync()
        ticks += 1
        if ticks == 1:
            ready.set()
        elapsed = time.monotonic() - start
        done.wait((int(elapsed * 120) + 1) / 120 - elapsed)
    return ticks / (time.monotonic() - start)


def record(win, args, session):
    ui = Controls(win)
    for key in ["home-thread-" + session, "tool-more", "menu-snapshots",
                "media-source-0"]:
        ui.press(key)
    if args.synthetic_audio:
        ui.press("media-mic")
    ui.press("media-record")
    # Keep the application the same size across display resolutions.
    ui.resize(1552, 984)
    x, y = ui.center("media-start-recording")
    ready, done = threading.Event(), threading.Event()
    with closing(private_display(win)) as conn, ThreadPoolExecutor(max_workers=2) as pool:
        assert ("MIT-SHM" in conn.list_extensions()) != args.no_shm
        base = time.monotonic()
        motion = pool.submit(animate, conn, ready, done, base)
        if args.synthetic_audio:
            sound = pool.submit(synthetic_audio.feed, win.root, base, done)
        try:
            assert ready.wait(5), "Xvfb did not present the first test pattern"
            start = time.monotonic()
            win.click(x, y)
            ui.show("media-stop")
            win.wait(max(0, start + args.seconds - time.monotonic()))
            elapsed = time.monotonic() - start
            if args.synthetic_audio:
                synthetic_audio.check_memory(win.root)
            win.key("ctrl+alt+r")
        finally:
            done.set()
            source_hz = motion.result(timeout=5)
            if args.synthetic_audio:
                sound.result(timeout=5)
    return elapsed, source_hz


def measure(win, path, width, height, fps, elapsed, source_hz, audio):
    probe = json.loads(win.run(
        "ffprobe", "-v", "error", "-show_entries",
        "stream=codec_type,width,height,duration,start_time:frame=media_type,best_effort_timestamp_time",
        "-of", "json", path))
    stream, *extra = probe["streams"]
    assert [s["codec_type"] for s in extra] == (["audio"] if audio else [])
    assert stream["codec_type"] == "video"
    assert (stream["width"], stream["height"]) == (width, height)
    duration = float(stream["duration"])
    assert duration > 0
    pts = [float(frame["best_effort_timestamp_time"]) for frame in probe["frames"]
           if frame["media_type"] == "video"]
    # Do not let FFmpeg resample the recording to a nominal constant rate.
    rows = win.run("ffmpeg", "-v", "error", "-i", path, "-vf",
                   f"crop={width}:2:0:{height - 24},format=gray", "-fps_mode", "passthrough",
                   "-f", "rawvideo", "pipe:1")
    assert len(pts) >= 2 and len(rows) == len(pts) * width * 2
    positions = []
    for i in range(0, len(rows), width * 2):
        lit = [x for x, pixel in enumerate(rows[i:i + width]) if pixel > 128]
        assert len(lit) == BAR, "Missing or damaged motion marker"
        positions.append(lit[0])
    steps = [(b - a) % (width - BAR) for a, b in pairwise(positions)]
    if audio:
        screen_ms = list(accumulate(steps, initial=positions[0]))
        synthetic_audio.measure(win, path, stream, extra[0], pts, screen_ms)
    gaps = [b - a for a, b in pairwise(pts)]
    moving = len(pts) - steps.count(0)
    p95 = sorted(steps)[int(len(steps) * 0.95)]
    # Check the screen clock throughout the video. A stall followed by
    # accelerated playback can still leave the final duration looking right.
    skew = max(abs(ms - 1000 * (timestamp - pts[0]))
               for ms, timestamp in zip(accumulate(steps, initial=0), pts, strict=True))
    print(f"{width}x{height} at {fps} fps, input {source_hz:.1f} Hz, "
          f"{duration:.3f}s for {elapsed:.3f}s, {len(pts)} frames, {moving} moving "
          f"({moving / duration:.1f} fps), p95/max motion {p95}/{max(steps)} ms, "
          f"max timestamp gap {1000 * max(gaps):.1f} ms, max skew {skew:.1f} ms, "
          f"{path.stat().st_size} bytes")
    assert source_hz >= fps, "Synthetic display could not sustain the requested rate"
    assert abs(duration - elapsed) < 0.35, "Recording duration drifted from wall time"
    assert skew < 250, "Content and playback clocks diverged"
    assert min(gaps) > 0 and max(gaps) < 0.25, "Non-monotonic timestamps or long stall"
    assert 0.85 * fps * duration <= moving <= len(pts) <= 1.10 * fps * duration, "Lost motion"
    assert p95 < 1800 / fps and max(steps) < 250, "Uneven motion or frozen frames"


def exercise(args, root):
    (root / "config").mkdir()
    (root / "config/config.toml").write_text("[daemon]\nshell='/bin/sh'\n")
    repo = root / "checkout"
    repo.mkdir()
    audio = synthetic_audio.private_audio(root) if args.synthetic_audio else nullcontext()
    with audio, local_daemon(args.daemon, root) as url:
        token = (root / "state/token").read_text().strip()
        env = helpers(root, synthetic_audio=args.synthetic_audio, SATURN_URL=url, SATURN_TOKEN=token)
        if args.no_shm:
            xvfb = shutil.which("Xvfb")
            assert xvfb
            wrapper = root / "helpers/Xvfb"
            wrapper.write_text(f"#!{sys.executable}\nimport os,sys\n"
                               f"os.execv({xvfb!r}, ['Xvfb','-extension','MIT-SHM',*sys.argv[1:]])\n")
            wrapper.chmod(0o700)
        with connect(f"{url}/?token={token}") as ws:
            project = call(ws, "projects.add", paths=[str(repo)], name="Saturn")["id"]
            session = call(ws, "sessions.create", projectId=project, kind="shell", title="Motion")["id"]
            call(ws, "app.set", patch={"snap_fps": args.fps})
            flags = ["--live", "--bundled", "--inspect-socket", root / "rune.sock"]
            # Window leaves 96 pixels of Xvfb outside each client dimension.
            w, h = map(int, args.size.split("x"))
            with Window(args.binary, root, flags, w - 96, h - 96, env) as win:
                elapsed, source_hz = record(win, args, session)
                clip, = eventually(lambda: call(ws, "snapshots.list", session=session), "Saved video")
                path = Path(clip["path"])
                assert clip["kind"] == "video" and path.is_relative_to(root)
                assert not (root / "mic-started").exists()
                measure(win, path, w, h, args.fps, elapsed, source_hz, args.synthetic_audio)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--daemon", type=Path, default=ROOT.parents[1] / "target/debug/saturnd")
    parser.add_argument("--size", choices=["1920x1080", "2560x1440", "3840x2160"])
    parser.add_argument("--fps", type=int, choices=[15, 30, 60])
    parser.add_argument("--seconds", type=int, default=6)
    parser.add_argument("--no-shm", action="store_true")
    parser.add_argument("--synthetic-audio", action="store_true")
    args = parser.parse_args()
    if args.synthetic_audio and args.seconds < 3:
        parser.error("Use at least three seconds to check audio timing")
    if args.seconds <= 0:
        parser.error("--seconds must be positive")
    args.size = args.size or ("1920x1080" if args.no_shm else "2560x1440")
    args.fps = args.fps or (15 if args.no_shm else 60)
    with tempfile.TemporaryDirectory(prefix="saturn-x11-") as directory:
        exercise(args, Path(directory))


if __name__ == "__main__":
    main()
