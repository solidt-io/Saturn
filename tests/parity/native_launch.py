#!/usr/bin/env python3
"""Check optimized and debug packaged apps on a private X display using an empty profile."""
import argparse
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "prototypes/rune/bench"))
from native import Window


def check(binary, args):
    with tempfile.TemporaryDirectory(prefix="saturn-native-release-") as directory:
        home = Path(directory)
        with Window(binary, home, args, 1280, 900) as window:
            title = window.x("getwindowname", window.wid).decode().strip()
            if "Saturn" not in title and "Spaces" not in title:
                raise RuntimeError(f"Unexpected title for {binary.name}")
            if window.socket.exists() or (home / "state/token").exists():
                raise RuntimeError(f"{binary.name} unexpectedly started a service")
            print(f"Mapped packaged {binary.name} · {title}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("--spaces", type=Path, help="override path to standalone Spaces binary")
    options = parser.parse_args()
    check(options.bin / "saturn", ["desktop", "--rune", "--sample", "--bundled", "--window-id", "trial"])
    check(options.spaces or options.bin / "saturn-spaces-desktop", [])
