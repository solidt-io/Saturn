#!/usr/bin/env bash
# Installs Saturn from this checkout for the current user on Linux: the desktop app, the `saturn` CLI,
# a saturnd user service and a menu entry. Run it again after pulling to update.
# saturnd and the CLI run this checkout's source, so the checkout has to stay where it is.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
[ "$(uname -s)" = Linux ] || { echo "scripts/install.sh is for Linux" >&2; exit 1; }
if ! command -v bun >/dev/null && command -v nix >/dev/null && [ -z "${IN_NIX_SHELL:-}" ]; then
  exec nix develop "$repo" -c "$repo/scripts/install.sh" "$@"
fi
command -v bun >/dev/null || { echo "Saturn needs Bun 1.4 or newer: https://bun.sh" >&2; exit 1; }

data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=$data/saturn
bin=$HOME/.local/bin
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
arch=$(uname -m | sed 's/^x86_64$/x64/; s/^aarch64$/arm64/')

cd "$repo"
bun install --frozen-lockfile
bun run build

mkdir -p "$dest" "$bin" "$units" "$data/applications"
rm -rf "$dest/app.new"
cp -a "packages/desktop/build/dev-linux-$arch/Saturn-dev" "$dest/app.new"
rm -rf "$dest/app"
mv "$dest/app.new" "$dest/app"

# NixOS has no system WebKitGTK; nix-ld runs Electrobun's binaries, and this keeps the libraries they load.
libs=
if grep -qs '^ID=nixos$' /etc/os-release; then
  nix build "$repo#webview-libs" --out-link "$dest/webview-libs"
  libs="export LD_LIBRARY_PATH=\"$dest/webview-libs/lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}\"
export XDG_DATA_DIRS=\"$dest/webview-libs/schemas:\${XDG_DATA_DIRS:-/usr/local/share:/usr/share}\""
fi

cat >"$bin/saturn" <<EOF
#!/bin/sh
exec "$dest/app/bin/bun" "$repo/packages/daemon/src/cli.ts" "\$@"
EOF
# WebKitGTK's DMA-BUF renderer can't allocate buffers on NVIDIA's driver, and the window stays blank.
cat >"$bin/saturn-desktop" <<EOF
#!/bin/sh
$libs
[ -e /proc/driver/nvidia/version ] && export WEBKIT_DISABLE_DMABUF_RENDERER=\${WEBKIT_DISABLE_DMABUF_RENDERER:-1}
exec "$dest/app/bin/launcher" "\$@"
EOF
chmod +x "$bin/saturn" "$bin/saturn-desktop"

cat >"$data/applications/saturn.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Saturn
Comment=Terminal-first workspace for coding agents
Exec=$bin/saturn-desktop
Terminal=false
StartupWMClass=Saturn-dev
Categories=Development;
EOF

# The user manager's PATH leaves out ~/.local/bin, where agent CLIs such as claude often live.
cat >"$units/saturnd.service" <<EOF
[Unit]
Description=Saturn daemon

[Service]
ExecStart=/bin/sh -c 'PATH="$bin:\$\$PATH" exec "$dest/app/bin/bun" "$repo/packages/daemon/src/main.ts"'
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
EOF

port=$(bun -e 'import { loadConfig } from "./packages/daemon/src/config.ts"; import { paths } from "./packages/daemon/src/paths.ts"; console.log(loadConfig(paths().config).port)')
systemctl --user daemon-reload
if systemctl --user is-active --quiet saturnd; then
  systemctl --user enable saturnd
  echo "saturnd keeps running the old code; 'systemctl --user restart saturnd' switches, and ends running sessions."
elif curl -fsS --max-time 1 "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
  systemctl --user enable saturnd
  echo "A saturnd outside systemd is on port $port; the service takes over from the next login."
else
  systemctl --user enable --now saturnd
fi

case ":$PATH:" in *":$bin:"*) ;; *) echo "Add $bin to PATH to use the saturn command." ;; esac
echo "Installed: saturn-desktop (or Saturn in the app menu), saturn, saturnd.service"
