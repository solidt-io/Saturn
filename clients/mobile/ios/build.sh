#!/usr/bin/env bash
# Package through the same pinned Rune revision as the Rust renderer.
set -euo pipefail
cd "$(dirname "$0")/.."
mode="${1:-sim}"
case "$mode" in
    sim) target=aarch64-apple-ios-sim ;;
    device) target=aarch64-apple-ios ;;
    *) echo 'Expected sim or device' >&2; exit 2 ;;
esac
export IPHONEOS_DEPLOYMENT_TARGET=15.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../prototypes/rune/target}"
if ! command -v xcrun >/dev/null; then
    echo 'Xcode with the iOS SDK is required to link this app.' >&2
    exit 1
fi
cargo build --locked --target "$target" --bin saturn-mobile
tool="$(cargo metadata --locked --format-version 1 --filter-platform "$target" | python3 -c '
import pathlib, json, sys
p = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "rune")
print(pathlib.Path(p["manifest_path"]).parents[2] / "scripts" / "ios-app")
')"
signing=()
if [[ "$mode" == device ]]; then
    signing=(--sign "${IOS_SIGN_IDENTITY:?Set the development signing identity}"
        --provisioning-profile "${IOS_PROFILE:?Set the matching mobileprovision file}"
        --entitlements "$PWD/ios/Saturn.entitlements")
fi
bash "$tool" --manifest-path "$PWD/Cargo.toml" --package saturn-mobile \
    --name Saturn --bin saturn-mobile --target "$mode" --bundle-id dev.saturn.mobile \
    --binary "$CARGO_TARGET_DIR/$target/debug/saturn-mobile" \
    --info-plist "$PWD/ios/Info.plist" --out "$CARGO_TARGET_DIR/saturn-mobile/ios/$mode" \
    "${signing[@]}"
