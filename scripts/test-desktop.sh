#!/usr/bin/env bash
# Linux smoke test for the native window, bundled renderer and IPC bridge.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside-display ]]; then
  exec dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" bash scripts/test-desktop.sh --inside-display "$@"
fi

bin="${CARGO_TARGET_DIR:-target}/debug"
test -s packages/desktop/dist/index.html
root=$(mktemp -d)
cleanup() {
  for pid in ${app:-} ${server:-}; do
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  rm -rf -- "$root"
}
trap cleanup EXIT
unset SATURN_DEV_URL SATURN_UI SATURN_TOKEN
export HOME="$root" SATURN_HOME="$root/saturn" XDG_RUNTIME_DIR="$root/runtime"
export XDG_CONFIG_HOME="$root/config" XDG_CACHE_HOME="$root/cache" XDG_DATA_HOME="$root/data"
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1
mkdir -m 700 "$XDG_RUNTIME_DIR"

"$bin/saturnd" --host 127.0.0.1 --port 0 >"$root/log" 2>&1 &
server=$!
for ((i=0; i<100; i++)); do
  kill -0 "$server"
  if grep -q 'listening on 127.0.0.1:' "$root/log"; then break; fi
  sleep .1
done
port=$(sed -nE 's/.*listening on 127.0.0.1:([0-9]+).*/\1/p' "$root/log" | head -1)
test -n "$port"
SATURN_URL="ws://127.0.0.1:$port" SATURN_TOKEN="$(cat "$SATURN_HOME/state/token")" "$bin/saturn-desktop" &
app=$!
# Only the renderer initiates this connection. The native host alone can
# create a window even when the bundled assets are missing or fail to load.
connected() {
  grep -qE "0100007F:$(printf '%04X' "$port") [0-9A-F:]+ 01 " /proc/net/tcp
}
for ((i=0; i<100; i++)); do
  kill -0 "$app"
  if connected; then
    sleep 1
    xwininfo -root -tree | grep -E '"Saturn".*[0-9]{3,}x[0-9]{3,}'
    connected
    echo "Native window connected to isolated daemon"
    if [[ ${2:-} == --browser ]]; then
      python3 scripts/test-browser.py "$app"
    fi
    exit 0
  fi
  sleep .2
done
echo "Saturn did not connect to its test daemon" >&2
exit 1
