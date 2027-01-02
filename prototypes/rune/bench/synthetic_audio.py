"""Opt-in sound fixture for x11.py. Never connect to a system audio server."""
from array import array
from bisect import bisect_left
from contextlib import contextmanager
from pathlib import Path
import os
import random
import subprocess
import time

from daemon import eventually


@contextmanager
def private_audio(root):
    # Skip all default PulseAudio modules. The two endpoints on this server
    # are a FIFO of test samples and a sink that discards its input.
    pipe = root / "signal.raw"
    socket = root / "synthetic.socket"
    if not root.is_absolute() or root.stat().st_mode & 0o077:
        raise ValueError("The audio fixture requires a private temporary directory")
    env = dict(HOME=str(root), XDG_RUNTIME_DIR=str(root), PATH=os.environ["PATH"],
               PULSE_RUNTIME_PATH=str(root / "runtime"), PULSE_SOURCE="ticks",
               PULSE_SERVER="unix:" + str(socket), PULSE_SINK="silence")
    command = [
        "pulseaudio", "-n", "--daemonize=no", "--exit-idle-time=-1", "--use-pid-file=no",
        "--disable-shm", "--fail", "--disallow-module-loading",
        "--load=module-null-sink sink_name=silence",
        f"--load=module-pipe-source source_name=ticks format=s16le channels=1 rate=48000 file={pipe}",
        # Keep draining the FIFO before the encoder subscribes. Otherwise
        # test pre-roll gets misinterpreted as microphone lag.
        "--load=module-loopback source=ticks sink=silence latency_msec=20",
        f"--load=module-native-protocol-unix socket={socket} auth-anonymous=1",
    ]
    log = root / "pulse.log"
    with log.open("w") as out, subprocess.Popen(command, env=env, stdout=out, stderr=out) as server:
        try:
            def active():
                if server.poll() is not None:
                    raise RuntimeError(log.read_text(errors="replace")[-800:])
                return socket.is_socket() and pipe.is_fifo()

            eventually(active, "Private audio fixture failed to start")
            sources = subprocess.check_output(["pactl", "list", "short", "sources"], env=env, timeout=5)
            if {s.split(b"\t")[1] for s in sources.splitlines()} != {b"ticks", b"silence.monitor"}:
                raise RuntimeError("Unexpected device on test server")
            yield
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()


def feed(root, start, done):
    # 70 ms bursts at fixed positions on the same clock as the moving bar.
    rng = random.Random(574)
    burst = array("h", [rng.randrange(-10000, 10000) for _ in range(480)]).tobytes()
    offset = 0
    fd = os.open(root / "signal.raw", os.O_WRONLY | os.O_NONBLOCK)
    with os.fdopen(fd, "wb", buffering=0) as pipe:
        while not done.is_set():
            data = burst if 650 <= offset % 1000 < 720 else bytes(960)
            if pipe.write(data) != len(data):
                raise RuntimeError("Test audio stopped draining")
            offset += 10
            done.wait(max(0, start + offset / 1000 - time.monotonic()))


def check_memory(root):
    # The helper execs FFmpeg in place. VmHWM catches large transient queues
    # even if they have already drained by the time the test clicks Stop.
    if not Path("/proc/self/status").is_file():
        return
    pid = int((root / "audio-encoder.pid").read_text())
    lines = Path(f"/proc/{pid}/status").read_text().splitlines()
    peak = next(int(line.split()[1]) for line in lines if line.startswith("VmHWM:"))
    print(f"Peak FFmpeg memory before Stop {peak / 1024:.0f} MiB")
    assert peak < 2 * 1024 * 1024, "Excessive buffering of uncompressed frames"


def measure(win, path, video, audio, pts, screen_ms):
    # Compare each decoded sound to the video frame where that sound was
    # generated. Container track lengths alone can hide a constant offset.
    raw = win.run("ffmpeg", "-v", "error", "-i", path, "-map", "0:a:0",
                  "-ac", "1", "-ar", "8000", "-f", "s16le", "pipe:1")
    pcm = array("h", raw)
    audible = [max(abs(v) for v in pcm[i:i+80]) > 500 for i in range(0, len(pcm), 80)]
    start = float(audio["start_time"])
    events = [start + i / 100 for i in range(1, len(audible)) if audible[i] and not audible[i-1]]
    frames = [pts[bisect_left(screen_ms, ms)] for ms in range(650, screen_ms[-1] - 100, 1000)]
    assert frames and len(frames) <= len(events) <= len(frames) + 1, "Missing or extra sound markers"
    delays = [1000 * (event - frame) for frame, event in zip(frames, events)]
    end = start + float(audio["duration"]) - float(video["start_time"]) - float(video["duration"])
    print(f"{len(delays)} A/V markers, audio relative to video {min(delays):.0f} to "
          f"{max(delays):.0f} ms, end difference {1000 * end:.0f} ms")
    assert max(map(abs, delays)) < 250 and abs(end) < 0.35, "Audio out of sync"
