#!/usr/bin/env python3
"""Prints the notes of a GitHub release: the version's entry in CHANGELOG.md, then which file
each device needs and what to expect on first start.

    python3 scripts/release-notes.py 1.0.0 > notes.md

CI runs it for every version tag (.github/workflows/release.yml, job `release`).

The notes are plain text, one line per point, because two readers show them as written: the
app's update window (GlideSend 1.0.0 shows them character for character) and GitHub, which keeps
every line break. So the CHANGELOG's markdown is undone here: hard-wrapped lines are joined,
headings and bold lose their markers, list items become bullets, and links show their address.
The app cuts the notes at the line "Which file" (update.rs), which comes after what changed.
"""
import pathlib
import re
import sys

REPO = "https://github.com/MohamedRef/glidesend/blob/main/"

FILES = """Which file
• Android phone or tablet: GlideSend-{v}-android-arm64v8.apk
• Older 32-bit Android phone, if the APK above does not install: GlideSend-{v}-android-arm32v7.apk
• Mac with Apple silicon: GlideSend-{v}-macos-arm64.dmg
• Mac with an Intel processor: GlideSend-{v}-macos-x86_64.dmg
• Windows, 64-bit Intel or AMD: glidesend-{v}-windows-x64-portable.zip
• Windows on Arm: glidesend-{v}-windows-arm64-portable.zip
• Windows, 32-bit: glidesend-{v}-windows-x86-portable.zip
• Linux, Debian or Ubuntu: glidesend-{v}-linux-x86_64.deb (or aarch64.deb)
• Linux, Fedora or openSUSE: glidesend-{v}-linux-x86_64.rpm (or aarch64.rpm)
• Linux, any distribution: the AppImage, or the tar.gz portable archive

Good to know
• Mac: the app is signed with GlideSend's own certificate, not Apple's Developer ID. The first \
time, macOS says it cannot check the developer: open it from System Settings › Privacy & \
Security › Open Anyway.
• Windows: the ZIP is not code-signed yet, so SmartScreen may warn: More info › Run anyway.
• Windows and Linux: these builds have not yet been tried on a real machine. Please report what \
you find.
• Checking a download: SHA256SUMS lists every file, signed with the GlideSend release key \
(SHA256SUMS.asc, key A049 559F 2485 79B3 3026 08ED 86FC 09CF 19FA 44C3). Each Linux package has \
its own .asc. How to check: {repo}docs/LINUX.md#checking-a-download
• Updates: Settings › Other › Updates › Check now finds the next version.
• Every file was built and signed on GitHub Actions from the commit this release's tag names."""


def inline(text: str) -> str:
    """One line of markdown as plain text."""
    text = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", lambda m: f"{m.group(1)} ({absolute(m.group(2))})", text)
    text = re.sub(r"\*\*(.+?)\*\*", r"\1", text)
    text = re.sub(r"`([^`]+)`", r"\1", text)
    return text


def absolute(link: str) -> str:
    """Links inside the repository work from the release page and the app too."""
    return link if re.match(r"https?://|#", link) else REPO + link


def plain(markdown: str) -> str:
    """The CHANGELOG entry's markdown as plain lines: each heading, paragraph and list item on one
    line, a blank line before each heading and paragraph, and none between a heading and its
    first point."""
    lines: list[str] = []
    last = "blank"  # what the last line was: blank, heading, item or text
    for raw in markdown.splitlines():
        text = raw.strip()
        item = re.match(r"^(\s*)[-*] (.*)$", raw)
        if not text:
            last = "blank" if last != "heading" else "heading"
            continue
        if text.startswith("#"):
            if lines:
                lines.append("")
            lines.append(text.lstrip("#").strip())
            last = "heading"
        elif item:
            depth = len(item.group(1)) // 2
            lines.append("  " * depth + ("◦ " if depth else "• ") + item.group(2).strip())
            last = "item"
        elif last in ("item", "text"):
            # A wrapped line goes on with the line before it.
            lines[-1] += " " + text
        else:
            if lines and last == "blank":
                lines.append("")
            lines.append(text)
            last = "text"
    return "\n".join(inline(line) for line in lines)


def changelog_entry(version: str) -> str:
    text = pathlib.Path(__file__).resolve().parent.parent.joinpath("CHANGELOG.md").read_text("utf-8")
    match = re.search(rf"^## {re.escape(version)} \(.*?\)\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not match:
        sys.exit(f"CHANGELOG.md has no entry for {version}")
    return match.group(1).strip()


def main() -> None:
    if len(sys.argv) != 2 or not re.fullmatch(r"\d+\.\d+\.\d+", sys.argv[1]):
        sys.exit("usage: scripts/release-notes.py MAJOR.MINOR.PATCH")
    version = sys.argv[1]
    print(plain(changelog_entry(version)))
    print()
    print(FILES.format(v=version, repo=REPO))


if __name__ == "__main__":
    main()
