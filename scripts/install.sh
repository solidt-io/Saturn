#!/usr/bin/env bash
# Installs Saturn from this checkout for the current user on Linux: the desktop app, the `saturn` CLI,
# a saturnd user service and a menu entry. Run it again after pulling to update.
# Everything runs from ~/.local/share/saturn afterwards; Bun is only needed here, to build the UI.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
[ "$(uname -s)" = Linux ] || { echo "scripts/install.sh is for Linux" >&2; exit 1; }
nixos=$(grep -qs '^ID=nixos$' /etc/os-release && echo 1 || true)
if { ! command -v bun >/dev/null || { [ -z "$nixos" ] && ! command -v cargo >/dev/null; }; } && command -v nix >/dev/null && [ -z "${IN_NIX_SHELL:-}" ]; then
  exec nix develop "$repo" -c "$repo/scripts/install.sh" "$@"
fi
command -v bun >/dev/null || { echo "Building Saturn's UI needs Bun 1.4 or newer: https://bun.sh" >&2; exit 1; }
if [ -z "$nixos" ]; then
  command -v cargo >/dev/null || { echo "Building Saturn needs Rust (cargo): https://rustup.rs" >&2; exit 1; }
  pkg-config --exists webkit2gtk-4.1 libsoup-3.0 2>/dev/null ||
    { echo "Building Saturn needs the WebKitGTK 4.1 and libsoup 3 development packages (webkit2gtk-4.1 in pkg-config)" >&2; exit 1; }
fi

data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=$data/saturn
bin=$HOME/.local/bin
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user

cd "$repo"
bun install --frozen-lockfile
(cd packages/desktop && bunx --bun vite build)

mkdir -p "$dest" "$bin" "$units" "$data/applications"
rm -rf "$dest/ui.new"
cp -a packages/desktop/dist "$dest/ui.new"
rm -rf "$dest/ui"
mv "$dest/ui.new" "$dest/ui"

# On NixOS the binaries come from the flake, linked so a garbage collection keeps them and their libraries.
rm -rf "$dest/webview-libs"
if [ -n "$nixos" ]; then
  rm -rf "$dest/app"
  nix build "$repo#saturn" --out-link "$dest/app"
else
  cargo build --release -p saturn-daemon -p saturn-cli -p saturn-desktop --target-dir "$repo/target/release-install"
  rm -rf "$dest/app.new" "$dest/app"
  mkdir -p "$dest/app.new/bin"
  cp target/release-install/release/{saturnd,saturn,saturn-desktop} "$dest/app.new/bin/"
  mv "$dest/app.new" "$dest/app"
fi

cat >"$bin/saturn" <<EOF
#!/bin/sh
exec "$dest/app/bin/saturn" "\$@"
EOF
cat >"$bin/saturn-desktop" <<EOF
#!/bin/sh
export SATURN_UI="$dest/ui"
exec "$dest/app/bin/saturn-desktop" "\$@"
EOF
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
  echo "saturnd keeps running the old build; 'systemctl --user restart saturnd' switches, and ends running sessions."
elif curl -fsS --max-time 1 "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
  systemctl --user enable saturnd
  echo "A saturnd outside systemd is on port $port; the service takes over from the next login."
else
  systemctl --user enable --now saturnd
fi

case ":$PATH:" in *":$bin:"*) ;; *) echo "Add $bin to PATH to use the saturn command." ;; esac
echo "Installed: saturn-desktop (or Saturn in the app menu), saturn, saturnd.service"
