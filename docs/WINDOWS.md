# Windows preview builds

Choose the `x64` ZIP for an Intel or AMD PC, or the `arm64` ZIP for a Windows on Arm PC.
Extract the entire archive and open `glidesend-app.exe`. Keep the assets next to the executable.
GlideSend uses the [Microsoft Edge WebView2 Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution).
Use the Evergreen Runtime if it is missing from your Windows installation. To discover and
transfer with other devices, allow GlideSend on your private network if Windows Firewall asks.

The preview uses whole-file uploads for incoming transfers. Resuming and receiving a single
file over parallel connections currently require a Unix-based receiver.

## Build from source

Use the repository's Rust toolchain, the Visual Studio C++ build tools and Windows SDK for the
chosen target, Dioxus CLI 0.7.10 and Python 3.11 or later. From the repository root in PowerShell:

```powershell
$target = 'x86_64-pc-windows-msvc'
$architecture = 'x64'
# On Windows on Arm, use aarch64-pc-windows-msvc and arm64.
rustup target add $target
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'target'
Push-Location crates/glidesend-app
dx build --platform windows --target $target --release --locked
Pop-Location
python scripts/windows-package.py $architecture target/dx/glidesend-app/release/windows/app
```

The package and its SHA-256 checksum are written to `dist/windows`. The release workflow runs
the same build on Windows runners for both architectures. Before publishing, extract each ZIP
on a matching Windows system. Check that the window opens, then test peer discovery, an upload,
a download, and saving to a selected folder.
