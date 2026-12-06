#!/usr/bin/env bash
set -euo pipefail

# GlideSend Android APK Builder (Dioxus 0.7 + 16 KB Page Alignment + Auto-Wired Zero-Copy Bridge)
# Note: Gradle `assembleRelease` without a release signingConfig outputs `app-release-unsigned.apk`.
# To install on a device, either pass signing env vars (`ANDROID_KEYSTORE_PATH`, `ANDROID_KEY_ALIAS`,
# `ANDROID_KEYSTORE_PASS`) to sign automatically via `apksigner`, or build debug (`assembleDebug`).
# A signed release APK is copied to dist/android/GlideSend-<version>-android-<abi>.apk.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR/crates/glidesend-app"

export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384"

# dx regenerates its Gradle files on every bundle but keeps any other file in the project, so the
# Kotlin copied in by an earlier run would be compiled against dx's fresh (unpatched) build
# files. Start from a clean generated project each time.
DX_ANDROID_DIR="$ROOT_DIR/target/dx/glidesend-app/release/android"
rm -rf "$DX_ANDROID_DIR"

# Gradle on JDK 21 where it is installed: Android lint fails on JDK 25's four-part version
# ("25.0.5.1", in lintVitalAnalyzeRelease). GLIDESEND_JAVA_HOME picks another.
if [[ -n "${GLIDESEND_JAVA_HOME:-}" ]]; then
  export JAVA_HOME="$GLIDESEND_JAVA_HOME"
elif JDK21="$(/usr/libexec/java_home -v 21 2>/dev/null)"; then
  export JAVA_HOME="$JDK21"
fi

echo "[1/3] Generating Dioxus 0.7 Android project & compiling arm64-v8a Rust library..."
dx bundle --platform android --release --no-default-features --features mobile

MANIFEST_PATH="$(
  find "$DX_ANDROID_DIR" \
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
  : "${ANDROID_KEYSTORE_PASS:?set ANDROID_KEYSTORE_PASS to the keystore password}"
  SDK_DIR="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
  BUILD_TOOLS="$(ls -d "$SDK_DIR"/build-tools/* 2>/dev/null | sort -V | tail -n 1)"
  if [[ -z "$BUILD_TOOLS" || ! -x "$BUILD_TOOLS/apksigner" || ! -x "$BUILD_TOOLS/zipalign" ]]; then
    echo "ERROR: no Android build-tools with zipalign and apksigner under $SDK_DIR/build-tools" >&2
    exit 1
  fi
  SIGNED_APK="${UNSIGNED_APK%-unsigned.apk}-signed.apk"
  # -P 16 page-aligns uncompressed native libraries to 16 KB (build-tools 35+); `-p` would only
  # align them to 4 KB. The trailing 4 aligns every other uncompressed entry.
  "$BUILD_TOOLS/zipalign" -f -P 16 4 "$UNSIGNED_APK" "$SIGNED_APK.aligned"
  # `env:` reads the password from the environment, so it never shows up in the process list.
  "$BUILD_TOOLS/apksigner" sign \
    --ks "$ANDROID_KEYSTORE_PATH" \
    --ks-key-alias "${ANDROID_KEY_ALIAS:-glidesend}" \
    --ks-pass env:ANDROID_KEYSTORE_PASS \
    --out "$SIGNED_APK" \
    "$SIGNED_APK.aligned"
  rm -f "$SIGNED_APK.aligned"
  "$BUILD_TOOLS/apksigner" verify "$SIGNED_APK"

  VERSION="$(sed -n 's/.*versionName *= *"\(.*\)".*/\1/p' "$SRC_MAIN_DIR/../../build.gradle.kts" | head -n 1)"
  # Named as LocalSend names its releases: GlideSend-<version>-android-<abi>.apk, the ABI as
  # LocalSend writes it (arm64-v8a -> arm64v8, armeabi-v7a -> arm32v7, x86_64 -> x64).
  ABIS="$(unzip -Z1 "$SIGNED_APK" | sed -n 's|^lib/\([^/]*\)/.*|\1|p' | sort -u \
    | sed -e 's/^arm64-v8a$/arm64v8/' -e 's/^armeabi-v7a$/arm32v7/' -e 's/^x86_64$/x64/' | paste -sd+ -)"
  DIST_DIR="$ROOT_DIR/dist/android"
  mkdir -p "$DIST_DIR"
  DIST_APK="$DIST_DIR/GlideSend-${VERSION:-unknown}-android-${ABIS:-universal}.apk"
  cp "$SIGNED_APK" "$DIST_APK"
  echo "Signed APK ready: $DIST_APK"
else
  if [[ -n "${UNSIGNED_APK:-}" ]]; then
    echo "NOTE: no ANDROID_KEYSTORE_PATH set, so the release APK is unsigned and will not install." >&2
  fi
  find "$GRADLE_ROOT" -path "*/outputs/apk/*" -name "*.apk" -print
fi
