# Windows preview builds

> **Untested preview.** These builds compile from the same code as the Android and macOS apps,
> but nobody has run them on a real Windows PC yet. Expect rough edges, and please report what
> you find.

Choose the `x64` ZIP for a 64-bit Intel or AMD PC, the `arm64` ZIP for a Windows on Arm PC, or
the `x86` ZIP for 32-bit Windows.
Extract the complete ZIP and open `glidesend-app.exe`. Keep the packaged files together.
GlideSend uses the [Microsoft Edge WebView2 Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution).
Install the Evergreen Runtime if Windows does not already have it. To discover and
transfer with other devices, allow GlideSend on your private network if Windows Firewall asks.

GlideSend can receive large files in parallel parts on Windows and resume an interrupted
transfer from another GlideSend device. Checksummed transfers still use whole files.

## In Explorer

- **Send to.** GlideSend adds itself to Explorer's Send to menu on its first start. Select files or
  folders, right-click, pick Send to → GlideSend, then tap a device. On Windows 11 the menu is
  under Show more options. Delete `GlideSend` from the `shell:sendto` folder to be rid of it: it
  does not come back.
- **Progress.** The taskbar button shows a bar while files move.
- **Pictures of videos and HEIC photos.** GlideSend shows the picture Explorer has of a file. For
  HEIC photos, small pictures and smaller copies both need Windows' HEIF and HEVC extensions;
  without them the photo is sent as it is.

## Build from source

Use the repository's Rust toolchain, the Visual Studio C++ build tools and Windows SDK for the
chosen target, Dioxus CLI 0.7.10 and Python 3.11 or later. From the repository root in PowerShell:

```powershell
$target = 'x86_64-pc-windows-msvc'
$architecture = 'x64'
# On Windows on Arm, use aarch64-pc-windows-msvc and arm64; for 32-bit Windows,
# i686-pc-windows-msvc and x86.
rustup target add $target
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'target'
Push-Location crates/glidesend-app
dx build --platform windows --target $target --release --locked
Pop-Location
python scripts/windows-package.py $architecture target/dx/glidesend-app/release/windows/app
```

The package and its SHA-256 checksum are written to `dist/windows`. The release workflow runs
the workspace tests on all three targets, extracts each ZIP and checks that the app opens.
The x86 build runs on a 64-bit Windows runner. On a physical PC, also check peer discovery,
an upload, a download and saving to a selected folder.
