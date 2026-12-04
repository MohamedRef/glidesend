#!/usr/bin/env bash
set -euo pipefail

# GlideSend Android APK Builder (Dioxus 0.7 + 16 KB Page Alignment + Auto-Wired Zero-Copy Bridge)
# Note: Gradle `assembleRelease` without a release signingConfig outputs `app-release-unsigned.apk`.
# To install on a device, either pass signing env vars (`ANDROID_KEYSTORE_PATH`, `ANDROID_KEY_ALIAS`,
# `ANDROID_KEYSTORE_PASS`) to sign automatically via `apksigner`, or build debug (`assembleDebug`).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR/crates/glidesend-app"

export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384"

echo "[1/3] Generating Dioxus 0.7 Android project & compiling arm64-v8a Rust library..."
dx bundle --platform android --release --no-default-features --features mobile

MANIFEST_PATH="$(
  find "$ROOT_DIR/target/dx" \
    -path "*/build/*" -prune -o \
    -path "*/src/main/AndroidManifest.xml" -print | head -n 1
)"

if [[ -z "${MANIFEST_PATH:-}" || ! -f "$MANIFEST_PATH" ]]; then
  echo "ERROR: Could not locate generated */src/main/AndroidManifest.xml under target/dx" >&2
  exit 1
fi

SRC_MAIN_DIR="$(dirname "$MANIFEST_PATH")"

# Walk up parent directories from src/main until we find the Gradle wrapper (`gradlew`).
GRADLE_ROOT="$SRC_MAIN_DIR"
while [[ "$GRADLE_ROOT" != "/" && ! -f "$GRADLE_ROOT/gradlew" ]]; do
  GRADLE_ROOT="$(dirname "$GRADLE_ROOT")"
done

if [[ ! -f "$GRADLE_ROOT/gradlew" ]]; then
  echo "ERROR: Could not locate ./gradlew above $SRC_MAIN_DIR" >&2
  exit 1
fi

echo "[2/3] Auto-patching MainActivity.kt, AndroidManifest.xml & ZeroCopyPickerBridge..."
python3 "$ROOT_DIR/scripts/patch_android_project.py" "$ROOT_DIR" "$SRC_MAIN_DIR"

GRADLE_TASK="${GLIDESEND_GRADLE_TASK:-assembleRelease}"
echo "[3/3] Running ./gradlew $GRADLE_TASK in $GRADLE_ROOT..."
(cd "$GRADLE_ROOT" && ./gradlew "$GRADLE_TASK")

UNSIGNED_APK="$(find "$GRADLE_ROOT" -path "*/outputs/apk/*" -name "*-unsigned.apk" | head -n 1)"
if [[ -n "${UNSIGNED_APK:-}" && -n "${ANDROID_KEYSTORE_PATH:-}" ]]; then
  SIGNED_APK="${UNSIGNED_APK%-unsigned.apk}-signed.apk"
  zipalign -f -p 4 "$UNSIGNED_APK" "$SIGNED_APK.aligned"
  apksigner sign \
    --ks "$ANDROID_KEYSTORE_PATH" \
    --ks-key-alias "${ANDROID_KEY_ALIAS:-glidesend}" \
    --ks-pass "pass:${ANDROID_KEYSTORE_PASS}" \
    --out "$SIGNED_APK" \
    "$SIGNED_APK.aligned"
  rm -f "$SIGNED_APK.aligned"
  echo "Signed APK ready: $SIGNED_APK"
else
  find "$GRADLE_ROOT" -path "*/outputs/apk/*" -name "*.apk" -print
fi
