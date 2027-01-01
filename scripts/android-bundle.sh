#!/usr/bin/env bash
set -euo pipefail

# Build GlideSend for Android from Cargo and Gradle sources.
# Note: Gradle `assembleRelease` without a release signingConfig outputs `app-release-unsigned.apk`.
# To install on a device, either pass signing env vars (`ANDROID_KEYSTORE_PATH`, `ANDROID_KEY_ALIAS`,
# `ANDROID_KEYSTORE_PASS`) to sign automatically via `apksigner`, or build debug (`assembleDebug`).
# A signed release APK is copied to dist/android/GlideSend-<version>-android-<abi>.apk.
# GLIDESEND_ANDROID_ABI picks the processor: arm64-v8a (the default), armeabi-v7a for 32-bit
# phones, or x86_64.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# Prefer JDK 21 where macOS can locate it. On Linux, use the configured JAVA_HOME.
if [[ -n "${GLIDESEND_JAVA_HOME:-}" ]]; then
  export JAVA_HOME="$GLIDESEND_JAVA_HOME"
elif [[ "$(uname -s)" == Darwin ]] && JDK21="$(/usr/libexec/java_home -v 21 2>/dev/null)"; then
  export JAVA_HOME="$JDK21"
fi

GRADLE_ROOT="$ROOT_DIR/target/android"
SRC_MAIN_DIR="$GRADLE_ROOT/app/src/main"
export WRY_ANDROID_PACKAGE=dev.dioxus.main
export WRY_ANDROID_LIBRARY=main
export WRY_ANDROID_KOTLIN_FILES_OUT_DIR="$SRC_MAIN_DIR/kotlin/dev/dioxus/main"
mkdir -p "$GRADLE_ROOT"
cp -R android/gradle/. "$GRADLE_ROOT/"

VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"$/\1/p' Cargo.toml)"
sed "s/@version@/$VERSION/" android/gradle/app/build.gradle.kts > "$GRADLE_ROOT/app/build.gradle.kts"

ABI="${GLIDESEND_ANDROID_ABI:-arm64-v8a}"
case "$ABI" in
  arm64-v8a) RUST_TARGET=aarch64-linux-android ;;
  armeabi-v7a) RUST_TARGET=armv7-linux-androideabi ;;
  x86_64) RUST_TARGET=x86_64-linux-android ;;
  *) echo "ERROR: GLIDESEND_ANDROID_ABI must be arm64-v8a, armeabi-v7a or x86_64" >&2; exit 1 ;;
esac
echo "[1/3] Compiling the $ABI Android library and generating Wry's Kotlin bindings"
# The folders a build ran in stay out of the library: Rust writes source paths into panic messages,
# and the cargo folder ($CARGO_HOME) or the checkout differ between machines. With both renamed
# to fixed names, F-Droid's build matches the APK built here byte for byte (a reproducible build),
# so F-Droid can ship the APK signed with our key. Neither path may hold a space.
CARGO_HOME_DIR="$(cd "${CARGO_HOME:-$HOME/.cargo}" && pwd)"
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384 --remap-path-prefix=$CARGO_HOME_DIR=/cargo --remap-path-prefix=$ROOT_DIR=/glidesend"
# Use a stable target directory so source and generated bindings share a consistent location.
export CARGO_TARGET_DIR="$ROOT_DIR/target"
cargo ndk --target "$ABI" --platform 24 build --locked --release -p glidesend-app \
  --no-default-features --features mobile --lib
# One processor per APK: a library left from an earlier build for another one goes.
rm -rf "$SRC_MAIN_DIR/jniLibs"
NATIVE_DIR="$SRC_MAIN_DIR/jniLibs/$ABI"
mkdir -p "$NATIVE_DIR"
cp "$CARGO_TARGET_DIR/$RUST_TARGET/release/libglidesend_app.so" "$NATIVE_DIR/libmain.so"

echo "[2/3] Adding GlideSend's Android resources and Kotlin bridge"
python3 "$ROOT_DIR/scripts/patch_android_project.py" "$ROOT_DIR" "$SRC_MAIN_DIR" "$ABI"

GRADLE_TASK="${GLIDESEND_GRADLE_TASK:-assembleRelease}"
# Gradle: GLIDESEND_GRADLE, else `gradle` on the PATH (CI installs it), else the newest one a
# Gradle wrapper already unpacked under ~/.gradle (as the old dx-generated project did).
GRADLE_CMD="${GLIDESEND_GRADLE:-}"
if [[ -z "$GRADLE_CMD" ]]; then
  if command -v gradle > /dev/null; then
    GRADLE_CMD=gradle
  else
    GRADLE_CMD="$(ls -d "$HOME"/.gradle/wrapper/dists/gradle-*-bin/*/gradle-*/bin/gradle 2>/dev/null | sort -V | tail -n 1)"
    if [[ -z "$GRADLE_CMD" ]]; then
      echo "ERROR: no Gradle found: install Gradle 9 or set GLIDESEND_GRADLE to its gradle executable" >&2
      exit 1
    fi
  fi
fi
echo "[3/3] Running $GRADLE_CMD $GRADLE_TASK"
(cd "$GRADLE_ROOT" && "$GRADLE_CMD" --no-daemon "$GRADLE_TASK")

UNSIGNED_APK="$GRADLE_ROOT/app/build/outputs/apk/release/app-release-unsigned.apk"
if [[ "$GRADLE_TASK" == assembleRelease && -n "${ANDROID_KEYSTORE_PATH:-}" ]]; then
  [[ -f "$UNSIGNED_APK" ]]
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
  # For F-Droid's reproducible build, the signed APK must be the unsigned one plus the signing
  # block only, or F-Droid cannot move our signature onto its own build (apksigcopier):
  # --alignment-preserved keeps apksigner from re-padding the entries, and no v1 (JAR) signature,
  # which Android 7.0 (minSdk 24) does not need, adds files to META-INF.
  "$BUILD_TOOLS/apksigner" sign \
    --alignment-preserved \
    --v1-signing-enabled false \
    --ks "$ANDROID_KEYSTORE_PATH" \
    --ks-key-alias "${ANDROID_KEY_ALIAS:-glidesend}" \
    --ks-pass env:ANDROID_KEYSTORE_PASS \
    --out "$SIGNED_APK" \
    "$SIGNED_APK.aligned"
  rm -f "$SIGNED_APK.aligned"
  "$BUILD_TOOLS/apksigner" verify "$SIGNED_APK"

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
  if [[ "$GRADLE_TASK" == assembleRelease && -f "$UNSIGNED_APK" ]]; then
    echo "NOTE: no ANDROID_KEYSTORE_PATH set, so the release APK is unsigned and will not install." >&2
  fi
  find "$GRADLE_ROOT" -path "*/outputs/apk/*" -name "*.apk" -print
fi
