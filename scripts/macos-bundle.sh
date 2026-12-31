#!/usr/bin/env bash
# Builds dist/macos/GlideSend.app and dist/macos/GlideSend-<version>-macos-<arch>.dmg.
#
# dx writes the .app; this script then adds the local-network usage text and the Open With
# entry to Info.plist (dx's `info_plist_path` replaces the whole generated plist instead of
# merging it), builds the Share menu extension (macos/share) into Contents/PlugIns, signs the
# bundle (with the maintainer's certificate when there is one, see step 4; else ad hoc, or with
# GLIDESEND_SIGN_IDENTITY) and builds the DMG with an /Applications link.
# The Mac app carries no APK: sending GlideSend itself is the Android app's button.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$ROOT_DIR/dist/macos"
APP="$OUT_DIR/GlideSend.app"

TARGET_ARGS=(--macos)
case "${GLIDESEND_MACOS_TARGET:-}" in
  '') ;;
  aarch64-apple-darwin|x86_64-apple-darwin)
    TARGET_ARGS+=(--target "$GLIDESEND_MACOS_TARGET") ;;
  *) printf '%s\n' 'GLIDESEND_MACOS_TARGET must be aarch64-apple-darwin or x86_64-apple-darwin.' >&2; exit 1 ;;
esac

cd "$ROOT_DIR/crates/glidesend-app"
rm -rf "$APP"
echo "[1/5] dx bundle (release .app)..."
dx bundle "${TARGET_ARGS[@]}" --release --locked --package-types macos --out-dir "$OUT_DIR"

if [[ ! -d "$APP" ]]; then
  echo "ERROR: $APP was not produced" >&2
  exit 1
fi

echo "[2/5] Info.plist: build number, NSLocalNetworkUsageDescription, NSMicrophoneUsageDescription, Open With..."
PLIST="$APP/Contents/Info.plist"
VERSION="$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$PLIST")"
if [[ ! "$VERSION" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || (( BASH_REMATCH[2] > 99 || BASH_REMATCH[3] > 99 )); then
  echo "ERROR: the version is not MAJOR.MINOR.PATCH with MINOR and PATCH below 100: $VERSION" >&2
  exit 1
fi
# The build number, the same as the APK's versionCode: MAJOR * 10000 + MINOR * 100 + PATCH.
BUILD=$((BASH_REMATCH[1] * 10000 + BASH_REMATCH[2] * 100 + BASH_REMATCH[3]))
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $BUILD" "$PLIST"
/usr/libexec/PlistBuddy -c "Delete :NSLocalNetworkUsageDescription" "$PLIST" 2>/dev/null || true
/usr/libexec/PlistBuddy -c "Add :NSLocalNetworkUsageDescription string GlideSend finds nearby devices and sends and receives files over your local network." "$PLIST"
/usr/libexec/PlistBuddy -c "Delete :NSMicrophoneUsageDescription" "$PLIST" 2>/dev/null || true
/usr/libexec/PlistBuddy -c "Add :NSMicrophoneUsageDescription string GlideSend uses the microphone only while you record a voice message in a chat, and sends it only to that device." "$PLIST"
# The languages of the app's words. What macOS itself adds (dictation and emoji in the Edit menu,
# the open and save panels) is in English in an app that names none. Apple's names for them.
/usr/libexec/PlistBuddy -c "Delete :CFBundleLocalizations" "$PLIST" 2>/dev/null || true
/usr/libexec/PlistBuddy -c "Add :CFBundleLocalizations array" "$PLIST"
for file in i18n/*.json; do
  tag="$(basename "$file" .json)"
  case "$tag" in
    es-ES) tag=es ;;
    fil-PH) tag=fil ;;
    sr) tag=sr-Latn ;;
    sr-Cyrl) tag=sr ;;
    zh-CN) tag=zh-Hans ;;
    zh-TW) tag=zh-Hant ;;
  esac
  /usr/libexec/PlistBuddy -c "Add :CFBundleLocalizations: string $tag" "$PLIST"
done
# Open With: any file or folder, never as the default app for it. Finder leaves out an app that
# claims only the broad types (public.item, public.content, and public.data for files it
# knows), so the families of files are named one by one; public.data covers the rest.
OPEN_WITH_TYPES=(public.image public.audiovisual-content public.text com.adobe.pdf public.composite-content
  public.spreadsheet public.presentation public.archive public.executable public.data public.folder)
/usr/libexec/PlistBuddy -c "Delete :CFBundleDocumentTypes" "$PLIST" 2>/dev/null || true
DOC_TYPES=(
  -c "Add :CFBundleDocumentTypes array"
  -c "Add :CFBundleDocumentTypes:0 dict"
  -c "Add :CFBundleDocumentTypes:0:CFBundleTypeName string Files to send"
  -c "Add :CFBundleDocumentTypes:0:CFBundleTypeRole string Viewer"
  -c "Add :CFBundleDocumentTypes:0:LSHandlerRank string Alternate"
  -c "Add :CFBundleDocumentTypes:0:LSItemContentTypes array"
)
/usr/libexec/PlistBuddy "${DOC_TYPES[@]}" "$PLIST"
# One call per type: PlistBuddy aborts when one call carries 15 or more commands.
for i in "${!OPEN_WITH_TYPES[@]}"; do
  /usr/libexec/PlistBuddy -c "Add :CFBundleDocumentTypes:0:LSItemContentTypes:$i string ${OPEN_WITH_TYPES[$i]}" "$PLIST"
done

echo "[3/5] Share menu extension..."
SHARE_SRC="$ROOT_DIR/macos/share"
APPEX="$APP/Contents/PlugIns/GlideSendShare.appex"
WORK="$(mktemp -d)"
mkdir -p "$APPEX/Contents/MacOS" "$APPEX/Contents/Resources"
cp "$SHARE_SRC/Info.plist" "$APPEX/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" -c "Set :CFBundleVersion $BUILD" "$APPEX/Contents/Info.plist"
ICON="$(/usr/libexec/PlistBuddy -c "Print :CFBundleIconFile" "$PLIST")"
cp "$APP/Contents/Resources/$ICON" "$APPEX/Contents/Resources/"
/usr/libexec/PlistBuddy -c "Add :CFBundleIconFile string $ICON" "$APPEX/Contents/Info.plist"
SLICES=()
APP_MIN_VERSION=11.0
for arch in $(lipo -archs "$APP/Contents/MacOS/glidesend-app"); do
  SLICE_MIN_VERSION=11.0
  if [[ "$arch" == x86_64 ]]; then
    # Use the Swift runtime provided by macOS 13 for the Intel Share extension.
    SLICE_MIN_VERSION=13.0
    APP_MIN_VERSION=13.0
  fi
  swiftc -O -swift-version 5 -target "$arch-apple-macos$SLICE_MIN_VERSION" -application-extension -parse-as-library \
    -module-name GlideSendShare -Xlinker -e -Xlinker _NSExtensionMain -framework Cocoa \
    -o "$WORK/share-$arch" "$SHARE_SRC/ShareViewController.swift"
  SLICES+=("$WORK/share-$arch")
done
lipo -create "${SLICES[@]}" -output "$APPEX/Contents/MacOS/GlideSendShare"
/usr/libexec/PlistBuddy -c "Set :LSMinimumSystemVersion $APP_MIN_VERSION" "$PLIST"
/usr/libexec/PlistBuddy -c "Set :LSMinimumSystemVersion $APP_MIN_VERSION" "$APPEX/Contents/Info.plist"
rm -rf "$WORK"

# macOS keeps what the user allowed (the Downloads folder, notifications, the Share extension)
# for the app's signature. An ad hoc signature changes with every build, so each update would
# ask again; a certificate keeps it the same. The maintainer's own certificate lives in its own
# keychain, named with its password in ~/.glidesend/macos-sign.env (made once, kept private);
# without that file, or with GLIDESEND_SIGN_IDENTITY set, the build signs as before.
SIGN_ENV="$HOME/.glidesend/macos-sign.env"
KEYCHAIN_ARGS=()
if [[ -z "${GLIDESEND_SIGN_IDENTITY:-}" && -f "$SIGN_ENV" ]]; then
  GLIDESEND_KEYCHAIN="$(sed -n 's/^GLIDESEND_KEYCHAIN=//p' "$SIGN_ENV")"
  security unlock-keychain -p "$(sed -n 's/^GLIDESEND_KEYCHAIN_PASSWORD=//p' "$SIGN_ENV")" "$GLIDESEND_KEYCHAIN"
  GLIDESEND_SIGN_IDENTITY="GlideSend Code Signing"
  KEYCHAIN_ARGS=(--keychain "$GLIDESEND_KEYCHAIN")
elif [[ -n "${GLIDESEND_SIGN_IDENTITY:-}" && -n "${GLIDESEND_KEYCHAIN:-}" ]]; then
  # CI: the identity in a keychain made for the run, already unlocked.
  KEYCHAIN_ARGS=(--keychain "$GLIDESEND_KEYCHAIN")
fi

echo "[4/5] codesign (${GLIDESEND_SIGN_IDENTITY:-ad hoc})..."
# Inside out: the extension (sandboxed, as macOS requires of one), then the app around it.
codesign --force ${KEYCHAIN_ARGS[@]+"${KEYCHAIN_ARGS[@]}"} --sign "${GLIDESEND_SIGN_IDENTITY:--}" \
  --entitlements "$SHARE_SRC/share.entitlements" "$APPEX"
codesign --force ${KEYCHAIN_ARGS[@]+"${KEYCHAIN_ARGS[@]}"} --sign "${GLIDESEND_SIGN_IDENTITY:--}" "$APP"
codesign --verify --strict --deep --verbose=1 "$APP"

ARCH="$(lipo -archs "$APP/Contents/MacOS/"* | tr ' ' '-')"
DMG="$OUT_DIR/GlideSend-${VERSION}-macos-${ARCH}.dmg"

echo "[5/5] DMG..."
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
# hdiutil can fail with "Resource busy" while the system still scans the new files (often on CI
# runners); a later try works.
for try in 1 2 3 4 5; do
  if hdiutil create -quiet -volname "GlideSend" -srcfolder "$STAGE" -fs HFS+ -format UDZO "$DMG"; then
    break
  fi
  rm -f "$DMG"
  if [[ "$try" == 5 ]]; then
    echo "ERROR: hdiutil could not make the DMG" >&2
    exit 1
  fi
  echo "hdiutil failed (try $try of 5); trying again..." >&2
  sleep $((try * 5))
done

echo "App: $APP"
echo "DMG: $DMG"
