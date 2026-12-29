#!/usr/bin/env python3
"""Build a native preview archive. Neither service installation nor publication runs here."""
from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DESKTOP = ROOT / "prototypes/rune"
SPACES = ROOT / "clients/spaces"


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def build(mode):
    profile = ["--release"] if mode == "release" else []
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).absolute()
    graphical = Path(os.environ.get("SATURN_RUNE_TARGET_DIR", DESKTOP / "target")).absolute()
    for path, output, flags in (
        (ROOT, target, ["-p", "saturn-cli", "-p", "saturn-daemon"]),
        (DESKTOP, graphical, ["--bin", "saturn-rune-demo"]),
        (SPACES, graphical, ["--bin", "saturn-spaces-desktop"]),
    ):
        subprocess.run(["cargo", "build", "--locked", "--manifest-path", path / "Cargo.toml",
                        "--target-dir", output, *profile, *flags], cwd=ROOT, check=True)
    return {
        "bin/saturn": target / mode / "saturn",
        "bin/saturnd": target / mode / "saturnd",
        "bin/saturn-rune": graphical / mode / "saturn-rune-demo",
        "bin/saturn-spaces-desktop": graphical / mode / "saturn-spaces-desktop",
    }


def release_tag(version):
    number = r"(?:0|[1-9][0-9]*)"
    base = rf"{number}\.{number}\.{number}"
    if re.fullmatch(base, version):
        return "stable", f"v{version}"
    if re.fullmatch(rf"{base}-nightly\.[1-9][0-9]{{7}}\.{number}", version):
        return "nightly", f"nightly-v{version}"
    raise ValueError("Expected MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-nightly.YYYYMMDD.N")


def package(stage, binaries, mode, version=None):
    files = {
        **binaries,
        "install.py": ROOT / "packaging/native/install.py",
        "README.md": ROOT / "packaging/native/README.md",
        "LICENSE": ROOT / "LICENSE",
        "LICENSE-T3": ROOT / "LICENSE-T3",
        "licenses/OFL.txt": DESKTOP / "assets/fonts/OFL.txt",
        "licenses/DejaVu.txt": DESKTOP / "assets/fonts/DejaVu-LICENSE.txt",
        **{
            f"licenses/rune/{name}": DESKTOP / "assets/fonts/rune" / name
            for name in ("LICENSE", "THIRD_PARTY_NOTICES.md", "FONT_NOTICE.txt", "OFL.txt")
        },
        "examples/ui.rn": DESKTOP / "ui.rn",
        "examples/init.rn": ROOT / "examples/rune/init.rn",
    }
    for name, original in files.items():
        target = stage / name
        target.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(original, target)
        target.chmod(0o755 if name.startswith("bin/") else 0o644)
    version = version or tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    channel, _ = release_tag(version)
    metadata = {
        "format": 2,
        "version": version,
        "channel": channel,
        "os": platform.system().lower(),
        "arch": platform.machine(),
        "profile": mode,
        "files": {name: digest(stage / name) for name in files},
    }
    manifest = stage / "manifest.json"
    manifest.write_text(json.dumps(metadata, sort_keys=True, indent=2) + "\n")
    subprocess.run(["python3", stage / "install.py", "--verify"], check=True)
    with tempfile.TemporaryDirectory() as home:
        result = subprocess.check_output(
            [stage / "bin/saturn", "desktop", "--status"],
            env={**os.environ, "SATURN_HOME": home},
        )
        if json.loads(result)["rune"] != str(stage / "bin/saturn-rune"):
            raise ValueError("The included CLI cannot find its desktop")


def archive(stage, destination, name):
    # Stable archive metadata makes repeated packaging of identical binaries reproducible.
    with destination.open("wb") as stream, gzip.GzipFile(
        filename="", mode="wb", fileobj=stream, compresslevel=4, mtime=0
    ) as compressed, tarfile.open(fileobj=compressed, mode="w|") as tar:
        for path in sorted(stage.rglob("*")):
            if not path.is_file():
                continue
            entry = tar.gettarinfo(path, arcname=f"{name}/{path.relative_to(stage)}")
            entry.mtime = entry.uid = entry.gid = 0
            entry.uname = entry.gname = ""
            with path.open("rb") as data:
                tar.addfile(entry, data)


def sign_update(stage, archive_file, key):
    """Sign the exact version, platform, channel, archive and manifest together."""
    with (stage / "manifest.json").open() as stream:
        manifest = json.load(stream)
    channel, tag = release_tag(manifest["version"])
    if manifest["channel"] != channel:
        raise ValueError("Manifest and release channels disagree")
    descriptor = archive_file.with_name(archive_file.name + ".update.json")
    signature = descriptor.with_name(descriptor.name + ".sig")
    descriptor.write_text(json.dumps({
        "format": 1, "tag": tag, "channel": channel, "version": manifest["version"],
        "os": manifest["os"], "arch": manifest["arch"], "profile": manifest["profile"],
        "file": archive_file.name, "bytes": archive_file.stat().st_size,
        "sha256": digest(archive_file), "manifest": digest(stage / "manifest.json"),
    }, indent=2, sort_keys=True) + "\n")
    public = subprocess.check_output(
        ["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"], stdin=subprocess.DEVNULL
    )
    if len(public) != 44 or public[:-32] != bytes.fromhex("302a300506032b6570032100"):
        raise ValueError("Native releases require an Ed25519 key")
    subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key,
                    "-in", descriptor, "-out", signature], stdin=subprocess.DEVNULL, check=True)
    subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-inkey", key,
                    "-in", descriptor, "-sigfile", signature], stdin=subprocess.DEVNULL, check=True)
    print(f"Desktop verification key {public[-32:].hex()}")
    print(f"Review release {tag} before publishing")
    return [descriptor, signature]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--debug", action="store_true", help="local smoke test without release optimization")
    parser.add_argument("--out", type=Path, default=ROOT / "target/native")
    parser.add_argument("--version", help="stable or nightly version for the package manifest")
    parser.add_argument("--sign-key", type=Path, help="local Ed25519 PEM key for optional update metadata")
    args = parser.parse_args()
    if args.version is not None:
        release_tag(args.version)
    mode = "debug" if args.debug else "release"
    name = f"saturn-native-{platform.system().lower()}-{platform.machine()}-{mode}"
    output = args.out.resolve()
    output.mkdir(parents=True, exist_ok=True)
    binaries = build(mode)
    with tempfile.TemporaryDirectory(dir=output, prefix=".native-") as location:
        temp = Path(location)
        stage = temp / "app"
        package(stage, binaries, mode, args.version)
        package_file = temp / f"{name}.tar.gz"
        archive(stage, package_file, name)
        checksum = temp / f"{package_file.name}.sha256"
        checksum.write_text(f"{digest(package_file)}  {package_file.name}\n")
        signed = sign_update(stage, package_file, args.sign_key) if args.sign_key else []
        for file in [package_file, checksum, *signed]:
            os.replace(file, output / file.name)
            print(output / file.name)


if __name__ == "__main__":
    main()
