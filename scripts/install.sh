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

# Everything is built before anything is replaced, so a failed build leaves the running install as it was.
# On NixOS the binaries come from the flake, linked so a garbage collection keeps them and their libraries.
rm -rf "$dest/webview-libs" "$dest/app.new" "$dest/ui.new"
if [ -n "$nixos" ]; then
  nix build "$repo#saturn" --out-link "$dest/app.new"
else
  cargo build --release -p saturn-daemon -p saturn-cli -p saturn-desktop --target-dir "$repo/target/release-install"
  mkdir -p "$dest/app.new/bin"
  cp target/release-install/release/{saturnd,saturn,saturn-desktop} "$dest/app.new/bin/"
fi
cp -a packages/desktop/dist "$dest/ui.new"

# The last install stays as app.prev and ui.prev, for `saturn update --rollback`. Nix keeps a store path
# alive through the name of the link it made, so on NixOS each link is made by nix build, not moved.
rm -rf "$dest/app.prev" "$dest/ui.prev" "$dest/app.prev.json"
if [ -n "$nixos" ]; then
  [ -L "$dest/app" ] && { nix build "$(readlink "$dest/app")" --out-link "$dest/app.prev" || true; }
  rm -rf "$dest/app"
  nix build "$(readlink "$dest/app.new")" --out-link "$dest/app"
  rm "$dest/app.new"
else
  [ -e "$dest/app" ] && mv "$dest/app" "$dest/app.prev"
  mv "$dest/app.new" "$dest/app"
fi
[ -e "$dest/app.json" ] && mv "$dest/app.json" "$dest/app.prev.json"
[ -e "$dest/ui" ] && mv "$dest/ui" "$dest/ui.prev"
mv "$dest/ui.new" "$dest/ui"

# saturnd reads this to say which build it runs, when it runs from $dest/app/bin.
commit=$(git -C "$repo" rev-parse HEAD 2>/dev/null || true)
if [ -n "$commit" ]; then
  time=$(git -C "$repo" log -1 --format=%ct HEAD)
  dirty=$([ -n "$(git -C "$repo" status --porcelain --untracked-files=no)" ] && echo true || echo false)
  ref=${SATURN_UPDATE_REF:-$(git -C "$repo" symbolic-ref --short -q HEAD || echo "$commit")}
  printf '{"commit":"%s","time":%s,"dirty":%s,"ref":"%s"}\n' "$commit" "$time" "$dirty" "$ref" >"$dest/app.json"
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
  echo "saturnd keeps running the old build; 'systemctl --user restart saturnd' switches, and brings running terminals back."
elif curl -fsS --max-time 1 "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
  systemctl --user enable saturnd
  echo "A saturnd outside systemd is on port $port; the service takes over from the next login."
else
  systemctl --user enable --now saturnd
fi

case ":$PATH:" in *":$bin:"*) ;; *) echo "Add $bin to PATH to use the saturn command." ;; esac
echo "Installed: saturn-desktop (or Saturn in the app menu), saturn, saturnd.service"
