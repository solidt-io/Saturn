"""Run through scripts/test-desktop.sh --browser in the isolated Xvfb desktop."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from subprocess import check_output
from sys import argv
from threading import Thread
from time import monotonic, sleep

if len(argv) != 2 or not argv[1].isdigit():
    raise SystemExit("Run scripts/test-desktop.sh --browser")

seen = set()


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        if self.path == "/download":
            self.send_header("Content-Disposition", "attachment; filename=saturn-smoke.txt")
            self.send_header("Content-Type", "application/octet-stream")
            self.end_headers()
            self.wfile.write(b"saturn-test")
            return
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if self.path.startswith("/seen/"):
            seen.add(self.path)
            return
        self.wfile.write(b"""<title>Saturn test</title>
            <body style="margin:0">
            <button style="width:100%;height:100vh" onclick="location.href='/clicked'">Click</button>
            <script>
              const prior = localStorage.getItem('test');
              localStorage.setItem('test', 'yes');
              if (!window.saturnHost && typeof window.__saturnPick === 'function')
                fetch('/seen' + location.pathname + '/' + prior);
            </script>""")


def wait_for(check, description):
    deadline = monotonic() + 8
    while not check():
        if monotonic() > deadline:
            raise RuntimeError(f"Timed out waiting for {description}. Observed {seen}")
        sleep(0.1)


def x(*args):
    return check_output(["xdotool", *args], text=True, timeout=5).strip()


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site:
    Thread(target=site.serve_forever, daemon=True).start()
    window = x("search", "--onlyvisible", "--all", "--pid", argv[1], "--name", "^Saturn$").splitlines()[0]
    x("windowfocus", "--sync", window)

    def visit(path):
        sleep(0.5)
        x("type", "--delay", "15", f"http://127.0.0.1:{site.server_port}/{path}")
        x("key", "Return")

    def click_page():
        x("mousemove", "--window", window, "1190", "410", "click", "1")

    sleep(1)
    x("key", "ctrl+shift+o")
    visit("first")
    wait_for(lambda: "/seen/first/null" in seen, "a fresh browser page")
    click_page()
    wait_for(lambda: "/seen/clicked/yes" in seen, "navigation by click")
    x("key", "ctrl+l")
    visit("second")
    wait_for(lambda: "/seen/second/yes" in seen, "address shortcut")
    x("key", "ctrl+shift+o")
    sleep(0.8)
    x("key", "ctrl+shift+o")
    visit("reopened")
    wait_for(lambda: "/seen/reopened/yes" in seen, "storage after reopening")
    click_page()
    sleep(0.7)
    x("key", "ctrl+l")
    visit("download")
    file = Path.home() / "Downloads" / "saturn-smoke.txt"
    wait_for(lambda: file.is_file() and file.read_bytes() == b"saturn-test", "download")
    print("Native browser navigation, storage, host isolation and download passed")
