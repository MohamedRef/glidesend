# Linux builds

> **Untested preview.** These builds compile from the same code as the Android and macOS apps,
> but nobody has run them on a real Linux machine yet. Expect rough edges, and please report
> what you find.

GlideSend builds natively on x86-64 and ARM64 Linux. GitHub Actions uses Ubuntu 24.04 for both
architectures. The two-architecture packaging workflow follows the approach used by ArtCraft. GlideSend
derives its portable archive from the Debian package. [ArtCraft Linux workflow](https://github.com/storytold/artcraft/blob/main/.github/workflows/artcraft-linux-publish.yml)

On Ubuntu 24.04, install the development and smoke test packages.

```sh
sudo apt-get update
sudo apt-get install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  libxdo-dev libssl-dev librsvg2-dev file rpm cpio patchelf desktop-file-utils xvfb xauth xdotool dbus-x11
cargo install dioxus-cli --version 0.7.10 --locked
scripts/linux-bundle.sh
scripts/linux-smoke-test.sh dist/linux/*.AppImage
```

The script writes a Debian package, RPM, AppImage, portable tarball and SHA-256 manifest under
`dist/linux/`. The smoke test checks the manifest and opens each packaged application under Xvfb.
Use the Debian package on Ubuntu or Debian. The RPM is intended for compatible RPM-based
distributions. The portable archive requires the host’s GTK 3, WebKitGTK 4.1 and `libxdo` libraries.

If FUSE is unavailable, use `APPIMAGE_EXTRACT_AND_RUN=1` when launching the AppImage. Android can
host a Fast Mode connection. On Linux, join that network from your system’s Wi-Fi settings.
