#!/usr/bin/env bash
# Regenerates every icon from scripts/icon/brand.py (macOS 14+: python3, swift, sips, iconutil):
# scripts/icon/logo.svg (indigo), crates/glidesend-app/icons/ (the bundles' icons, and the Dock
# icons for the teal and coral colors), the Android vectors in android/res, and the store icon.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ICON_DIR="$ROOT_DIR/scripts/icon"
OUT="$ROOT_DIR/crates/glidesend-app/icons"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

render() { swift "$ICON_DIR/render_svg.swift" "$1" "$2" "$3"; }

mkdir -p "$OUT"
python3 -I "$ICON_DIR/brand.py" svg indigo "$ICON_DIR/logo.svg"
render "$ICON_DIR/logo.svg" "$WORK/icon_1024.png" 1024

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

# Windows: an .ico holding PNGs (16, 32, 48 and 256 px), as Windows Vista and later read it.
sips -z 48 48 "$WORK/icon_1024.png" --out "$WORK/icon_48.png" >/dev/null
python3 -I - "$OUT/icon.ico" "$ICONSET/icon_16x16.png" "$ICONSET/icon_32x32.png" "$WORK/icon_48.png" "$ICONSET/icon_256x256.png" <<'PY'
import struct, sys
out, pngs = sys.argv[1], [open(p, "rb").read() for p in sys.argv[2:]]
sizes = [struct.unpack(">I", png[16:20])[0] for png in pngs]
head = struct.pack("<HHH", 0, 1, len(pngs))
offset = 6 + 16 * len(pngs)
entries = b""
for size, png in zip(sizes, pngs):
    side = 0 if size >= 256 else size
    entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(png), offset)
    offset += len(png)
open(out, "wb").write(head + entries + b"".join(pngs))
PY

# The Dock icon while the app has the teal or coral color (the bundle keeps indigo).
for color in teal coral; do
  python3 -I "$ICON_DIR/brand.py" svg "$color" "$WORK/logo-$color.svg"
  render "$WORK/logo-$color.svg" "$OUT/dock-$color.png" 512
done

python3 -I "$ICON_DIR/brand.py" android "$ROOT_DIR/android/res" > /dev/null
sips -z 512 512 "$WORK/icon_1024.png" --out "$ROOT_DIR/fastlane/metadata/android/en-US/images/icon.png" >/dev/null
echo "Icons written to $OUT, android/res and the store icon"
