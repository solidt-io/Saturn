#!/usr/bin/env bash
# Installs Saturn from this checkout for the current user on Linux: the desktop app, the `saturn` CLI,
# a saturnd user service and a menu entry. Run it again after pulling to update.
# Pass --native to install the Rust/Rune native client without Bun or WebKitGTK,
# or --native-package DIR to install a verified prebuilt native archive directory.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
[ "$(uname -s)" = Linux ] || { echo "scripts/install.sh is for Linux" >&2; exit 1; }
nixos=$(grep -qs '^ID=nixos$' /etc/os-release && echo 1 || true)

mode=""
native_pkg=""
orig_args=("$@")
while [ "$#" -gt 0 ]; do
  case "$1" in
    --native)
      [ -z "$mode" ] || { echo "Choose one install mode" >&2; exit 2; }
      mode="native"
      ;;
    --legacy)
      [ -z "$mode" ] || { echo "Choose one install mode" >&2; exit 2; }
      mode="legacy"
      ;;
    --native-package)
      [ -z "$mode" ] || { echo "Choose one install mode" >&2; exit 2; }
      [ "$#" -ge 2 ] || { echo "--native-package requires a directory" >&2; exit 2; }
      mode="native-package"
      native_pkg="$2"
      shift
      ;;
    *)
      echo "Usage: scripts/install.sh [--legacy | --native | --native-package DIR]" >&2
      exit 2
      ;;
  esac
  shift
done

data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=${SATURN_HOME:+$SATURN_HOME/data}
dest=${dest:-$data/saturn}
bin=$HOME/.local/bin
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user

# Preserve an existing native-only installation during automatic updates.
if [ -z "$mode" ]; then
  if [ -n "${SATURN_UPDATE_REF:-}" ] && [ -x "$dest/app/bin/saturn-rune" ] && [ ! -x "$dest/app/bin/saturn-desktop" ]; then
    mode="native"
  else
    mode="legacy"
  fi
fi

if [ "$mode" = "legacy" ]; then
  if { ! command -v bun >/dev/null || { [ -z "$nixos" ] && ! command -v cargo >/dev/null; }; } && command -v nix >/dev/null && [ -z "${IN_NIX_SHELL:-}" ]; then
    exec nix develop "$repo" -c "$repo/scripts/install.sh" "${orig_args[@]}"
  fi
  command -v bun >/dev/null || { echo "Building Saturn's UI needs Bun 1.4 or newer: https://bun.sh" >&2; exit 1; }
  if [ -z "$nixos" ]; then
    command -v cargo >/dev/null || { echo "Building Saturn needs Rust (cargo): https://rustup.rs" >&2; exit 1; }
    pkg-config --exists webkit2gtk-4.1 libsoup-3.0 2>/dev/null ||
      { echo "Building Saturn needs the WebKitGTK 4.1 and libsoup 3 development packages (webkit2gtk-4.1 in pkg-config)" >&2; exit 1; }
  fi
elif [ "$mode" = "native" ]; then
  if [ -z "$nixos" ]; then
    command -v cargo >/dev/null || { echo "Building Saturn needs Rust (cargo): https://rustup.rs" >&2; exit 1; }
  fi
elif [ "$mode" = "native-package" ]; then
  [ -d "$native_pkg" ] || { echo "Native package directory not found: $native_pkg" >&2; exit 1; }
  [ -f "$native_pkg/manifest.json" ] && [ ! -L "$native_pkg/manifest.json" ] || { echo "Missing manifest.json in $native_pkg" >&2; exit 1; }
  command -v python3 >/dev/null || { echo "Verifying a native package requires python3" >&2; exit 1; }
  python3 -B - "$repo/packaging/native/install.py" "$native_pkg" <<'PY'
import importlib.util, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location("install", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.verify(Path(sys.argv[2]))
PY
fi

cd "$repo"
if [ "$mode" = "legacy" ]; then
  bun install --frozen-lockfile
  (cd packages/desktop && bunx --bun vite build)
fi

mkdir -p "$dest" "$bin" "$units" "$data/applications"

# Everything is built or verified before anything is replaced, so a failed build leaves the running install as it was.
# On NixOS the binaries come from the flake, linked so a garbage collection keeps them and their libraries.
rm -rf "$dest/webview-libs" "$dest/app.new" "$dest/ui.new"
if [ "$mode" = "native-package" ]; then
  mkdir -p "$dest/app.new/bin"
  for item in saturn saturnd saturn-rune saturn-spaces-desktop; do
    if [ -f "$native_pkg/bin/$item" ]; then
      install -m 755 "$native_pkg/bin/$item" "$dest/app.new/bin/$item"
    fi
  done
  cp "$native_pkg/manifest.json" "$dest/app.new/manifest.json"
  if [ -d "$native_pkg/licenses" ]; then
    cp -a "$native_pkg/licenses" "$dest/app.new/licenses"
  fi
elif [ "$mode" = "native" ]; then
  if [ -n "$nixos" ]; then
    nix build "$repo#saturn-native" --out-link "$dest/app.new"
  else
    cargo build --release --locked -p saturn-daemon -p saturn-cli --target-dir "$repo/target/release-install"
    cargo build --release --locked --manifest-path "$repo/prototypes/rune/Cargo.toml" --bin saturn-rune-demo --target-dir "$repo/target/release-install-rune"
    cargo build --release --locked --manifest-path "$repo/clients/spaces/Cargo.toml" --bin saturn-spaces-desktop --target-dir "$repo/target/release-install-rune"
    mkdir -p "$dest/app.new/bin"
    cp "$repo/target/release-install/release/"{saturnd,saturn} "$dest/app.new/bin/"
    cp "$repo/target/release-install-rune/release/saturn-rune-demo" "$dest/app.new/bin/saturn-rune"
    cp "$repo/target/release-install-rune/release/saturn-spaces-desktop" "$dest/app.new/bin/saturn-spaces-desktop"
  fi
else
  if [ -n "$nixos" ]; then
    nix build "$repo#saturn" --out-link "$dest/app.new"
  else
    cargo build --release -p saturn-daemon -p saturn-cli -p saturn-desktop --target-dir "$repo/target/release-install"
    mkdir -p "$dest/app.new/bin"
    cp target/release-install/release/{saturnd,saturn,saturn-desktop} "$dest/app.new/bin/"
  fi
  cp -a packages/desktop/dist "$dest/ui.new"
fi

# The last install stays as app.prev and ui.prev, for `saturn update --rollback`. Nix keeps a store path
# alive through the name of the link it made, so on NixOS each link is made by nix build, not moved.
rm -rf "$dest/app.prev" "$dest/ui.prev" "$dest/app.prev.json"
if [ -n "$nixos" ] && [ "$mode" != "native-package" ]; then
  [ -L "$dest/app" ] && { nix build "$(readlink "$dest/app")" --out-link "$dest/app.prev" || true; }
  rm -rf "$dest/app"
  nix build "$(readlink "$dest/app.new")" --out-link "$dest/app"
  rm "$dest/app.new"
else
  if [ -e "$dest/app" ] || [ -L "$dest/app" ]; then
    mv "$dest/app" "$dest/app.prev"
  fi
  mv "$dest/app.new" "$dest/app"
fi
[ -e "$dest/app.json" ] && mv "$dest/app.json" "$dest/app.prev.json"
[ -e "$dest/ui" ] && mv "$dest/ui" "$dest/ui.prev"
if [ -d "$dest/ui.new" ]; then
  mv "$dest/ui.new" "$dest/ui"
fi

# saturnd reads this to say which build it runs, when it runs from $dest/app/bin.
if [ "$mode" = "native-package" ]; then
  python3 -B - "$native_pkg/manifest.json" "$dest/app.json" "${SATURN_UPDATE_REF:-}" <<'PY'
import hashlib, json, sys, time
from pathlib import Path
manifest_path, out_path, ref = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
raw = manifest_path.read_bytes()
meta = json.loads(raw)
commit = meta.get("commit") or meta.get("version") or hashlib.sha256(raw).hexdigest()[:12]
channel = ref or meta.get("channel") or ""
ts = int(meta.get("time") or time.time())
out_path.write_text(json.dumps({"commit": commit, "time": ts, "dirty": False, "ref": channel}) + "\n")
PY
else
  commit=$(git -C "$repo" rev-parse HEAD 2>/dev/null || true)
  if [ -n "$commit" ]; then
    time=$(git -C "$repo" log -1 --format=%ct HEAD)
    dirty=$([ -n "$(git -C "$repo" status --porcelain --untracked-files=no)" ] && echo true || echo false)
    ref=${SATURN_UPDATE_REF:-$(git -C "$repo" symbolic-ref --short -q HEAD || echo "$commit")}
    printf '{"commit":"%s","time":%s,"dirty":%s,"ref":"%s"}\n' "$commit" "$time" "$dirty" "$ref" >"$dest/app.json"
  fi
fi

cat >"$bin/saturn" <<EOF
#!/bin/sh
exec "$dest/app/bin/saturn" "\$@"
EOF
install -m 755 "$repo/scripts/saturn-desktop.sh" "$bin/saturn-desktop"
chmod +x "$bin/saturn" "$bin/saturn-desktop"

cat >"$data/applications/saturn.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Saturn
Comment=Terminal-first workspace for coding agents
Exec=$bin/saturn-desktop
Terminal=false
StartupWMClass=saturn
Categories=Development;
EOF

# The user manager's PATH leaves out ~/.local/bin, where agent CLIs such as claude often live.
# KillMode=mixed: on a stop only saturnd gets SIGTERM, so it notes which terminals were live before they go and
# brings them back when it starts again.
cat >"$units/saturnd.service" <<EOF
[Unit]
Description=Saturn daemon

[Service]
ExecStart=/bin/sh -c 'PATH="$bin:\$\$PATH" exec "$dest/app/bin/saturnd"'
KillMode=mixed
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
EOF

config=${SATURN_HOME:+$SATURN_HOME/config}
config=${config:-${XDG_CONFIG_HOME:-$HOME/.config}/saturn}/config.toml
port=$(awk '/^\[/{d=($0=="[daemon]")} d&&/^port *=/{gsub(/[^0-9]/,"");print;exit}' "$config" 2>/dev/null || true)
port=${port:-7317}
systemctl --user daemon-reload
if systemctl --user is-active --quiet saturnd; then
  systemctl --user enable saturnd
  echo "saturnd keeps running the old build; 'systemctl --user restart saturnd' switches, and brings running terminals back."
elif curl -fsS --max-time 1 "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
  systemctl --user enable saturnd
  echo "A saturnd outside systemd is on port $port; the service takes over from the next login."
else
  systemctl --user enable --now saturnd
fi

case ":$PATH:" in *":$bin:"*) ;; *) echo "Add $bin to PATH to use the saturn command." ;; esac
echo "Installed: saturn-desktop (or Saturn in the app menu), saturn, saturnd.service"
