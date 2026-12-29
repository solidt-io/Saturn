#!/bin/sh
# Launch the Anomaly Rune UI desktop from a checkout. Script changes are
# loaded by the window, so starting it again does not require Cargo.
set -eu
project=$(CDPATH= cd -- "$(dirname -- "$0")/../prototypes/rune" && pwd)
target=${SATURN_RUNE_TARGET_DIR:-"$project/target"}
profile=release
rebuild=no
while [ "$#" -gt 0 ]; do
    case "$1" in
        --build) rebuild=yes ;;
        --debug) profile=dev ;;
        *) break ;;
    esac
    shift
done
directory=$profile
if [ "$profile" = dev ]; then directory=debug; fi
binary="$target/$directory/saturn-rune-demo"
if [ ! -x "$binary" ] || [ "$rebuild" = yes ]; then
    cargo build --manifest-path "$project/Cargo.toml" --locked --profile "$profile" \
        --target-dir "$target" --bin saturn-rune-demo
fi
exec "$binary" "$@"
