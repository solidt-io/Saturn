#!/usr/bin/env python3
"""Stage a trusted native Saturn archive alongside the shipping installation."""
from __future__ import annotations

import argparse
from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
import platform
import re
import shutil
import stat
import subprocess
import tempfile
from pathlib import Path


def data_root():
    if root := os.getenv("SATURN_HOME"):
        return Path(root) / "data" / "native"
    xdg = Path(os.getenv("XDG_DATA_HOME", ""))
    base = xdg if xdg.is_absolute() else Path.home() / ".local/share"
    return base / "saturn/native"


def sha256(file):
    digest = hashlib.sha256()
    with file.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify(source):
    metadata = source / "manifest.json"
    if metadata.is_symlink() or not metadata.is_file():
        raise ValueError("Missing native manifest")
    manifest = json.loads(metadata.read_text())
    if (manifest["format"] not in (1, 2) or manifest["os"] != platform.system().lower()
            or manifest["arch"] != platform.machine()):
        raise ValueError("This native package targets a different host")
    files = manifest["files"]
    required = {"bin/saturn", "bin/saturnd", "bin/saturn-rune", "install.py"}
    if manifest["format"] >= 2:
        required.add("bin/saturn-spaces-desktop")
    if not required.issubset(files):
        raise ValueError("Incomplete native package")
    for item, digest in files.items():
        relative = Path(item)
        if relative.is_absolute() or ".." in relative.parts or str(relative) != item:
            raise ValueError("Invalid manifest entry")
        file = source / relative
        if not file.is_file() or file.resolve() != source.resolve() / relative or sha256(file) != digest:
            raise ValueError(f"Native package verification failed for {item}")
        if item.startswith("bin/") and not file.stat().st_mode & stat.S_IXUSR:
            raise ValueError(f"Missing executable permission for {item}")
    return sha256(metadata), files


def release(root, key):
    if not isinstance(key, str) or not re.fullmatch(r"[a-f0-9]{64}", key):
        raise ValueError("Invalid release identity")
    return root / "releases" / key


def selected(root, name):
    pointer = root / name
    if not pointer.is_symlink():
        if pointer.exists():
            raise ValueError(f"Refusing to overwrite {pointer}")
        return None
    target = os.readlink(pointer)
    key = Path(target).name
    if target != str(release(root, key).relative_to(root)):
        raise ValueError(f"Unexpected {name} link")
    return key


def set_pointer(root, name, key):
    """Replace one link atomically without following or writing through it."""
    selected(root, name)
    if key is None:
        (root / name).unlink(missing_ok=True)
        return
    with tempfile.TemporaryDirectory(dir=root, prefix=".link-") as work:
        staged = Path(work) / name
        staged.symlink_to(release(root, key).relative_to(root))
        os.replace(staged, root / name)


def recover(root):
    # Shared with the Rust desktop, including the lock and the exact journal fields.
    journal = root / ".switch.json"
    if journal.is_symlink():
        raise ValueError("Invalid native activation journal")
    if not journal.exists():
        return
    if not journal.is_file() or journal.stat().st_size > 1024:
        raise ValueError("Invalid native activation journal")
    recorded = json.loads(journal.read_text())
    old, previous, target = recorded["current"], recorded["previous"], recorded["target"]
    for key in [old, previous, target]:
        if key is not None:
            release(root, key)
    active = selected(root, "current")
    backup = selected(root, "previous")
    if active == old and backup in (old, previous):
        if backup != previous:
            set_pointer(root, "previous", previous)
    elif active != target or backup != old:
        raise ValueError("Native releases changed during recovery")
    journal.unlink()


@contextmanager
def locked(root):
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    if root.is_symlink() or (root / "releases").is_symlink():
        raise ValueError("Native release directories cannot be links")
    fd = os.open(root / ".switch.lock", os.O_CREAT | os.O_WRONLY | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        recover(root)
        yield
    finally:
        os.close(fd)


def activate(root, key):
    current = selected(root, "current")
    if current == key:
        return
    previous = selected(root, "previous")
    journal = root / ".switch.json"
    with tempfile.TemporaryDirectory(dir=root, prefix=".prepare-") as work:
        record = Path(work) / "switch"
        record.write_text(json.dumps({"current": current, "previous": previous, "target": key}))
        os.replace(record, journal)
    try:
        set_pointer(root, "previous", current)
        set_pointer(root, "current", key)
    except (OSError, ValueError):
        recover(root)
        raise
    journal.unlink()


def install(source, root):
    key, files = verify(source)
    with locked(root):
        stage(source, root, key, files)


def stage(source, root, key, files):
    destination = release(root, key)
    destination.parent.mkdir(parents=True, exist_ok=True)
    if not destination.exists():
        with tempfile.TemporaryDirectory(dir=root, prefix=".stage-") as work:
            for name in [*files, "manifest.json"]:
                target = Path(work) / name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source / name, target)
                target.chmod(0o700 if name.startswith("bin/") else 0o600)
            if verify(Path(work))[0] != key:
                raise ValueError("Native package changed during staging")
            os.rename(work, destination)
    if destination.is_symlink() or verify(destination)[0] != key:
        raise ValueError("Invalid installed release")
    activate(root, key)


def rollback(root):
    with locked(root):
        key = selected(root, "previous")
        if key is None:
            raise ValueError("No previous native release")
        target = release(root, key)
        if target.is_symlink() or verify(target)[0] != key:
            raise ValueError("Previous native release failed verification")
        activate(root, key)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_mutually_exclusive_group()
    actions.add_argument("--rollback", action="store_true", help="restore the previous native build")
    actions.add_argument("--verify", action="store_true", help="verify this archive directory only")
    parser.add_argument("--select", action="store_true", help="make Rune the default for saturn desktop")
    args = parser.parse_args()
    source = Path(__file__).resolve().parent
    os.umask(0o077)
    if args.verify:
        print(verify(source)[0])
        return
    root = data_root()
    if args.rollback:
        rollback(root)
    else:
        install(source, root)
    binary = root / "current/bin/saturn"
    if args.select:
        subprocess.run([binary, "desktop", "--set-default", "rune"], check=True)
    print(binary)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Saturn installation failed. {error}")
