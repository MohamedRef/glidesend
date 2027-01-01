# Development guide

GlideSend implements the LocalSend v2.1 protocol in Rust. Preserve interoperability with the
upstream LocalSend app and measure performance changes before making comparative claims.

## 1. How this project started (why it exists)

GlideSend began as a way to reduce the time between selecting a large video on Android and
starting a LocalSend-compatible transfer. The original investigation found three paths:

- **Android, sharing from the Gallery app into LocalSend:** the `share_handler` plugin
  (`share_handler_android`, `FileDirectory.kt`) **copies every shared file in full into the app
  cache, on the main thread**, before LocalSend sees it. A 3 GB video means a 3 GB copy with a
  frozen UI. This matches upstream issue localsend/localsend#1594.
- **iOS, in-app media picker:** `photo_manager`'s `originFile` exports the original file to a temp
  file (`PHAssetResourceManager writeDataForAssetResource`). Files are processed one by one, with
  no progress indicator. Videos stored in iCloud are downloaded first.
- **Android, in-app "Media" / "File" buttons:** these do **not** copy. `photo_manager` returns the
  direct path on Android 11+ (and on Android 10 thanks to `requestLegacyExternalStorage`), and the
  File picker passes `content://` URIs straight through.

GlideSend's answer: hand the Android file descriptor straight to Rust and stream it with
positional reads (`pread`). No copy, so sending starts instantly.


## 2. Development baseline (0.5.29)

- **Android and macOS apps** built and used on a Galaxy Tab S11 (Android 17), a Galaxy S24
  Ultra and an Apple-silicon MacBook. `scripts/release.sh` makes each version as a pair: the
  APK and the Mac app from the same code, with the same plain SemVer version (0.5.29, never a
  `+N`), Android versionCode = MAJOR*10000 + MINOR*100 + PATCH (529). Linux and Windows are not
  built yet; iOS is not planned (docs/RELEASE_PLAN.md).
- **Tests:** 66 in `glidesend-core` and 105 in `glidesend-app` (171 in all); clippy is clean
  for the Mac and for `aarch64-linux-android`; `cargo fmt --all -- --check` is clean.
- **Interop with LocalSend 1.19.0** was checked in both directions.
- **What the app does now** (see the README for the full list): a chat per device with
  folder trees, day dividers, Joined/Left lines, Forward and *Copy texts automatically*;
  resuming broken transfers and large files in parts over several connections between
  GlideSend devices; room checks before receiving (*Send what fits*); Save to any folder
  (Android SAF); Fast Mode (FAST_MODE.md); notifications in four styles with a pop-up switch,
  a tap opening the chat; the Dock progress bar on a Mac; Finder's Share menu, Open With and
  drag and drop on a Mac; a device list with online devices first, long-press picking (send,
  favorite, pin, delete) and All / Online / Favorites chips; What's new after an update.

### Measured performance at 0.4 (details and later numbers in BENCHMARKS.md)

Medians, HTTPS + mTLS, Linux with 2 vCPU, RAM disk.

| Case | LocalSend 1.19 | GlideSend 0.3 | GlideSend 0.4 |
|---|---|---|---|
| Wi-Fi sim (6 ms RTT, 40 MB/s): 2000 × 32 KiB | 18.33 s | 9.50 s | **3.21 s** |
| Wi-Fi sim: 50 photos × 4 MiB | 5.71 s | 5.25 s | **5.25 s** (link full) |
| Wi-Fi sim: one 256 MiB file | 6.72 s | 6.72 s | 6.72 s (link is the cap) |
| Localhost, 1 GiB, MB/s (total CPU) | 615 (2.70 s) | 818 (2.10 s) | **1077 (1.70 s)** |
| Localhost, 2000 × 32 KiB, MB/s | 44 | 106 | **186** |

How to read this: one big file over Wi-Fi is capped by the link for everyone. The wins are many
small files (parallel uploads), photos, and CPU/battery (about 35% less CPU), plus no copying on
Android.

## 3. Verified facts about upstream LocalSend 1.19.0 (released 2026-11-23)

Checked in https://github.com/localsend/localsend. Recheck against the upstream source before changing protocol assumptions.

- **HTTP/1.1 only:** the server uses hyper http1; the client sets ALPN `http/1.1` (a code comment
  says HTTP/2 flow control capped throughput). See `packages/core/src/http/{server,client}/mod.rs`.
- **mTLS is mandatory when Web Share is off (the default):** a client without a certificate gets
  the TLS alert `CertificateRequired`. Any valid, in-date, self-signed certificate is accepted,
  and the sender is identified by the SHA-256 of that certificate.
- **The client pins the server certificate** to the advertised fingerprint (case-insensitive).
  Fingerprints are uppercase hex SHA-256 of the certificate DER.
- **Limits:** 64 connections in total and **8 per IP** (`connection_limit.rs`). After 3 wrong PINs
  an IP gets 429. Client hygiene: `no_proxy`, no redirects, `TCP_NODELAY`.
- **Checksums are opt-in** (1.19.0). **The CLI uploads files sequentially** (`cli/src/send_task.rs`).
  The CLI's `send --to <IP>` always dials port 53317 and first waits about 2.6 s for discovery.
- **Folders:** each file's `fileName` is `"root/sub/file.ext"`, with components joined by `/`.
- **Crypto:** rustls with `ring`. Upstream also calls `rustls::crypto::ring::default_provider()`.

## 4. Development conventions

1. **Never invent APIs.** The project was once broken by
   `reqwest::ClientBuilder::http2_max_send_buf_size`, which does not exist. Check the version in
   `Cargo.lock` (reqwest 0.12, rustls 0.23, hyper 1, hyper-util 0.1, axum 0.8, tokio 1.52, Dioxus
   0.7) and read the crate source or docs before using a method.
2. Preserve regression coverage when changing existing behavior.
3. **Every performance change is measured before and after** (section 7), alternating old and new
   runs because results are noisy. No number means no claim.
4. **Keep at most 6 parallel uploads.** Upstream receivers drop connections beyond 8 per IP.
   Its limit skips connections from 127.0.0.1, so a test on one machine has to use the
   machine's network address to meet it.
5. **Keep HTTP/1.1 + mTLS + pinning** for compatibility with upstream.
6. **No `panic!`/`assert!`/`unwrap` in request paths.** Release builds use `panic = "abort"`, so
   one panic closes the whole app.
7. **Re-run the interop test in both directions** after any protocol or networking change.

## 5. Repo map

```
crates/glidesend-core/src/
  client.rs      sender: mTLS + PinnedServerCertVerifier, per-fingerprint client cache, TOFU via
                 /info for send-by-IP, weighted parallel uploads (MAX_PARALLEL_UPLOADS = 6,
                 LARGE_FILE_BYTES = 8 MiB takes 3 slots), parts over several connections and
                 resume between GlideSend devices, parallel hashing, probe() for scans
  server.rs      receiver (axum on hyper http1): sessions + idle reaper, size enforcement
                 (400/413), free-space check (507), PIN lockout (5 tries -> 429 for 5 min),
                 connection limits (128 / 16 per IP), TLS handshake timeout, Web Share,
                 receive by link (receive_page.html), Share via link (share_page.html)
  folder.rs      the folder received files go to: a path, or an Android document provider
  io.rs          read_ahead_stream (blocking reader, 1 MiB chunks, pread for fds) and
                 FileWriter (blocking write-behind, vectored writes, abort() before deleting)
  model.rs       DTOs, FileSource {Path, AndroidFd(Arc<OwnedFd>), Bytes}, open_stream/open_reader,
                 TransferTuningConfig
  crypto.rs      identity generate/load_or_create (0600 files, uppercase fingerprint), rustls
                 configs, hashing
  discovery.rs   UDP multicast 224.0.0.167:53317, register replies, scan_local_subnets()
                 (streaming /24 HTTP scan on 53317, 64 at a time)
  sanitize.rs    sanitize_relative_path, resolve_non_colliding_path (no panics), Windows names
crates/glidesend-core/tests/  acceptance.rs, hardening.rs, folder.rs (document-provider
                              folders), limits.rs (sends never wait forever), ranged.rs (parts)
crates/glidesend-cli/         `glidesend-cli receive|send|discover`
crates/glidesend-app/src/     Dioxus 0.7 GUI (desktop + `mobile` feature)
  main.rs        launch (the stylesheet is inlined in the page head, so the first frame is
                 styled), loading prefs and history, background loops (list clock, Dock bar,
                 notification, addresses, presence), each slower off screen (docs/BATTERY.md)
  battery.rs     battery log, off by default (Settings › Advanced › Developer options)
  diag.rs        diagnostic log (Settings › Advanced › Log, or hold Settings › About), crash
                 marks offered at the next start, and the extra logs of the developer options
  ui.rs          every screen: device list (picking, pins, filter chips), chat, dialogs, Settings
  state.rs       AppState and its rules (peers, chats, favorites, pins, deleting chats)
  actions.rs     sending, answering requests, cancel/retry, clipboard, Forward
  notice.rs      notification texts and styles (Detailed/Compact/Minimal/Private), the Android
                 transfer notification, when the Android service stays
  platform.rs    JNI entry points and Mac glue (notifications, Dock progress bar, Share menu)
  fastmode.rs, scanner.rs  Fast Mode and its QR scanner (FAST_MODE.md)
  fit.rs         which files of a request fit the free space (Most files / Most data)
  savefolder.rs  Settings > Receive > Save to
  whatsnew.rs    What's new, from the fastlane notes baked in by build.rs
  icons.rs       Material Icons (Round) paths
  devpage.rs     debug builds only: runs JS from GLIDESEND_DEV_PAGE_DIR (scripts/dev/page.py)
crates/glidesend-app/assets/main.css  all styles; hover colours only inside
                              `@media (hover: hover)`, as touch screens keep :hover stuck
android/kotlin/dev/glidesend/app/  thin shims only (logic stays in Rust): ZeroCopyPickerBridge,
                              TransferForegroundService, FastModeHost, FolderOpener, SaveFolder,
                              Notifier, ClipText, RestartActivity, AppSharer
android/res/                  theme, app name, launcher icon (vectors only), FileProvider paths
android/AndroidManifest.patch.xml, scripts/patch_android_project.py  Android manifest and Kotlin bridge configuration
macos/share/                  the Share menu extension (Swift) bundled into the Mac app
fastlane/metadata/android/{en-US,ar}/changelogs/<number>.txt  each release's short notes, 10901 for 1.9.1
                              (500 characters at most), shown in What's new and by F-Droid;
                              109011 and 109012 are release.sh's copies under F-Droid's names
scripts/release.sh            [patch|minor|major] [--build]: moves the version (stops when its notes
                              are missing); --build also builds the signed APKs and Mac apps here
scripts/release-notes.py      a GitHub release's notes: the CHANGELOG entry and which file to take
scripts/sign-release.sh       SHA256SUMS of a release folder, signed with the GPG release key,
                              and a .asc beside each Linux package
scripts/set-release-secrets.sh  copies the signing keys from ~/.glidesend into the GitHub
                              Actions secrets
scripts/android-bundle.sh     unsigned or locally signed Android APK
scripts/macos-bundle.sh       dx bundle macos, Info.plist, share extension, codesign, DMG
scripts/dev/page.py           runs JS in a debug build / saves the page as standalone HTML
scripts/interop_test.sh       both directions vs official localsend-cli v1.19.0 (Linux)
scripts/bench/                make_data.py, bench.py, wifi_proxy.py, setup_wifi_sim.sh (Linux-only)
```

## 6. Open work

See the [release plan](docs/RELEASE_PLAN.md) for publication checks and platform testing. Not tried on a device yet:
notification styles and the quiet channel, a notification tap opening its chat, the Dock bar's
look, and *Copy texts automatically* on Android.

The improvement ideas of the first handoff that are not built: a GlideSend-only extension for
many small files (still latency-bound), optional zstd, `fallocate` preallocation, free space
on Windows, approving each Web Share browser, macOS packaging CI. Tried and rejected:
mimalloc (inside the noise).

## 7. Commands

```bash
cargo test --locked --workspace -- --test-threads=1
cargo clippy -p glidesend-core -p glidesend-cli -p glidesend-app --all-targets -- -D warnings
cargo fmt --all -- --check
./scripts/interop_test.sh        # official LocalSend CLI <-> GlideSend, both ways (CI job localsend-interop); Linux
python3 scripts/bench/make_data.py && python3 scripts/bench/bench.py <glidesend-cli> <localsend-cli> <label> big,small ss-ss,ls-ls 3
```
`bench.py` and `setup_wifi_sim.sh` are **Linux-only** (they use `/proc`, GNU `script` and network
namespaces). On macOS, run the benchmark tools in an Ubuntu VM or another Linux environment. Building the
official CLI: `git clone --branch v1.19.0 https://github.com/localsend/localsend && cargo build
--release -p localsend-cli` (its `rust-toolchain.toml` pins a version; `RUSTUP_TOOLCHAIN=stable`
works).

## 8. Before each release

- Tests, clippy (Mac and Android targets) and fmt pass.
- The short notes exist for the new version in both languages
  (`fastlane/metadata/android/{en-US,ar}/changelogs/<number>.txt`) and CHANGELOG.md has the entry;
  `release.sh` refuses to build otherwise.
- `scripts/release.sh patch` (or minor/major) moves the version; `--build` also builds the signed
  APKs and Mac apps here, to try on the phone, the tablet and this Mac before the tag. Say what
  was verified on a device and what was not.
- Tagging the merged version (`vX.Y.Z`) makes GitHub build, sign and publish the release
  (docs/RELEASE_PLAN.md, "Publishing a release").
