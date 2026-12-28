#!/bin/sh
# Installed by scripts/install.sh. Keep the systemd service when switching
# the desktop to a GitHub Release. Remove Saturn.AppImage to use WebKit again.
set -eu
dest="${XDG_DATA_HOME:-$HOME/.local/share}/saturn"
image="$dest/desktop/Saturn.AppImage"
if [ -x "$image" ] && [ "${SATURN_NATIVE:-}" != 1 ]; then
  unset ELECTRON_RUN_AS_NODE
  if [ -z "${SATURN_URL:-}" ]; then
    config="${XDG_CONFIG_HOME:-$HOME/.config}/saturn/config.toml"
    if [ -n "${SATURN_HOME:-}" ]; then config="$SATURN_HOME/config/config.toml"; fi
    port=$(awk -F= '
      /^[[:space:]]*\[/ { daemon = $0 ~ /^[[:space:]]*\[daemon\]/ }
      daemon && $1 ~ /^[[:space:]]*port[[:space:]]*$/ {
        sub(/#.*/, "", $2); gsub(/[[:space:]]/, "", $2); print $2; exit
      }' "$config" 2>/dev/null || true)
    export SATURN_LOCAL_PORT="${port:-7317}"
    systemctl --user start saturnd.service
  fi
  if grep -qs '^ID=nixos$' /etc/os-release && command -v appimage-run >/dev/null 2>&1; then
    exec appimage-run "$image" "$@"
  fi
  exec "$image" "$@"
fi
export SATURN_UI="$dest/ui"
exec "$dest/app/bin/saturn-desktop" "$@"
