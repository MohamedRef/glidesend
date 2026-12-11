#!/usr/bin/env python3
"""Prints the notes of a GitHub release: the version's entry in CHANGELOG.md, then which file
each device needs and what to expect on first start.

    python3 scripts/release-notes.py 1.0.0 > notes.md

CI runs it for every version tag (.github/workflows/release.yml, job `release`).
"""
import pathlib
import re
import sys

REPO = "https://github.com/MohamedRef/glidesend/blob/main/"

FILES = """
## Which file

| Device | File |
|---|---|
| Android phone or tablet | `GlideSend-{v}-android-arm64v8.apk` |
| Older 32-bit Android phone (if the APK above does not install) | `GlideSend-{v}-android-arm32v7.apk` |
| Mac with Apple silicon | `GlideSend-{v}-macos-arm64.dmg` |
| Mac with an Intel processor | `GlideSend-{v}-macos-x86_64.dmg` |
| Windows, 64-bit Intel or AMD | `glidesend-{v}-windows-x64-portable.zip` |
| Windows on Arm | `glidesend-{v}-windows-arm64-portable.zip` |
| Windows, 32-bit | `glidesend-{v}-windows-x86-portable.zip` |
| Linux, Debian or Ubuntu | `glidesend-{v}-linux-x86_64.deb` or `-aarch64.deb` |
| Linux, Fedora or openSUSE | `glidesend-{v}-linux-x86_64.rpm` or `-aarch64.rpm` |
| Linux, any distribution | the `.AppImage`, or the `.tar.gz` portable archive |

## Good to know

- **Mac:** the app is signed with GlideSend's own certificate, not Apple's Developer ID. The \
first time, macOS says it cannot check the developer: open it from System Settings › Privacy \
& Security › Open Anyway.
- **Windows:** the ZIP is not code-signed yet, so SmartScreen may warn: More info › Run anyway.
- **Windows and Linux:** these builds have not yet been tried on a real machine. Please report \
what you find.
- **Checking a download:** `SHA256SUMS` lists every file, signed with the GlideSend release key \
(`SHA256SUMS.asc`, key `A049 559F 2485 79B3 3026  08ED 86FC 09CF 19FA 44C3`). Each Linux \
package has its own `.asc`. [How to check]({repo}docs/LINUX.md#checking-a-download)
- **Updates:** Settings › Other › Updates › Check now finds the next version.
- Every file was built and signed on GitHub Actions from the commit this release's tag names.
"""


def changelog_entry(version: str) -> str:
    text = pathlib.Path(__file__).resolve().parent.parent.joinpath("CHANGELOG.md").read_text("utf-8")
    match = re.search(rf"^## {re.escape(version)} \(.*?\)\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not match:
        sys.exit(f"CHANGELOG.md has no entry for {version}")
    # Links inside the repository work from the release page too.
    return re.sub(r"\]\((?!https?://|#)([^)]+)\)", lambda m: f"]({REPO}{m.group(1)})", match.group(1).strip())


def main() -> None:
    if len(sys.argv) != 2 or not re.fullmatch(r"\d+\.\d+\.\d+", sys.argv[1]):
        sys.exit("usage: scripts/release-notes.py MAJOR.MINOR.PATCH")
    version = sys.argv[1]
    print(changelog_entry(version))
    print(FILES.format(v=version, repo=REPO))


if __name__ == "__main__":
    main()
