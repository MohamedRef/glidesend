#!/usr/bin/env bash
# Regenerates crates/glidesend-app/icons/ from logo.svg (macOS 14+: swift, sips, iconutil).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT="$ROOT_DIR/crates/glidesend-app/icons"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$OUT"
swift "$ROOT_DIR/scripts/icon/render_svg.swift" "$ROOT_DIR/scripts/icon/logo.svg" "$WORK/icon_1024.png" 1024

ICONSET="$WORK/icon.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z "$s" "$s" "$WORK/icon_1024.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z "$d" "$d" "$WORK/icon_1024.png" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$OUT/icon.icns"

cp "$ICONSET/icon_32x32.png" "$OUT/32x32.png"
cp "$ICONSET/icon_128x128.png" "$OUT/128x128.png"
cp "$ICONSET/icon_128x128@2x.png" "$OUT/128x128@2x.png"
cp "$WORK/icon_1024.png" "$OUT/icon.png"
echo "Icons written to $OUT"
