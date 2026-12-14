#!/usr/bin/env python3
"""Prints the notes of a GitHub release: the version's entry in CHANGELOG.md, then which file
each device needs and what to expect on first start.

    python3 scripts/release-notes.py 1.0.0 > notes.md
    python3 scripts/release-notes.py 1.0.0 --check-files release > notes.md

CI runs it for every version tag (.github/workflows/release.yml, job `release`).

What changed is plain text, one line per point, because two readers show it as written: the
app's update window (GlideSend 1.0.0 shows it character for character) and GitHub, which keeps
every line break. So the CHANGELOG's markdown is undone here: hard-wrapped lines are joined,
headings and bold lose their markers, list items become bullets, and links show their address.
The app cuts the notes at the line "Which file" (update.rs). From there on only GitHub reads
them, so that part is markdown: a download table with one row per processor and one column per
platform, laid out like RustDesk's release pages, then how to pick and check a file.
"""
import pathlib
import re
import sys

REPO = "https://github.com/MohamedRef/glidesend/blob/main/"

DOWNLOAD = "https://github.com/MohamedRef/glidesend/releases/download/v{v}/"

# The download table, as RustDesk's release page lays it out: one row per processor, one column per
# platform, each cell a link to its file. Every file the release job gathers is in it (the job
# checks that with --check-files), so a new file needs a cell here too.
PROCESSORS = [
    ("64-bit Intel or AMD (x86-64)", {
        "Windows": [("ZIP", "glidesend-{v}-windows-x64-portable.zip")],
        "macOS": [("DMG (Intel)", "GlideSend-{v}-macos-x86_64.dmg")],
        "Linux": [("deb", "glidesend-{v}-linux-x86_64.deb"), ("rpm", "glidesend-{v}-linux-x86_64.rpm"),
                  ("AppImage", "glidesend-{v}-linux-x86_64.AppImage"),
                  ("tar.gz", "glidesend-{v}-linux-x86_64.tar.gz")],
    }),
    ("64-bit ARM (ARM64 / AArch64)", {
        "Android": [("APK", "GlideSend-{v}-android-arm64v8.apk")],
        "Windows": [("ZIP", "glidesend-{v}-windows-arm64-portable.zip")],
        "macOS": [("DMG (Apple silicon)", "GlideSend-{v}-macos-arm64.dmg")],
        "Linux": [("deb", "glidesend-{v}-linux-aarch64.deb"), ("rpm", "glidesend-{v}-linux-aarch64.rpm"),
                  ("AppImage", "glidesend-{v}-linux-aarch64.AppImage"),
                  ("tar.gz", "glidesend-{v}-linux-aarch64.tar.gz")],
    }),
    ("32-bit ARM (ARMv7)", {
        "Android": [("APK", "GlideSend-{v}-android-arm32v7.apk")],
    }),
    ("32-bit Intel or AMD (x86)", {
        "Windows": [("ZIP", "glidesend-{v}-windows-x86-portable.zip")],
    }),
]
PLATFORMS = ["Android", "Windows", "macOS", "Linux"]

GUIDE = """Not sure which?
• Android phone or tablet: the ARM64 APK. Only if it does not install, the 32-bit ARMv7 APK.
• Mac: Apple silicon (M1 and later) or Intel; Apple menu › About This Mac says which.
• Windows: x86-64 for almost every PC; ARM64 for Windows on Arm; x86 only for 32-bit Windows.
• Linux: deb for Debian or Ubuntu, rpm for Fedora or openSUSE, AppImage or tar.gz for any \
distribution.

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


def release_files(version: str) -> list[str]:
    """Every file the download table links to."""
    return [name.format(v=version) for _, cells in PROCESSORS for files in cells.values()
            for _, name in files]


def downloads(version: str) -> str:
    """The "Which file" part: the download table, then how to pick and check a file. The app's
    update window stops at the line "Which file" (update.rs, whats_new), so the table never
    shows there."""
    base = DOWNLOAD.format(v=version)
    rows = ["## Which file", "", "| Processor | " + " | ".join(PLATFORMS) + " |",
            "|---|" + "---|" * len(PLATFORMS)]
    for processor, cells in PROCESSORS:
        links = []
        for platform in PLATFORMS:
            files = cells.get(platform, [])
            links.append(" · ".join(f"[{label}]({base}{name.format(v=version)})" for label, name in files)
                         or "–")
        rows.append(f"| {processor} | " + " | ".join(links) + " |")
    rows += ["", f"Checksums: [SHA256SUMS]({base}SHA256SUMS) · [SHA256SUMS.asc]({base}SHA256SUMS.asc) · "
             f"[release key]({base}glidesend-release-key.asc)", ""]
    return "\n".join(rows) + "\n" + GUIDE.format(repo=REPO)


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


def check_files(version: str, folder: str) -> None:
    """The table and the release's files must match: no link to a missing file, no file without
    a cell."""
    have = {p.name for p in pathlib.Path(folder).iterdir()
            if p.is_file() and not p.name.endswith(".asc") and p.name != "SHA256SUMS"}
    want = set(release_files(version))
    if have != want:
        sys.exit(f"download table and release files differ: missing {sorted(want - have)}, "
                 f"not in the table {sorted(have - want)}")


def main() -> None:
    args = sys.argv[1:]
    folder = None
    if len(args) == 3 and args[1] == "--check-files":
        folder = args[2]
        args = args[:1]
    if len(args) != 1 or not re.fullmatch(r"\d+\.\d+\.\d+", args[0]):
        sys.exit("usage: scripts/release-notes.py MAJOR.MINOR.PATCH [--check-files FOLDER]")
    version = args[0]
    if folder:
        check_files(version, folder)
    print(plain(changelog_entry(version)))
    print()
    print(downloads(version))


if __name__ == "__main__":
    main()
