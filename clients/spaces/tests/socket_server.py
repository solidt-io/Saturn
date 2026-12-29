#!/usr/bin/env python3
"""A complete, isolated Spaces origin over HTTP on a Unix domain socket."""
import argparse
import contextlib
import http.client
import json
from pathlib import Path
import socket
import stat
import subprocess
import tempfile
import time


class Local(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("localhost", timeout=5)
        self.path = str(path)

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)


def request(sock, route, payload=None, key=None, expected=200):
    headers = {"Content-Type": "application/json"}
    if key:
        headers["Authorization"] = "Bearer " + key
    with contextlib.closing(Local(sock)) as client:
        if payload is None:
            client.request("GET", route)
        else:
            client.request("POST", route, json.dumps(payload), headers)
        response = client.getresponse()
        assert response.status == expected, (route, response.status)
        if payload is not None and expected == 200:
            assert response.headers["Cache-Control"] == "no-store"
            return json.load(response)
        return response.read()


@contextlib.contextmanager
def serve(cmd, sock):
    process = subprocess.Popen([*cmd, "serve", f"unix:{sock}"], stderr=subprocess.PIPE)
    try:
        until = time.monotonic() + 6
        while process.poll() is None and time.monotonic() < until:
            try:
                if request(sock, "/health") == b"ok":
                    break
            except (FileNotFoundError, ConnectionRefusedError):
                time.sleep(0.03)
        else:
            raise RuntimeError("The Unix listener did not become ready")
        assert stat.S_IMODE(sock.stat().st_mode) == 0o600
        yield
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
                raise
        process.stderr.close()
    assert process.returncode == 0, process.returncode


def exercise(binary, root):
    sock = root / "team.sock"
    cmd = [binary, "--data", root / "data"]
    subprocess.run([*cmd, "init", "Orbit"], check=True)
    key = subprocess.check_output([*cmd, "invite", "Alice"], text=True).strip()

    def refused(path):
        result = subprocess.run([*cmd, "serve", f"unix:{path}"], cwd=root,
                                timeout=5, capture_output=True)
        assert result.returncode != 0

    refused("relative.sock")
    sock.write_bytes(b"untouched")
    refused(sock)
    assert sock.read_bytes() == b"untouched"
    sock.unlink()
    with serve(cmd, sock):
        refused(sock)
        assert b'<canvas id="saturn-spaces"' in request(sock, "/")
        request(sock, "/rpc", {}, key, 404)
        request(sock, "/hub/issues", {"action": "list"}, expected=401)
        issue = dict(id=0, version=0, title="Publish", body="", stage="ready",
                     labels=[], assignee="Alice")
        task = request(sock, "/hub/issues", dict(action="save", issue=issue), key)["issues"][0]
        page = dict(id=0, version=0, task=str(task["id"]), title="Notes", body="A draft", parent=None)
        request(sock, "/hub/docs", dict(action="save", page=page), key)
    assert not sock.exists()
    with serve(cmd, sock):
        pages = request(sock, "/hub/docs", {"action": "list"}, key)["pages"]
        assert pages[0]["task"] == page["task"] and pages[0]["title"] == "Notes"
        subprocess.run([*cmd, "revoke", "Alice"], check=True)
        request(sock, "/hub/docs", {"action": "list"}, key, 401)
        sock.unlink()
        sock.write_bytes(b"replacement")
    assert sock.read_bytes() == b"replacement"
    print("PASS  Unix socket isolation, web bundle, membership, linked data, safe restart and shutdown")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spaces", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as root:
        exercise(args.spaces.resolve(strict=True), Path(root).resolve())
