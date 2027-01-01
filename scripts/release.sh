#!/usr/bin/env bash
# Moves GlideSend to its next version. GitHub builds, signs and publishes the release itself once
# the "chore(release): X.Y.Z" pull request is merged (.github/workflows/release.yml); see
# docs/RELEASE_PLAN.md.
#
#   scripts/release.sh [patch|minor|major] [--build]      (patch when left out)
#
# --build also builds the signed APKs and Mac apps here, from the same code, and replaces and
# reopens the Mac app that runs from dist/macos: for trying a version before it is tagged.
#
# Every release gets its own Semantic Version (MAJOR.MINOR.PATCH, in Cargo.toml's
# [workspace.package]); no two builds share one. `patch` for fixes (0.5.1 -> 0.5.2), `minor` for
# new features (0.5.2 -> 0.6.0), `major` for a change that breaks compatibility (0.6.0 -> 1.0.0).
# The version is what people see: the app's Settings, Android's versionName, macOS's
# CFBundleShortVersionString and the file names, which follow LocalSend's releases:
#
#   dist/android/GlideSend-0.5.1-android-arm64v8.apk
#   dist/macos/GlideSend-0.5.1-macos-arm64.dmg
#
# macOS's CFBundleVersion is worked out from it by the bundle script, MAJOR * 10000 + MINOR * 100 +
# PATCH (1.9.1 -> 10901). Android's versionCode is that number and a digit for the processor: 1 for
# 32-bit ARM, 2 for 64-bit ARM (109011, 109012). They only go up, and are not shown.
#
# --build signs the APK with ANDROID_KEYSTORE_PATH and ANDROID_KEYSTORE_PASS (see android-bundle.sh).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

kind=patch
build=0
for arg in "$@"; do
  case "$arg" in
    --build) build=1 ;;
    *) kind="$arg" ;;
  esac
done
current="$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
if [[ ! "$current" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
  echo "ERROR: no MAJOR.MINOR.PATCH version in Cargo.toml's [workspace.package] (found '$current')" >&2
  exit 1
fi
major="${BASH_REMATCH[1]}"
minor="${BASH_REMATCH[2]}"
patch="${BASH_REMATCH[3]}"
case "$kind" in
  major) major=$((major + 1)); minor=0; patch=0 ;;
  minor) minor=$((minor + 1)); patch=0 ;;
  patch) patch=$((patch + 1)) ;;
  *)
    echo "Usage: scripts/release.sh [patch|minor|major] [--build]" >&2
    exit 1
    ;;
esac
if ((minor > 99 || patch > 99)); then
  echo "ERROR: MINOR and PATCH stay below 100 (the versionCode is MAJOR * 10000 + MINOR * 100 + PATCH)" >&2
  exit 1
fi
version="$major.$minor.$patch"

# Its short notes, which the app shows after the update (What's new) and F-Droid beside it.
code=$((major * 10000 + minor * 100 + patch))
for locale in en-US ar; do
  note="fastlane/metadata/android/$locale/changelogs/$code.txt"
  if [[ ! -s "$note" ]]; then
    echo "ERROR: write $note first: $version's What's new ($locale, 500 characters at most)" >&2
    exit 1
  fi
done
# F-Droid takes each APK's notes from a file named by its versionCode (patch_android_project.py).
for note in fastlane/metadata/android/*/changelogs/"$code".txt; do
  cp "$note" "${note%.txt}1.txt"
  cp "$note" "${note%.txt}2.txt"
done

# A local build without its APK is no build: stop before anything changes.
if [[ "$build" == 1 && ( -z "${ANDROID_KEYSTORE_PATH:-}" || -z "${ANDROID_KEYSTORE_PASS:-}" ) ]]; then
  echo "ERROR: set ANDROID_KEYSTORE_PATH and ANDROID_KEYSTORE_PASS to sign the APK" >&2
  exit 1
fi

# Only the version line of [workspace.package]; the crates take it from there. A build that
# fails puts the old version back, so the next try does not skip a number.
# The bundle scripts build with --locked, so Cargo.lock takes the workspace crates' new version
# too (only theirs: --workspace leaves every dependency where it is).
sed -i '' "/^\[workspace.package\]/,/^\[/ s/^version = \"$current\"/version = \"$version\"/" Cargo.toml
# The Gradle project holds the version's number too, where F-Droid's update check reads it.
current_code="$(sed -n 's/^ *versionCode = \([0-9]*\)$/\1/p' android/gradle/app/build.gradle.kts)"
sed -i '' "s/^\( *versionCode = \)$current_code\$/\1$code/" android/gradle/app/build.gradle.kts
cargo update --workspace --offline --quiet
restore_version() {
  sed -i '' "/^\[workspace.package\]/,/^\[/ s/^version = \"$version\"/version = \"$current\"/" Cargo.toml
  sed -i '' "s/^\( *versionCode = \)$code\$/\1$current_code/" android/gradle/app/build.gradle.kts
  cargo update --workspace --offline --quiet || true
  echo "Build failed: Cargo.toml, Cargo.lock and the Gradle project are back at $current" >&2
}
trap restore_version ERR
echo "=== GlideSend $current -> $version ==="
if [[ "$build" == 0 ]]; then
  trap - ERR
  echo "Cargo.toml, Cargo.lock and the Gradle project are at $version. Commit them through a pull"
  echo "request titled 'chore(release): $version'; once it is merged, GitHub builds, signs, tags"
  echo "and publishes it."
  exit 0
fi

# Every package of a release: Android for 64- and 32-bit phones, the Mac for Apple silicon and
# Intel. The other Mac's app comes first, so the app left in dist/macos is this Mac's own.
GLIDESEND_ANDROID_ABI=arm64-v8a ./scripts/android-bundle.sh
GLIDESEND_ANDROID_ABI=armeabi-v7a ./scripts/android-bundle.sh
other_mac=x86_64-apple-darwin
[[ "$(uname -m)" == x86_64 ]] && other_mac=aarch64-apple-darwin
GLIDESEND_MACOS_TARGET="$other_mac" ./scripts/macos-bundle.sh
./scripts/macos-bundle.sh
trap - ERR

# Replace the Mac app that runs from dist/macos with the new one.
app="$ROOT_DIR/dist/macos/GlideSend.app"
running="$(pgrep -f "^$app/Contents/MacOS/" || true)"
if [[ -n "$running" ]]; then
  kill $running
  for _ in $(seq 1 20); do
    pgrep -f "^$app/Contents/MacOS/" > /dev/null || break
    sleep 0.25
  done
fi
# Right after the old app quits, LaunchServices can still refuse to open it (error -600).
open "$app" || { sleep 2; open "$app"; }

echo "=== GlideSend $version ready ==="
ls -1 "$ROOT_DIR"/dist/android/GlideSend-"$version"-android-*.apk "$ROOT_DIR"/dist/macos/GlideSend-"$version"-macos-*.dmg
