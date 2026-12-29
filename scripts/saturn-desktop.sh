#!/bin/sh
# Installed by scripts/install.sh. Keep the systemd service when switching
# the desktop to a GitHub Release or the native Rune client.
set -eu
dest="${SATURN_HOME:+$SATURN_HOME/data}"
dest="${dest:-${XDG_DATA_HOME:-$HOME/.local/share}/saturn}"
config_dir="${SATURN_HOME:+$SATURN_HOME/config}"
config_dir="${config_dir:-${XDG_CONFIG_HOME:-$HOME/.config}/saturn}"
pref=""
if [ -f "$config_dir/desktop-client" ]; then
  pref=$(tr -d '[:space:]' < "$config_dir/desktop-client" 2>/dev/null || true)
fi
if [ "${SATURN_LEGACY:-}" != 1 ] && [ -x "$dest/app/bin/saturn" ] && [ -x "$dest/app/bin/saturn-rune" ]; then
  if [ ! -x "$dest/app/bin/saturn-desktop" ] || [ "$pref" = rune ]; then
    if [ -z "${SATURN_URL:-}" ]; then
      systemctl --user start saturnd.service >/dev/null 2>&1 || true
    fi
    exec "$dest/app/bin/saturn" desktop --rune "$@"
  fi
fi
image="$dest/desktop/Saturn.AppImage"
if [ -x "$image" ] && [ "${SATURN_NATIVE:-}" != 1 ]; then
  unset ELECTRON_RUN_AS_NODE
  if [ -z "${SATURN_URL:-}" ]; then
    config="$config_dir/config.toml"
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
