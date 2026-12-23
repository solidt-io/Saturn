#!/usr/bin/env python3
"""Publish a staged Saturn APK to the local daemon without restarting it."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import fcntl

os.umask(0o077)
source = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1] / "target/android-release"
state = Path(os.environ.get("XDG_STATE_HOME") or Path.home()/".local/state") / "saturn"
if os.getenv("SATURN_HOME"):
    state = Path(os.environ["SATURN_HOME"]) / "state"
dest = state / "android"
dest.mkdir(parents=True, exist_ok=True)
with (dest / "publish.lock").open("a") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    release = json.loads((source / "latest.json").read_text())
    code = release["versionCode"]
    if type(code) is not int or not 1 <= code <= 2100000000:
        sys.exit("Invalid version code")
    manifest = dest / "latest.json"
    if manifest.exists() and json.loads(manifest.read_text())["versionCode"] >= code:
        sys.exit("Build number must increase")
    with tempfile.TemporaryDirectory(dir=dest) as stage:
        apk = Path(stage) / "saturn.apk"
        shutil.copyfile(source / "saturn.apk", apk)
        size = apk.stat().st_size
        if not 0 < size <= 256 * 1024**2 or size != release["size"]:
            sys.exit("Incomplete package")
        with apk.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if digest != release["sha256"]:
            sys.exit("Checksum mismatch")
        tmp = Path(stage) / "latest.json"
        tmp.write_text(json.dumps(dict(versionCode=code,sha256=digest,size=size)))
        apk.replace(dest / (digest + ".apk"))
        tmp.replace(manifest)
    print(f"Published build {code} at {dest}")
