# Linux builds

> **Untested preview.** These builds compile from the same code as the Android and macOS apps,
> but nobody has run them on a real Linux machine yet. Expect rough edges, and please report
> what you find.

The packages need glibc 2.35 or later: Ubuntu 22.04, Linux Mint 21, Debian 12, Fedora 36, or
anything newer. The AppImage brings its own WebKitGTK; the other packages use the system's.

GlideSend builds natively on x86-64 and ARM64 Linux. GitHub Actions builds the packages in Ubuntu
22.04, so that they also run on older systems. The two-architecture packaging workflow follows the approach used by ArtCraft. GlideSend
derives its portable archive from the Debian package. [ArtCraft Linux workflow](https://github.com/storytold/artcraft/blob/main/.github/workflows/artcraft-linux-publish.yml)

On Ubuntu 22.04 or later, install the development and smoke test packages.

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

## Replying from a notification

Reply opens a text field in the notification itself where the desktop offers one (`inline-reply`):
KDE Plasma and SwayNotificationCenter do. GNOME, Cinnamon, Xfce, MATE, mako and dunst do not; there
Reply opens the chat with the message field ready.

## What each desktop has

**Sending from the file manager.** GlideSend adds itself to the file managers it finds, once, on
its first start. Select files or folders, right-click, pick GlideSend, then tap a device.

| File manager | Where GlideSend is |
|---|---|
| Files (Nautilus), Nemo, Caja | Scripts → GlideSend |
| Thunar | Send To → GlideSend |
| Dolphin | GlideSend, in the menu itself |

Delete the entry to be rid of it: it does not come back. The entries are in
`~/.local/share/nautilus/scripts`, `~/.local/share/nemo/scripts`, `~/.config/caja/scripts`,
`~/.local/share/Thunar/sendto` and `~/.local/share/kio/servicemenus`.

**Progress on the icon.** KDE Plasma's task manager, Ubuntu's dock, Dash to Dock and Plank draw a
bar on GlideSend's icon while files move. They find it by the installed desktop entry, so it needs
the Debian package or the RPM.

**The send shortcut.** On X11 it works everywhere. Under Wayland the desktop has to give the
shortcut out (the `GlobalShortcuts` portal: KDE Plasma, GNOME 48 or later, Hyprland), and it may
ask you first. Where it cannot, the setting is not shown. While GlideSend's window is not in front,
Wayland lets it read what was copied only through `wl-clipboard`.

**HEIC photos.** Smaller copies and small pictures in chats need libheif's tools: `heif-dec` or
`heif-convert` (`libheif-examples` on Ubuntu and Debian, `libheif-tools` on Fedora). Without them
the photo is sent as it is.

## Removing GlideSend

Remove the package, or delete the AppImage or the folder. What GlideSend wrote in your home folder
stays: its settings and chats in `~/.config/glidesend`, the file manager entries above and, if you
had it start at login, `~/.config/autostart/dev.glidesend.app.desktop`.

## Checking a download

Every release from 1.0.0 on is signed with the GlideSend release key:

```text
GlideSend Releases (Mohamed Refaat)
Ed25519, fingerprint A049 559F 2485 79B3 3026  08ED 86FC 09CF 19FA 44C3
```

The key is in this repository, [docs/glidesend-release-key.asc](glidesend-release-key.asc),
and in every release as `glidesend-release-key.asc`. Each Linux package has a signature beside
it (`<package>.asc`). `SHA256SUMS`, signed as `SHA256SUMS.asc`, lists the SHA-256 of every file
in the release, Android, macOS and Windows included.

```sh
gpg --import glidesend-release-key.asc
gpg --fingerprint "GlideSend Releases"   # compare with the fingerprint above
gpg --verify glidesend-1.0.0-linux-x86_64.deb.asc glidesend-1.0.0-linux-x86_64.deb
gpg --verify SHA256SUMS.asc SHA256SUMS && sha256sum --ignore-missing -c SHA256SUMS
```

`Good signature from "GlideSend Releases (Mohamed Refaat)"` means the file is the one that was
signed. GnuPG adds that the key is not certified with a trusted signature; that only says you
have not signed the key yourself.

