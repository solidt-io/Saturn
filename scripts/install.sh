#!/usr/bin/env bash
# Installs Saturn (TypeScript/Bun daemon + CLI + Electron desktop) for the current user on Linux:
# installs `saturn`, `saturnd`, `saturn-desktop`, a systemd user service, and a desktop entry.
# Run it again after pulling to update (called automatically by `saturn update --apply`).
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
[ "$(uname -s)" = Linux ] || { echo "scripts/install.sh is for Linux" >&2; exit 1; }

find_tool() {
  local name=$1
  if command -v "$name" >/dev/null 2>&1; then
    command -v "$name"
    return 0
  fi
  local hit
  hit=$(ls -d /nix/store/*-"$name"-*/bin/"$name" /nix/store/*-"$name"/bin/"$name" 2>/dev/null | sort -V | tail -n 1 || true)
  [ -n "$hit" ] && echo "$hit"
}

bun_bin=$(find_tool bun || true)
[ -n "$bun_bin" ] || { echo "Saturn needs Bun 1.4 or newer: https://bun.sh" >&2; exit 1; }
export PATH="$(dirname "$bun_bin"):$PATH"

data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=${SATURN_HOME:+$SATURN_HOME/data}
dest=${dest:-$data/saturn}
bin=$HOME/.local/bin
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user

cd "$repo"
bun install --frozen-lockfile
bun run build
if [ "${SATURN_SKIP_SMOKE:-0}" != "1" ]; then
  bun --filter @saturn/desktop smoke
fi

mkdir -p "$dest" "$bin" "$units" "$data/applications"

# Build into .new before swapping so a failed install never breaks the running app.
rm -rf "$dest/app.new" "$dest/ui.new"
mkdir -p "$dest/app.new/bin" "$dest/app.new/packages/desktop"

cp -a package.json bun.lock tsconfig.base.json LICENSE "$dest/app.new/"
cp -a packages/daemon packages/cli packages/protocol "$dest/app.new/packages/"
cp -a packages/desktop/package.json packages/desktop/dist packages/desktop/dist-electron packages/desktop/electron "$dest/app.new/packages/desktop/"
cp -a node_modules "$dest/app.new/node_modules"
cp -a packages/desktop/dist "$dest/ui.new"

electron_bin=$(find_tool electron || true)
electron_bin=${electron_bin:-electron}

extra_path=""
for tool in ffmpeg grim slurp wf-recorder; do
  t=$(find_tool "$tool" || true)
  if [ -n "$t" ]; then
    extra_path="${extra_path:+$extra_path:}$(dirname "$t")"
  fi
done
bun_dir=$(dirname "$bun_bin")
runtime_path="$bun_dir${extra_path:+:$extra_path}"

cat >"$dest/app.new/bin/saturnd" <<EOF
#!/bin/sh
export PATH="$runtime_path:\$PATH"
exec "$bun_bin" "$dest/app/packages/daemon/src/main.ts" "\$@"
EOF

cat >"$dest/app.new/bin/saturn" <<EOF
#!/bin/sh
export PATH="$runtime_path:\$PATH"
exec "$bun_bin" "$dest/app/packages/cli/src/main.ts" "\$@"
EOF

cat >"$dest/app.new/bin/saturn-desktop" <<EOF
#!/bin/sh
unset ELECTRON_RUN_AS_NODE
export PATH="$runtime_path:\$PATH"
exec "$electron_bin" "$dest/app/packages/desktop/dist-electron/main.cjs" "\$@"
EOF

chmod +x "$dest/app.new/bin/saturnd" "$dest/app.new/bin/saturn" "$dest/app.new/bin/saturn-desktop"

# Keep the previous install as app.prev / ui.prev for `saturn update --rollback`.
rm -rf "$dest/app.prev" "$dest/ui.prev" "$dest/app.prev.json"
[ -e "$dest/app" ] || [ -L "$dest/app" ] && mv "$dest/app" "$dest/app.prev"
mv "$dest/app.new" "$dest/app"
[ -e "$dest/app.json" ] && mv "$dest/app.json" "$dest/app.prev.json"
[ -e "$dest/ui" ] && mv "$dest/ui" "$dest/ui.prev"
mv "$dest/ui.new" "$dest/ui"

commit=$(git -C "$repo" rev-parse HEAD 2>/dev/null || true)
if [ -n "$commit" ]; then
  time=$(git -C "$repo" log -1 --format=%ct HEAD)
  dirty=$([ -n "$(git -C "$repo" status --porcelain --untracked-files=normal)" ] && echo true || echo false)
  ref=${SATURN_UPDATE_REF:-$(git -C "$repo" symbolic-ref --short -q HEAD || echo "$commit")}
  bun -e 'const [commit,time,dirty,ref] = process.argv.slice(1); console.log(JSON.stringify({commit,time:Number(time),dirty:dirty==="true",ref}))' "$commit" "$time" "$dirty" "$ref" >"$dest/app.json"
fi

cat >"$bin/saturn" <<EOF
#!/bin/sh
exec "$dest/app/bin/saturn" "\$@"
EOF
cat >"$bin/saturn-desktop" <<EOF
#!/bin/sh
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

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload || true
  if systemctl --user is-active --quiet saturnd; then
    systemctl --user enable saturnd || true
    [ -n "${SATURN_UPDATE_REF:-}" ] || echo "saturnd keeps running the old build; 'systemctl --user restart saturnd' switches."
  else
    systemctl --user enable --now saturnd || true
  fi
fi

case ":$PATH:" in *":$bin:"*) ;; *) echo "Add $bin to PATH to use the saturn command." ;; esac
echo "Installed: saturn-desktop (or Saturn in the app menu), saturn, saturnd.service"
