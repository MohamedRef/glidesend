# Development guide

You are continuing work on **GlideSend**, a Rust app + CLI that speaks the **LocalSend v2.1
protocol** and must interoperate with the official LocalSend app. The goal: **be compatible with
LocalSend and clearly better than it**: faster, more reliable, more secure. Every speed claim must
be proven with numbers.

This file is the full context from the previous work session (done in a Linux cloud container,
2026-12-03/04). The container could not build for macOS or Android, which is why the work moves
to you on the user's Mac.

**Talking to the user:** the user writes Egyptian Arabic. Reply in Egyptian Arabic. Keep every
source link, code identifier and quote in English (no sources in other languages).

---

## 1. How this project started (why it exists)

The user loves LocalSend but found that **picking large photos/videos from the gallery on mobile
takes a very long time before the transfer even starts**. The previous session investigated the
LocalSend source and found these causes:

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


## 2. Current state: v0.4.0 (verified in a Linux container)

- `cargo test -p glidesend-core -p glidesend-cli -- --test-threads=1`: **23 tests pass**. That is
  10 acceptance tests (`tests/acceptance.rs`), 7 hardening tests (`tests/hardening.rs`) and 6 unit
  tests.
- `cargo clippy -p glidesend-core -p glidesend-cli -p glidesend-app --all-targets -- -D warnings`
  is clean. `cargo fmt --all -- --check` is clean. The Linux desktop app builds.
- **Interop with the official `localsend-cli` 1.19.0, both directions:** files and nested folders
  arrive byte-identical. (The official CLI *receiver* flattens folders even when LocalSend sends
  to itself, so that is not a GlideSend bug.)
- **Never tested:** the macOS build, the Android build/APK, and real phones/Wi-Fi. That is your
  job (section 6).

### Measured performance (details in BENCHMARKS.md)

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

Checked in https://github.com/localsend/localsend. Do not contradict these without re-checking
the source.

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

## 4. Hard rules (lessons learned the hard way)

1. **Never invent APIs.** The project was once broken by
   `reqwest::ClientBuilder::http2_max_send_buf_size`, which does not exist. Check the version in
   `Cargo.lock` (reqwest 0.12, rustls 0.23, hyper 1, hyper-util 0.1, axum 0.8, tokio 1.52, Dioxus
   0.7) and read the crate source or docs before using a method.
2. **Never weaken, delete or "game" a test** to make it pass.
3. **Every performance change is measured before and after** (section 7), alternating old and new
   runs because results are noisy. No number means no claim.
4. **Keep at most 6 parallel uploads.** Upstream receivers drop connections beyond 8 per IP.
5. **Keep HTTP/1.1 + mTLS + pinning** for compatibility with upstream.
6. **No `panic!`/`assert!`/`unwrap` in request paths.** Release builds use `panic = "abort"`, so
   one panic closes the whole app.
7. **Re-run the interop test in both directions** after any protocol or networking change.
8. **Deliver honestly:** say what was verified and what was not.

## 5. Repo map

```
crates/glidesend-core/src/
  client.rs      sender: mTLS + PinnedServerCertVerifier, per-fingerprint client cache, TOFU via
                 /info for send-by-IP, weighted parallel uploads (MAX_PARALLEL_UPLOADS = 6,
                 LARGE_FILE_BYTES = 8 MiB takes 3 slots), parallel hashing, probe() for scans
  server.rs      receiver (axum on hyper http1): sessions + idle reaper, size enforcement
                 (400/413), free-space check (507), PIN lockout (5 tries -> 429 for 5 min),
                 connection limits (128 / 16 per IP), TLS handshake timeout, Web Share
  io.rs          read_ahead_stream (blocking reader, 1 MiB chunks, pread for fds) and
                 FileWriter (blocking write-behind, vectored writes, abort() before deleting)
  model.rs       DTOs, FileSource {Path, AndroidFd(Arc<OwnedFd>), Bytes}, open_stream/open_reader,
                 TransferTuningConfig
  crypto.rs      identity generate/load_or_create (0600 files, uppercase fingerprint), rustls
                 configs, hashing
  discovery.rs   UDP multicast 224.0.0.167:53317, register replies, scan_local_subnets()
                 (streaming /24 HTTP scan on 53317, 64 at a time)
  sanitize.rs    sanitize_relative_path, resolve_non_colliding_path (no panics), Windows names
crates/glidesend-core/tests/  acceptance.rs (10), hardening.rs (7)
crates/glidesend-cli/         `glidesend-cli receive|send|discover`
crates/glidesend-app/         Dioxus 0.7 GUI (desktop + mobile feature); platform.rs has the JNI
                              entry points (Java_dev_glidesend_app_ZeroCopyPickerBridge_*)
android/kotlin/dev/glidesend/app/  ZeroCopyPickerBridge.kt, TransferForegroundService.kt,
                              FastModeHost.kt, FolderOpener.kt, RestartActivity.kt, AppSharer.kt
android/res/                  theme, app name, launcher icon (vectors only), FileProvider paths
android/AndroidManifest.patch.xml, scripts/patch_android_project.py  injected into dx's project
scripts/release.sh            [patch|minor|major]: a new version, then APK + Mac app
scripts/android-bundle.sh     dx bundle android, then patch, then gradle (+ optional apksigner)
scripts/macos-bundle.sh       dx bundle macos, Info.plist, the APK inside, codesign, DMG
scripts/interop_test.sh       both directions vs official localsend-cli v1.19.0 (Linux)
scripts/bench/                make_data.py, bench.py, wifi_proxy.py, setup_wifi_sim.sh (Linux-only)
```

## 6. Your tasks on the Mac (in this order)

The Mac is an Apple Silicon (arm64) MacBook Air. It appears to already have `~/.cargo`,
`~/.rustup`, `~/.dx` (Dioxus CLI), `~/.android`, `~/.gradle` and `~/.colima`. **Check
everything; assume nothing.** Ask the user before installing anything large.

### P0: build and test on macOS
1. `rustc --version`, `cargo --version`, `dx --version`, `xcode-select -p`, `java -version`.
   Find the Android SDK (`$ANDROID_HOME`, or `~/Library/Android/sdk`) and the NDK version.
2. Run the full test suite and clippy on macOS. Things that may behave differently on macOS:
   `statvfs` (free-space check), `if_addrs` (scan), the file-descriptor test (unix), and temp
   paths.
3. **macOS app:** check `dx bundle --help` for Dioxus 0.7 syntax and build a release `.app`
   (and `.dmg` if supported). `Dioxus.toml` has `icon = []`; add a real icon set if bundling
   needs one. Launch the app, take a screenshot, and send a file between the app and the CLI on
   the same Mac. Note Gatekeeper: local builds are ad-hoc signed; say so to the user.
4. **macOS CLI:** `cargo build --release -p glidesend-cli`.

### P0: Android APK
5. `rustup target add aarch64-linux-android`. Then `GLIDESEND_GRADLE_TASK=assembleDebug
   ./scripts/android-bundle.sh` gives a debug-signed APK you can install. **This script and
   `patch_android_project.py` have never run.** They assume the layout of the Dioxus 0.7 generated
   project (`target/dx/.../src/main/AndroidManifest.xml`, `gradlew` above it, a `MainActivity`
   extending WryActivity). Fix them against what dx really generates. Check the
   `dx bundle --platform android ... --features mobile` flags with `dx bundle --help`.
6. Verify inside the APK: `lib/arm64-v8a/*.so` is present, 16 KB page alignment (the script
   passes `-z max-page-size=16384`), the manifest has the share intents and the
   `FOREGROUND_SERVICE_DATA_SYNC` / `POST_NOTIFICATIONS` permissions, and the Kotlin files are
   compiled in.
7. If the user connects a phone: `adb install`, then test (this needs the user's hands):
   - Share a **large video from the Gallery** to GlideSend. It must start sending immediately
     (this is the original complaint).
   - Photo Picker multi-select; receiving into `Download/GlideSend` on Android 10 and 11+.
   - Phone ↔ Mac with the official LocalSend app in both directions (offer
     `brew install --cask localsend` for the Mac, with the user's OK).
   - A hotspot without multicast (the subnet scan must find the device).
   - Kill Wi-Fi mid-transfer: the receiver must recover after the idle timeout.

### P1: code paths written but never executed
- Kotlin: `ZeroCopyPickerBridge` (the background executor, `detachFd`, the cache fallback for
  non-seekable descriptors), `TransferForegroundService` (start/stop only while transferring,
  `onTimeout`), the JNI symbol names, and the private files dir via `nativeInitPrivateDir`.
- `pread` on Android FUSE descriptors and Photo Picker URIs (`content://media/picker/...`).

### P2: improvement backlog (measure each one; adopt only with proof)
1. **Small files are still latency-bound:** 3.2 s, where the ideal at 40 MB/s is about 1.6 s.
   Ideas: interleave small and large files; a GlideSend↔GlideSend-only extension (for example a
   capability advertised in `/info`) allowing higher parallelism or batching many small files into
   one streamed request. **Upstream peers must keep working exactly as now.**
2. Resuming interrupted transfers between two GlideSend devices (an extension, negotiated).
3. Optional zstd for compressible files between two GlideSend devices (skip jpg/mp4/zip).
4. App UI: live speed and ETA; a peer list that expires stale devices; favorites.
5. Receiver: `fallocate` preallocation on ext4/f2fs/APFS. Measure the fragmentation and speed
   effect.
6. Free-space check on Windows (`GetDiskFreeSpaceExW`); today it only works on unix.
7. Web Share: an option to approve each browser (upstream has this).
8. CI: add macOS and Android build jobs to `.github/workflows/release.yml`.
9. iOS (only if the user wants it): the original iOS problem needs streaming from
   `PHAssetResourceManager` instead of exporting a full copy.
10. Already tried and rejected: mimalloc (+4–10%, inside the noise; adds a C dependency to
    Android builds).

## 7. Commands

```bash
cargo test -p glidesend-core -p glidesend-cli -- --test-threads=1
cargo clippy -p glidesend-core -p glidesend-cli -p glidesend-app --all-targets -- -D warnings
cargo fmt --all -- --check
./scripts/interop_test.sh        # Linux; on macOS, adapt `script -q -f -c` to BSD `script -q /dev/null cmd`
python3 scripts/bench/make_data.py && python3 scripts/bench/bench.py <glidesend-cli> <localsend-cli> <label> big,small ss-ss,ls-ls 3
```
`bench.py` and `setup_wifi_sim.sh` are **Linux-only** (they use `/proc`, GNU `script` and network
namespaces). On the Mac, run them inside a Linux VM or container (colima appears to be
installed), or port `bench.py` (macOS `script`, and `ps` instead of `/proc`). Building the
official CLI: `git clone --branch v1.19.0 https://github.com/localsend/localsend && cargo build
--release -p localsend-cli` (its `rust-toolchain.toml` pins a version; `RUSTUP_TOOLCHAIN=stable`
works).

## 8. Definition of done for this handoff
- macOS `.app` (+ `.dmg` if possible) and the CLI are built, launched and smoke-tested, and their
  output paths are given to the user.
- An Android APK (debug-signed is fine) is built and its contents checked. It is installed and
  tested on a phone if the user connects one.
- All tests, clippy and fmt pass on macOS.
- CHANGELOG.md is updated, and README/BENCHMARKS.md too if numbers changed. A short report to the
  user in Egyptian Arabic says what was verified and what was not.
