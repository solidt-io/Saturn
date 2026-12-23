#!/usr/bin/env bash
# Build and stage a privately signed, self-hosted Android release. Does not publish it.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
root=$PWD
keys=${SATURN_ANDROID_KEYS:-${XDG_CONFIG_HOME:-$HOME/.config}/saturn-android}
tools="${ANDROID_HOME:?Run in the mobile dev shell}/build-tools/37.0.0"
out="$root/target/android-release"
code=${SATURN_ANDROID_CODE:-$(($(date +%s) - 1577836800))}
[[ "$code" =~ ^[1-9][0-9]{0,9}$ ]] && ((code<=2100000000)) || exit 2
mkdir -p "$keys" "$out"
if [[ ! -e "$keys/release.p12" && ! -e "$keys/password" ]]; then
  head -c 48 /dev/urandom | base64 > "$keys/password"
  keytool -genkeypair -alias saturn -keyalg RSA -keysize 3072 -validity 12000 \
    -dname "CN=Saturn Android" -storetype PKCS12 -keystore "$keys/release.p12" \
    -storepass:file "$keys/password"
fi
test -s "$keys/password" && test -s "$keys/release.p12" || { echo "Restore the original signing key and password." >&2; exit 1; }
scratch=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
cat >"$scratch/version.gradle" <<EOF
allprojects { project ->
  project.plugins.withId("com.android.application") {
    project.androidComponents.finalizeDsl { dsl -> dsl.defaultConfig.versionCode = $code }
  }
}
EOF
cd packages/mobile
export NODE_ENV=production
if [[ ! -x android/gradlew ]]; then node node_modules/expo/bin/cli prebuild --platform android --no-install; fi
cd android
./gradlew :app:assembleRelease -I "$scratch/version.gradle" -PreactNativeArchitectures=arm64-v8a --max-workers=3 "$@"
apk="$scratch/saturn.apk"
"$tools/apksigner" sign --ks "$keys/release.p12" --ks-pass "file:$keys/password" --ks-key-alias saturn \
  --out "$apk" app/build/outputs/apk/release/app-release.apk
"$tools/apksigner" verify --verbose --print-certs "$apk"
"$tools/aapt" dump badging "$apk" >"$scratch/info"
grep -F "package: name='dev.saturn.mobile' versionCode='$code'" "$scratch/info"
hash=$(sha256sum "$apk" | cut -d' ' -f1)
printf '{"versionCode":%s,"sha256":"%s","size":%s}\n' "$code" "$hash" "$(stat -c %s "$apk")" >"$scratch/latest.json"
mv "$apk" "$out/$hash.apk"
ln -sf "$hash.apk" "$out/saturn.apk"
mv "$scratch/latest.json" "$out/latest.json"
echo "Staged build $code in $out"
