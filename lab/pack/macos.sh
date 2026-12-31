#!/usr/bin/env bash
# Builds "GlideSend Lab.app" for Apple and Intel Macs in one, and its DMG, into lab/dist.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
APP="dist/GlideSend Lab.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --release --target "$target"
done
lipo -create target/{aarch64,x86_64}-apple-darwin/release/glidesend-lab -output "$APP/Contents/MacOS/glidesend-lab"
cp pack/Info.plist "$APP/Contents/Info.plist"
SET="$(mktemp -d)/icon.iconset"
mkdir "$SET"
for size in 16 32 128 256 512; do
  sips -z $size $size pack/icon.png --out "$SET/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) pack/icon.png --out "$SET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o "$APP/Contents/Resources/icon.icns"
codesign --force --sign - "$APP"
codesign --verify --strict "$APP"
STAGE="$(mktemp -d)"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "GlideSend Lab" -srcfolder "$STAGE" -ov -format UDZO dist/GlideSend-Lab-mac.dmg
