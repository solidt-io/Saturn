#!/usr/bin/env python3
"""Build a self-contained Rune web folder without a Node toolchain.

Run from any directory. The sole stdout line is the absolute folder for
SATURN_SPACES_RUNE_UI. Cargo and wasm-bindgen logs go to stderr.
"""

import argparse
import gzip
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MANIFEST = ROOT / "Cargo.toml"
CRATE = "saturn_spaces_client"
BINDGEN = "0.2.129"


def run(*command):
    subprocess.run(command, check=True, stdout=sys.stderr)


def renderer_assets(folder, metadata, target):
    """Use exactly the Rune guest and fonts pinned by this client’s lockfile."""
    manifest = next(
        Path(pkg["manifest_path"]) for pkg in metadata["packages"] if pkg["name"] == "rune-kit-core"
    )
    kit = manifest.parent
    rune = kit.parents[1]
    guest = rune / "tools/mermaid-wasm/Cargo.toml"
    if not guest.is_file():
        raise SystemExit("The pinned Rune checkout must include the tools/mermaid-wasm guest")
    # Keep generated artifacts out of both the immutable Cargo checkout and
    # the main client’s dependency graph. Match Rune’s 64 MiB Worker ceiling.
    guest_target = target / "spaces-mermaid"
    run(
        "cargo",
        "rustc",
        "--release",
        "--locked",
        "--target",
        "wasm32-unknown-unknown",
        "--manifest-path",
        guest,
        "--target-dir",
        guest_target,
        "--",
        "-Clink-arg=--max-memory=67108864",
        f"--remap-path-prefix={rune}=/rune",
    )
    shutil.copyfile(
        guest_target / "wasm32-unknown-unknown/release/mermaid_wasm.wasm",
        folder / "mermaid.wasm",
    )
    (folder / "math").mkdir()
    for name in ("ratex-math.wasm.deflate", "katex-fonts.pack.deflate"):
        shutil.copyfile(kit / "assets/math" / name, folder / "math" / name)
    fonts = ROOT.parents[1] / "prototypes/rune/assets/fonts"
    notices = [
        rune / "LICENSE",
        rune / "THIRD_PARTY_NOTICES.md",
        kit / "assets/math/FONT_NOTICE.txt",
        kit / "assets/math/OFL.txt",
        fonts / "OFL.txt",
        fonts / "DejaVu-LICENSE.txt",
    ]
    (folder / "notices.txt").write_text(
        "\n\n".join(path.read_text(encoding="utf-8") for path in notices), encoding="utf-8"
    )


def build(debug=False):
    path = shutil.which("wasm-bindgen")
    versions = subprocess.check_output([path, "--version"], text=True).split() if path else []
    if versions[-1:] != [BINDGEN]:
        raise SystemExit(
            f"Install the matching CLI with cargo install wasm-bindgen-cli --version {BINDGEN} --locked"
        )
    manifest = ["--locked", "--manifest-path", MANIFEST]
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--format-version",
                "1",
                "--filter-platform",
                "wasm32-unknown-unknown",
                *manifest,
            ],
            text=True,
        )
    )
    target = Path(metadata["target_directory"])
    run(
        "cargo",
        "build",
        *manifest,
        "--lib",
        "--target",
        "wasm32-unknown-unknown",
        *([] if debug else ["--profile", "web"]),
    )
    profile = "debug" if debug else "web"
    wasm = target / "wasm32-unknown-unknown" / profile / f"{CRATE}.wasm"
    output = target / ("spaces-member-debug" if debug else "spaces-member-web")
    with tempfile.TemporaryDirectory(prefix="spaces-web-", dir=target) as temp:
        folder = Path(temp) / "bundle"
        shutil.copytree(ROOT / "web", folder)
        run(
            "wasm-bindgen",
            "--target",
            "web",
            "--out-dir",
            folder,
            "--out-name",
            "spaces",
            "--no-typescript",
            wasm,
        )
        renderer_assets(folder, metadata, target)
        # Keep a raw representation for clients that prohibit content codings.
        for module in (folder / "spaces_bg.wasm", folder / "mermaid.wasm"):
            module.with_suffix(".wasm.gz").write_bytes(
                gzip.compress(module.read_bytes(), compresslevel=5, mtime=0)
            )
        marker = ".saturn-spaces-generated"
        (folder / marker).touch()
        if output.exists():
            if not (output / marker).is_file() or output.is_symlink():
                raise SystemExit(f"Refusing to overwrite an unrelated directory: {output}")
            output.rename(Path(temp) / "previous")
        folder.rename(output)
    print(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--debug", action="store_true", help="use a larger unoptimized module")
    build(parser.parse_args().debug)
