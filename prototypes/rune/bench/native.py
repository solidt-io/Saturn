"""Run just the test client on its own authenticated X11 display.

The fixture supplies a temporary root and explicit --sample or --live arguments.
A live run must point at the fixture's loopback daemon. Never use a user's X
display, credentials, config, or clipboard for these tests.
"""
from pathlib import Path
import json
import os
import socket
import subprocess
import time
from urllib.parse import urlparse


def isolated_env(root: Path) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("SATURN_", "RUNE_", "WAYLAND_", "XDG_", "DBUS_",
                                "DISPLAY", "XAUTHORITY", "SSH_", "GIT_"))}
    env.update(HOME=str(root), XDG_RUNTIME_DIR=str(root), XDG_SESSION_TYPE="x11",
               SATURN_HOME=str(root), SATURN_RUNE_DIR=str(root))
    return env


class Window:
    def __init__(self, binary: Path, root: Path, args: list[str], width: int = 2548,
                 height: int = 1410, environ: dict[str, str] | None = None):
        self.binary = Path(binary).resolve(strict=True)
        self.root = root.resolve(strict=True)
        self.args = args
        self.width = width
        self.height = height
        self.env = isolated_env(self.root)
        if environ:
            self.env.update(environ)
        if "--live" in args:
            url = urlparse(self.env.get("SATURN_URL", ""))
            if url.scheme != "ws" or url.hostname not in ("127.0.0.1", "::1") or not url.port:
                raise ValueError("A live test needs an explicit loopback WebSocket fixture")
        elif self.binary.name == "saturn-spaces-desktop":
            if list(map(str, args)) not in ([], ["--inspect-socket", str(self.root / "rune.sock")]) or environ:
                raise ValueError("The standalone member fixture permits only its private debug inspector or a clean launch")
        elif "--sample" not in args:
            raise ValueError("Select --sample or --live")
        self.xvfb = self.process = self.log = None
        self.socket = self.root / "rune.sock"
        self.request_id = 0

    def __enter__(self):
        try:
            self.start()
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def start(self):
        self.log = (self.root / "window.log").open("w")
        auth = self.root / "Xauthority"
        fields = (b"", b"", b"MIT-MAGIC-COOKIE-1", os.urandom(16))
        auth.write_bytes(b"\xff\xff" + b"".join(len(v).to_bytes(2, "big") + v for v in fields))
        auth.chmod(0o600)
        self.env["XAUTHORITY"] = str(auth)
        screen = f"{self.width+96}x{self.height+96}x24"
        self.xvfb = subprocess.Popen(
            ["Xvfb", "-auth", auth, "-displayfd", "1", "-screen", "0", screen,
             "-dpi", "96", "-nolisten", "tcp", "-noreset"],
            stdout=subprocess.PIPE, stderr=self.log, env=self.env)
        display = self.xvfb.stdout.readline().decode().strip()
        if not display.isdigit():
            self.fail("Xvfb did not allocate a private display")
        self.env["DISPLAY"] = f":{display}"
        self.process = subprocess.Popen(
            [self.binary, *self.args], env=self.env, stdout=self.log, stderr=self.log, cwd=self.root)
        end = time.monotonic() + 20
        while time.monotonic() < end:
            self.wait(0.08)
            try:
                ids = self.x("search", "--onlyvisible", "--pid", self.process.pid).splitlines()
            except subprocess.CalledProcessError:
                continue
            if ids:
                self.wid = ids[-1].decode()
                break
        else:
            self.fail("Saturn did not map its window")
        self.x("windowmove", self.wid, 0, 0, "windowsize", self.wid, self.width, self.height,
               "windowfocus", self.wid, "mousemove", self.width+12, self.height+12)
        self.wait(0.7)

    def fail(self, reason):
        log = (self.root / "window.log").read_text(errors="replace")[-2000:]
        raise RuntimeError(f"{reason}\n{log}")

    def __exit__(self, *_):
        for process in (self.process, self.xvfb):
            if process and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
        if self.log:
            self.log.close()

    def wait(self, seconds=0.4):
        time.sleep(seconds)
        if self.process.poll() is not None:
            self.fail("Saturn exited early")

    def run(self, *args):
        return subprocess.check_output(list(map(str, args)), env=self.env, timeout=16)

    def x(self, *args):
        return self.run("xdotool", *args)

    def click(self, x, y):
        self.x("mousemove", round(x), round(y), "click", 1)
        self.wait()

    def key(self, *keys):
        self.x("key", *keys)
        self.wait()

    def snap(self, path: Path, *, required=False):
        # Geometry and behavior checks run independently of optional screenshots.
        # Tests comparing actual pixels must opt in explicitly.
        if not required and os.environ.get("SATURN_BENCH_SKIP_SNAPSHOTS") == "1":
            return
        self.run("magick", "import", "-silent", "-window", self.wid, "-strip", path)

    def inspect(self, method="tree", **params):
        """Local debug builds only. Pass --inspect-socket <root>/rune.sock in args."""
        self.request_id += 1
        data = {"jsonrpc": "2.0", "id": self.request_id, "method": method, "params": params}
        with socket.socket(socket.AF_UNIX) as conn:
            conn.settimeout(8)
            conn.connect(str(self.socket))
            conn.sendall(json.dumps(data).encode() + b"\n")
            with conn.makefile("rb") as stream:
                response = json.loads(stream.readline())
        if "error" in response:
            raise RuntimeError(response["error"])
        return response["result"]
