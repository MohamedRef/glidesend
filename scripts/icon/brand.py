#!/usr/bin/env python3
"""GlideSend's mark, in one place: a bold "G" turned 12° to the left, white on a squircle.

The squircle comes in the app's three colors (Settings › General › Color); indigo is the default
and the one every bundle carries. This script writes the logo SVGs that make_icons.sh renders for
the Mac (and the Dock icons for teal and coral), and every Android icon as vectors:

    brand.py svg <color> <out.svg>     the logo in the 1024 grid (squircle 100..924)
    brand.py android <android/res>     launcher icons for each color, monochrome, status bar

All coordinates are in the logo's 1024 grid, where the squircle is 824 wide from 100 to 924.
Android maps that grid onto its own canvases with the same groups as before the "G".
"""

import sys
from pathlib import Path

# The squircle's gradient, top-left to bottom-right, for each color of the app.
COLORS = {
    "indigo": ("#6f9bff", "#3a2fd6"),
    "teal": ("#3cc4b1", "#006a60"),
    "coral": ("#ff9a6b", "#d9364f"),
}
DEFAULT = "indigo"

# The "G": an open bowl and its bar, one round-ended stroke, turned about the center.
G_BOWL = "M676.2,365.5A210.8,210.8,0,1,0,719.6,550.6"
G_BAR = "M719.6,534.5H550.6"
G_STROKE = 112.7
G_TURN = -12

SQUIRCLE = "M286,100H738A186,186,0,0,1,924,286V738A186,186,0,0,1,738,924H286A186,186,0,0,1,100,738V286A186,186,0,0,1,286,100Z"


def logo_svg(color: str) -> str:
    top, bottom = COLORS[color]
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <!-- GlideSend: a bold "G", turned 12° to the left, on a {color} squircle. Written by
       scripts/icon/brand.py; make_icons.sh renders it for every platform. -->
  <defs>
    <linearGradient id="body" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="{top}"/>
      <stop offset="1" stop-color="{bottom}"/>
    </linearGradient>
  </defs>
  <rect x="100" y="100" width="824" height="824" rx="186" fill="url(#body)"/>
  <g transform="rotate({G_TURN} 512 512)" fill="none" stroke="#ffffff" stroke-width="{G_STROKE}" stroke-linecap="round">
    <path d="{G_BOWL.replace(',', ' ')}"/>
    <path d="{G_BAR.replace(',', ' ')}"/>
  </g>
</svg>
"""


def argb(hex_color: str) -> str:
    return "#FF" + hex_color.lstrip("#").upper()


def g_paths(indent: str, color: str = "#FFFFFFFF") -> str:
    """The "G" as Android paths, turned about the grid's center."""
    paths = "\n".join(
        f"""{indent}    <path
{indent}        android:fillColor="#00000000"
{indent}        android:pathData="{d}"
{indent}        android:strokeWidth="{G_STROKE}"
{indent}        android:strokeColor="{color}"
{indent}        android:strokeLineCap="round" />"""
        for d in (G_BOWL, G_BAR)
    )
    return f"""{indent}<group
{indent}    android:pivotX="512"
{indent}    android:pivotY="512"
{indent}    android:rotation="{G_TURN}">
{paths}
{indent}</group>"""


def gradient(top: str, bottom: str, start: float, end: float, indent: str) -> str:
    return f"""{indent}<aapt:attr name="android:fillColor">
{indent}    <gradient
{indent}        android:type="linear"
{indent}        android:startX="{start:g}"
{indent}        android:startY="{start:g}"
{indent}        android:endX="{end:g}"
{indent}        android:endY="{end:g}">
{indent}        <item android:offset="0" android:color="{argb(top)}" />
{indent}        <item android:offset="1" android:color="{argb(bottom)}" />
{indent}    </gradient>
{indent}</aapt:attr>"""


def suffix(color: str) -> str:
    return "" if color == DEFAULT else f"_{color}"


def android(res: Path) -> None:
    written = []

    def put(rel: str, text: str) -> None:
        path = res / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        written.append(rel)

    # The "G" on the adaptive icon's 108dp canvas: the grid's 824-wide squircle is the visible
    # 72dp, so the "G" sits where it sits on the Mac icon.
    put(
        "drawable-v24/ic_launcher_foreground.xml",
        f"""<?xml version="1.0" encoding="utf-8"?>
<!-- The "G" of scripts/icon/brand.py, the same for every color. The outer group maps the logo's
     1024 grid onto the 108dp canvas: its 824-wide squircle becomes the visible 72dp. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
    <group
        android:scaleX="0.0873786"
        android:scaleY="0.0873786"
        android:translateX="9.2621"
        android:translateY="9.2621">
{g_paths("        ")}
    </group>
</vector>
""",
    )
    put(
        "drawable/ic_launcher_monochrome.xml",
        f"""<?xml version="1.0" encoding="utf-8"?>
<!-- The "G" alone, for themed icons (Android 13+, One UI): the launcher paints it in the
     system's own colors, whatever color the app has. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
    <group
        android:scaleX="0.0873786"
        android:scaleY="0.0873786"
        android:translateX="9.2621"
        android:translateY="9.2621">
{g_paths("        ")}
    </group>
</vector>
""",
    )
    put(
        "drawable/ic_stat_glidesend.xml",
        f"""<?xml version="1.0" encoding="utf-8"?>
<!-- The status bar icon while nothing moves (ready, or waiting for an answer): the "G" of the
     app icon, still. The moving arrows are only for bytes on their way. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp"
    android:height="24dp"
    android:viewportWidth="24"
    android:viewportHeight="24">
    <group
        android:scaleX="0.0385"
        android:scaleY="0.0385"
        android:translateX="-7.712"
        android:translateY="-7.712">
{g_paths("        ")}
    </group>
</vector>
""",
    )
    for color, (top, bottom) in COLORS.items():
        s = suffix(color)
        put(
            f"drawable/ic_launcher_background{s}.xml",
            f"""<?xml version="1.0" encoding="utf-8"?>
<!-- The {color} body of the logo. The launcher shows the middle 72dp of the 108dp canvas, so
     the gradient runs from 18 to 90 like the logo's squircle. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:aapt="http://schemas.android.com/aapt"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
    <path android:pathData="M0,0h108v108h-108z">
{gradient(top, bottom, 18, 90, "        ")}
    </path>
</vector>
""",
        )
        put(
            f"mipmap-anydpi-v26/ic_launcher{s}.xml",
            f"""<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_background{s}" />
    <foreground android:drawable="@drawable/ic_launcher_foreground" />
    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />
</adaptive-icon>
""",
        )
        put(
            f"mipmap/ic_launcher{s}.xml",
            f"""<?xml version="1.0" encoding="utf-8"?>
<!-- The whole {color} logo (scripts/icon/brand.py, same 1024 grid) as a vector, for Android 7,
     which has no adaptive icons. Android 8+ takes mipmap-anydpi-v26 instead. Vectors only, no
     bitmaps: the icon stays sharp at every size a launcher, installer or file manager draws it. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:aapt="http://schemas.android.com/aapt"
    android:width="48dp"
    android:height="48dp"
    android:viewportWidth="1024"
    android:viewportHeight="1024">
    <path android:pathData="{SQUIRCLE}">
{gradient(top, bottom, 100, 924, "        ")}
    </path>
{g_paths("    ")}
</vector>
""",
        )
    print("\n".join(written))


def main() -> None:
    if len(sys.argv) == 4 and sys.argv[1] == "svg" and sys.argv[2] in COLORS:
        Path(sys.argv[3]).write_text(logo_svg(sys.argv[2]), encoding="utf-8")
    elif len(sys.argv) == 3 and sys.argv[1] == "android":
        android(Path(sys.argv[2]))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
