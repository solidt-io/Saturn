#!/usr/bin/env python3
"""Tiny PTY helper: JSON lines on stdin/stdout, a real terminal for the child."""
import base64
import fcntl
import json
import os
import pty
import select
import signal
import struct
import sys
import termios


def send(payload):
    sys.stdout.write(json.dumps(payload, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def set_size(fd, cols, rows):
    packed = struct.pack("HHHH", max(1, rows), max(1, cols), 0, 0)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, packed)


def main():
    cwd = sys.argv[1]
    cols = int(sys.argv[2])
    rows = int(sys.argv[3])
    command = sys.argv[4:]
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execvp(command[0], command)
    set_size(fd, cols, rows)
    stdin_fd = sys.stdin.fileno()
    flags = fcntl.fcntl(stdin_fd, fcntl.F_GETFL)
    fcntl.fcntl(stdin_fd, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    buf = b""
    while True:
        ready, _, _ = select.select([fd, stdin_fd], [], [])
        if fd in ready:
            try:
                data = os.read(fd, 8192)
            except OSError:
                data = b""
            if not data:
                break
            send({"t": "o", "d": base64.b64encode(data).decode("ascii")})
        if stdin_fd in ready:
            chunk = os.read(stdin_fd, 8192)
            if not chunk:
                break
            buf += chunk
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                if not line:
                    continue
                msg = json.loads(line)
                kind = msg.get("t")
                if kind == "i":
                    os.write(fd, base64.b64decode(msg.get("d", "")))
                elif kind == "r":
                    set_size(fd, int(msg.get("cols", cols)), int(msg.get("rows", rows)))
                elif kind == "k":
                    os.kill(pid, signal.SIGTERM)
    try:
        os.kill(pid, signal.SIGTERM)
    except OSError:
        pass
    _, status = os.waitpid(pid, 0)
    code = os.waitstatus_to_exitcode(status) if hasattr(os, "waitstatus_to_exitcode") else (status >> 8)
    send({"t": "x", "code": code})


if __name__ == "__main__":
    main()
