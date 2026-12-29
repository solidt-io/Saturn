#!/usr/bin/env bash
# Build and verify a local ARM64 debug APK. Never install it or use a release key.
set -euo pipefail
cd "$(dirname "$0")/.."
SDK="${ANDROID_HOME:?Set ANDROID_HOME to Android SDK 36}"
NDK="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to an installed NDK}"
BUILD="$SDK/build-tools/${BUILD_TOOLS_VERSION:-36.0.0}"
target=aarch64-linux-android
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../prototypes/rune/target}"
mkdir -p "$CARGO_TARGET_DIR"
CARGO_TARGET_DIR="$(cd "$CARGO_TARGET_DIR" && pwd)"
host=linux-x86_64
if [[ "$(uname)" == Darwin ]]; then host=darwin-x86_64; fi
tools="$NDK/toolchains/llvm/prebuilt/$host/bin"
export CC_aarch64_linux_android="$tools/aarch64-linux-android26-clang"
export AR_aarch64_linux_android="$tools/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
cargo build --locked --target "$target" --lib
rune="$(cargo metadata --format-version 1 --locked --filter-platform "$target" | python3 -c '
import json, pathlib, sys
p = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "rune")
print(pathlib.Path(p["manifest_path"]).parent)
')"
output="$CARGO_TARGET_DIR/saturn-mobile/android"
mkdir -p "$output"
mkdir -p "$output/lib/arm64-v8a"
native="$output/lib/arm64-v8a/libsaturn_mobile.so"
"$tools/llvm-strip" --strip-unneeded "$CARGO_TARGET_DIR/$target/debug/libsaturn_mobile.so" -o "$native"
"$tools/llvm-readelf" -l "$native" | awk '/^  LOAD/ { loads++; if ($NF !~ /^0x(4000|8000|10000)$/) exit 1 } END { if (!loads) exit 1 }'
"$tools/llvm-readelf" -Ws "$native" | grep -w JNI_OnLoad
for method in bind incoming; do
    "$tools/llvm-readelf" -Ws "$native" | grep -w "Java_dev_saturn_mobile_SaturnActivity_$method"
done
key="$output/debug.keystore"
if [[ ! -f "$key" ]]; then
    (umask 077; keytool -genkeypair -noprompt -keystore "$key" -storepass android -keypass android \
        -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 3650 -dname "CN=Saturn Debug")
fi
export ANDROID_NDK_VERSION="${ANDROID_NDK_VERSION:-$(basename "$NDK")}"
# Gradle can leave gaps the size of the old native library in an incremental APK.
rm -f "$output/build/outputs/apk/debug/saturn-mobile-debug.apk"
"${GRADLE:-gradle}" -p android --project-cache-dir "$output/project" --max-workers=3 \
    -PsaturnOutput="$output" -PruneSource="$rune" "$@" assembleDebug
apk="$output/saturn-arm64-debug.apk"
cp "$output/build/outputs/apk/debug/saturn-mobile-debug.apk" "$apk"
"$BUILD/apksigner" verify --verbose "$apk"
"$BUILD/zipalign" -c -P 16 4 "$apk"
"$BUILD/aapt" dump badging "$apk" | grep "^package: name='dev.saturn.mobile'"
printf 'Verified %s\n' "$apk"
