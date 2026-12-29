#!/usr/bin/env python3
"""Verify the native Rune window against the split workspace on main.

Requires Python 3, Xvfb, xdotool and ImageMagick 7. Build the debug binary
with cargo build --locked first. Pass --reference to compare an existing
2000 × 1114 desktop capture (the top 7 rows are outside the client area).
"""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import time

from native import Window

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/main-parity"
SIZE = (2548, 1410)
GEOMETRY = {
    # Bounds are in window coordinates, measured before rasterization.
    "rail-slot": (0, 0, 270, 1410),
    "titlebar": (270, 0, 2278, 48),
    "pane-controls": (270, 48, 2278, 41),
    "chat-slot": (270, 89, 1138, 1321),
    "chat-caption": (270, 89, 1138, 31),
    "chat-input": (480, 1284, 715, 59),
    "pane-divider": (1408, 89, 2, 1321),
    "editor-slot": (1410, 89, 1138, 1321),
    "editor-code": (1410, 218, 1138, 1167),
}


def replace(script, code):
    tmp = script.with_suffix(".tmp")
    tmp.write_text(code, encoding="utf-8")
    tmp.replace(script)


def elements(win):
    tree = win.inspect()["tree"]
    return {e["path"].split("/")[-1]: e for e in tree["elements"]}


def wait_for(win, check, what):
    end = time.monotonic() + 10
    while time.monotonic() < end:
        current = elements(win)
        if check(current):
            return current
        win.wait(0.08)
    raise AssertionError(f"Timed out while waiting for {what}")


def near(actual, expected):
    return len(actual) == len(expected) and all(abs(x-y) <= 0.1 for x, y in zip(actual, expected))


def click(win, key):
    x, y, w, h = elements(win)[key]["rect"]
    win.click(x+w/2, y+h/2)


def exercise(binary, out, *, compare_pixels=False):
    with tempfile.TemporaryDirectory(prefix="saturn-rune-") as tmp:
        root = Path(tmp)
        script = root / "ui.rn"
        default = (ROOT / "ui.rn").read_text(encoding="utf-8")
        alternative = (ROOT / "examples/right.rn").read_text(encoding="utf-8")
        focus = (ROOT / "examples/focus.rn").read_text(encoding="utf-8")
        replace(script, "pub fn layout() {")
        args = ["--sample", "--ui", script, "--inspect-socket", root / "rune.sock"]
        with Window(binary, root, args, *SIZE) as win:
            pid = win.process.pid
            tree = wait_for(win, lambda e: "diagnostic" in e and "chat-input" in e,
                            "usable window with a broken script at launch")
            assert "rail-slot" in tree and "editor-code" in tree
            replace(script, default)
            wait_for(win, lambda e: "diagnostic" not in e, "repair after launch")
            win.x("mousemove", 810, 425)  # Hover a message as in the main capture.
            # A resize animation can reach the expected chat bounds one
            # frame before the other elements. Check a single settled frame.
            tree = wait_for(win, lambda e: all(key in e and near(e[key]["rect"], rect)
                                               for key, rect in GEOMETRY.items()),
                            "all workspace bounds to settle")
            assert tree["editor-path"]["text"] == ".gitignore"
            assert "chat-message-wiki-report" in tree and "chat-tool-git-rebase" in tree
            assert "chat-tool-git-push" not in tree
            assert "diagnostic" not in tree
            win.wait(0.35)
            win.snap(out / "rune.png", required=compare_pixels)
            click(win, "chat-input")
            draft = "Keep this draft"
            win.x("type", "--delay", "24", draft)
            wait_for(win, lambda e: e["chat-input"].get("text") == draft, "typing the draft")
            win.x("mousemove", SIZE[0]+16, SIZE[1]+16)
            start = time.monotonic()
            replace(script, alternative)
            tree = wait_for(win, lambda e: near(e["rail-slot"]["rect"], (2208, 0, 340, 1410)),
                            "new Rune layout on the right")
            print(f"Observed changed layout after {1000*(time.monotonic()-start):.0f} ms including polling.")
            assert tree["chat-input"]["text"] == draft
            assert tree["editor-path"]["text"] == ".gitignore"
            assert "script-button-1" in tree
            win.snap(out / "right.png")
            # Focus must survive reparenting. Continue without clicking again.
            win.x("type", "--delay", "24", " here")
            draft += " here"
            wait_for(win, lambda e: e["chat-input"].get("text") == draft, "typing after reload")
            click(win, "script-button-1")
            wait_for(win, lambda e: "dialog-input" in e, "new thread action")
            win.key("Escape")
            for broken in ("pub fn layout() {", default.replace('"split", 50', '"split", 200')):
                replace(script, broken)
                tree = wait_for(win, lambda e: "diagnostic" in e, "bad script feedback")
                assert tree["rail-slot"]["rect"][0] > 2000
                assert tree["chat-input"]["text"] == draft
                replace(script, alternative)
                wait_for(win, lambda e: "diagnostic" not in e, "fixing the script")
            replace(script, focus)
            tree = wait_for(win, lambda e: "rail-slot" not in e and "titlebar" not in e
                            and "script-button-3" in e, "custom header and status line")
            assert tree["chat-input"]["text"] == draft
            assert tree["editor-path"]["text"] == ".gitignore"
            win.wait(0.35)
            win.snap(out / "focus.png")
            script.unlink()  # A confirmed deletion restores the embedded layout.
            tree = wait_for(win, lambda e: "rail-slot" in e and near(e["rail-slot"]["rect"], GEOMETRY["rail-slot"]),
                            "restored layout")
            assert tree["chat-input"]["text"] == draft
            win.key("ctrl+shift+p")
            wait_for(win, lambda e: "palette-search" in e, "command palette")
            win.key("Escape")
            click(win, "close-editor")
            wait_for(win, lambda e: "editor-slot" not in e, "closing editor")
            click(win, "tool-editor")
            wait_for(win, lambda e: "editor-code" in e, "reopening the buffer")
            win.x("mousemove", 1409, 510, "mousedown", 1)
            win.wait(0.12)
            win.x("mousemove", 1630, 510)
            win.wait(0.2)
            win.x("mouseup", 1)
            wait_for(win, lambda e: e["pane-divider"]["rect"][0] > 1550, "resizing panes")
            assert win.process.poll() is None and win.process.pid == pid
            print(f"Verified the native Rune UI window in one process (pid {pid}).")


def compare(reference, actual):
    """Report differences, including text antialiasing. Never modify the reference."""
    magick = lambda *args: subprocess.check_output(["magick", *args])
    if magick("identify", "-format", "%wx%h", reference) != b"2000x1114":
        raise ValueError("Expected the 2000 x 1114 main capture")
    before = magick(reference, "-crop", "2000x1107+0+7", "+repage", "-depth", "8", "rgb:-")
    after = magick(actual, "-resize", "2000x1107!", "-depth", "8", "rgb:-")
    assert len(before) == len(after) == 2000 * 1107 * 3

    def metrics(x, y, right, bottom):
        total = count = close = 0
        for row in range(y, bottom):
            for i in range((row*2000+x)*3, (row*2000+right)*3, 3):
                r = abs(before[i]-after[i])
                g = abs(before[i+1]-after[i+1])
                b = abs(before[i+2]-after[i+2])
                total += r+g+b
                close += max(r, g, b) <= 3
                count += 1
        return dict(meanAbsoluteChannelError=round(total/(3*count), 4),
                    percentOfPixelsWithinThreeLevels=round(100*close/count, 3))

    return {
        "client": metrics(0, 0, 2000, 1107),
        "sidebar": metrics(0, 0, 212, 1107),
        "header": metrics(212, 0, 2000, 70),
        "chat": metrics(212, 70, 1106, 1107),
        "editor": metrics(1107, 70, 2000, 1107),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/saturn-rune-demo")
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--output", type=Path, default=OUT)
    options = parser.parse_args()
    out = options.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    exercise(options.binary, out, compare_pixels=bool(options.reference))
    if options.reference:
        metrics = compare(options.reference, out / "rune.png")
        print(json.dumps(metrics, indent=2))
        (out / "metrics.json").write_text(json.dumps(metrics, indent=2) + "\n")
        # A low overall error alone could hide a missing rail or inactive tab.
        for region, threshold in {"client": 3.2, "sidebar": 5.2, "header": 4.2,
                                  "chat": 5.0, "editor": 1.5}.items():
            if metrics[region]["meanAbsoluteChannelError"] > threshold:
                raise AssertionError(f"{region} differs from main, see {out / 'rune.png'}")


if __name__ == "__main__":
    main()
