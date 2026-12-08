# Public release plan

Written 2026-12-05, at version 0.5.7; revised 2026-12-06 at 0.5.21 against F-Droid's and
IzzyOnDroid's current rules (sources at the end); "Where it stands" brought to 0.5.29 on
2026-12-08. The goal: make GlideSend solid first, then
publish it as free software on Android (F-Droid and others), macOS, Linux and Windows. The first
public version is **1.0.0** (`scripts/release.sh major`, Android versionCode 10000), made at
release time.

Effort is in working days of development and testing, not counting waiting for store reviews
or for accounts to be approved. "Needs you" marks steps that only the owner can do: accounts,
payments, devices, and the go-ahead for anything public.

## Where it stands

| | State |
|---|---|
| Android | Works; tested on a Galaxy Tab S11 (Android 17) and a Galaxy S24 Ultra. No Google libraries in the build (AndroidX only). The QR scanner uses the WebView's built-in reader (`BarcodeDetector`) where there is one, else its own (rqrr): no hand-off to another app. minSdk 24, targetSdk 34. |
| macOS | Works on Apple silicon; signed ad hoc only, so Gatekeeper warns other users. |
| Linux | Not built or tried. CI already compiles and lints the desktop app on Ubuntu with WebKitGTK. |
| Windows | Not built. A few parts are Unix-only (below). |
| iOS | None. iPhone users can use LocalSend, which GlideSend talks to. |
| Source | All committed on one branch, `main`; not public yet (no remote), no LICENSE files yet. The 9 oldest commits carry placeholder authors ("w", "base") to be rewritten to the public name before the first push. |
| Tests | 171 automated tests (66 core, 105 app); device tests by hand. |

## Phase 0: make it solid (3–6 days, plus device sessions with you)

1. **Networks other than Wi-Fi, and saying what is wrong** (about half a day).
   - Addresses already come from every interface except loopback and mobile data, so a
     cable's address is used. Two gaps remain: multicast is joined only on the interfaces
     present when discovery starts, so a cable plugged in later is not heard, and
     announcements go out on the default interface only.
   - Name each connection (Wi-Fi, Ethernet, USB, VPN) and show it on the top card.
   - When nothing usable is connected, say which case it is and what to do: no network, only
     mobile data, or a network that gave no address (169.254.x.x).
   - Say "same network (Wi-Fi or cable)" instead of "same Wi-Fi" in five texts.
   - Needs you: a network cable in one of the Mac's Ethernet adapters (en3 or en4) for one test.
2. **Security review of everything that listens on the network** (1–2 days): TLS identities,
   the PIN and its lockout, Quick Save and *Receive without asking*, the receive-by-link page,
   Web Share, file names (path traversal, reserved names on Windows), resume ownership, size
   limits. Add fuzz tests for the request parsers. Write SECURITY.md (how to report a problem).
3. **Wider device testing** (1–2 days, needs you): an older Android (8–10), a non-Samsung phone
   (Pixel or Xiaomi), files over 4 GB, thousands of small files, low storage, the app killed in
   the middle of a transfer.
4. **Polish** (1 day): screen-reader labels and checked states (WebView does not pass
   `aria-checked` on), long file names, every text in Arabic and English, empty and error
   states.
5. **Name** (needs you): another local file-transfer app is already called "GlideSend Local".
   Choose the public name now: renaming later breaks the app ID, store entries and links. The
   Android app ID (`dev.glidesend.app`) is registered to your identity in step 9, so settle it
   at the same time.

## Phase 1: source and first releases (1–2 days, needs you)

6. **Licences and documents**: LICENSE-MIT and LICENSE-APACHE (the code already says "MIT OR
   Apache-2.0"), a third-party licence list generated from Cargo.lock, a user README with
   screenshots, a privacy note (no accounts, no tracking, nothing leaves the local network),
   and credit to LocalSend for the protocol.
7. **Publish the source** on GitHub (github.com/MohamedRef/glidesend is already named in
   Cargo.toml). Done locally: everything is committed in readable steps on `main`. Left: the
   public author name and email on every commit, then the first push. Nothing goes public
   without your OK. Publish early: F-Droid's quality rules ask for some months of public
   development (see Phase 4).
8. **CI builds every platform** from a version tag and attaches the APK, DMG, Linux packages
   and Windows installer to a GitHub Release. Tests and clippy run on every push.
9. **Signing and identity**:
   - Android: back up the release key (`~/.glidesend/android-release.jks`) somewhere safe;
     losing it means no update can ever reach existing users.
   - Android developer verification: Google started requiring it on 2026-09-30 in Brazil,
     Indonesia, Singapore and Thailand, with the rest of the world reported for 2027. Without
     it, apps (F-Droid's included) install on certified phones only through a slow "advanced"
     path with warnings. F-Droid's open letter of 2026-02-24 asks developers not to register;
     registering is your choice and does not affect F-Droid inclusion. Check Google's page for
     the current dates first.
   - macOS: notarize with an Apple Developer ID ($99 a year), or every user has to bypass
     Gatekeeper by hand.
   - Windows: signing is optional, but unsigned installers get SmartScreen warnings at first
     (Azure Trusted Signing costs about $10 a month).

## Phase 2: Linux (2–4 days)

- Run it on a real distribution (Ubuntu and Fedora), fix what WebKitGTK does differently,
  and check file pickers and notifications.
- First-run note when a firewall (ufw, firewalld) blocks port 53317.
- Fast Mode on Linux: join the phone's network through NetworkManager, or show the network
  name and password to join by hand.
- Packages: AppImage and .deb first; Flathub later (its review takes about 1–2 weeks, and its
  sandbox needs network and file-access permissions); AUR optional.
- Needs you: a Linux PC, or a virtual machine on a bridged network (NAT blocks multicast).

## Phase 3: Windows (3–5 days)

- Code: writing file parts at offsets uses a Unix-only call (`io.rs`), and `model.rs` holds a
  Unix-only file handle; both need Windows versions. `platform.rs` has 8 macOS-only parts
  (notifications, opening folders, language) that need Windows ones.
- Windows Defender Firewall asks on first run; the app must explain to allow *Private*
  networks.
- Fast Mode join through `netsh wlan`, or by hand.
- Installer (MSI or NSIS), then winget and Scoop manifests.
- Needs you: a Windows 10 or 11 PC to test on.

## Phase 4: Android stores (3–5 days of preparation, then their review)

- **GitHub Releases + Obtainium** (no review): a signed APK attached to each version tag.
  Obtainium users follow the releases directly.
- **IzzyOnDroid** (days to weeks, normally the fast route): takes the signed APK from tagged
  GitHub releases (about 30 MB per app at most), needs fastlane texts, icon and screenshots,
  pins the signing key, and flags extra signing blocks. 
- **F-Droid** (the slow one: weeks to months; its October 2026 report speaks of a backlog and
  tighter rules). F-Droid builds the app from source on its own servers. What it takes, checked against GlideSend:

  | Rule | GlideSend |
  |---|---|
  | Everything FLOSS, icons and fonts too; source public | MIT OR Apache-2.0, vendored crates MIT/Apache. Needs LICENSE files and the public repository. |
  | No Play Services, Firebase, trackers, ads; no code downloaded at run time | None. |
  | "Some unique value" over apps already there; at least 3 months of public development (unless the app has users) | An unofficial LocalSend client ("LocalSend Kotlin") was added on 2026-12-02, so the request must say what is new: Fast Mode (direct Wi-Fi link by QR code), one file over several connections, resume of broken sends, the chat layout. The 3-month clock starts at the first push. |
  | App ID from a domain you own; no trademark clash | `dev.glidesend.app` needs the domain glidesend.dev, or switch to `io.github.mohamedref.glidesend` before 1.0.0. Another app is called "GlideSend Local"; F-Droid removed an app over a trademark in November 2026. |
  | The scanner refuses committed binaries (`.so`, `.a`, `.jar`, `.aar`, `.dex`, archives, non-text files) and deletes Gradle wrappers | Nothing of the kind is committed; `libmain.so` is built during the build. Check `vendor/dioxus-desktop/src/assets/default_icon.bin` (an upstream desktop asset): it may need a `scanignore` with a reason. `Cargo.lock` is committed, as the scanner wants. |
  | Recipes run F-Droid's `gradle`, not `./gradlew` (the wrapper is removed) | `scripts/android-bundle.sh` calls `./gradlew`; let it take the Gradle command from the environment. |
  | Version codes read from the source by a pattern | The versionCode is worked out by the patch script; write it as a literal (for example `version_code = 10000` in the app's Cargo metadata) and tag every release `vX.Y.Z`. |
  | Release notes per version | `fastlane/metadata/android/<locale>/changelogs/<versionCode>.txt` (≤500 characters each). |

  **The build recipe** (`metadata/dev.glidesend.app.yml` in fdroiddata), on the pattern of
  existing Rust apps (Mullvad, Shadowsocks):
  - `srclibs: rustup`, then install a pinned Rust toolchain with the `aarch64-linux-android`
    target; add `rust-toolchain.toml` to the repository so the pin lives in the source.
  - `ndk:` the same NDK as here (r29, 29.0.14206865).
  - Build the Dioxus CLI from source: `cargo install dioxus-cli --version 0.7.10 --locked`
    (no prebuilt download), and check that `dx bundle` fetches no prebuilt tools.
  - `build:` `dx bundle --platform android --release`, the patch script, then
    `gradle assembleRelease`; `output:` the unsigned APK.
  - Try it with fdroidserver (`fdroid build`, `fdroid lint`, `fdroid checkupdates`) before
    sending it.

  **Reproducible builds** (recommended): F-Droid then ships the APK signed with your key
  (`Binaries:` with the release URL, `AllowedAPKSigningKeys:` with the certificate's SHA-256),
  so people can move between F-Droid, GitHub and Obtainium builds. It needs: a pinned Rust and
  NDK, `codegen-units = 1`, `--remap-path-prefix` and linking with `--build-id=none`, a build
  from the clean tagged commit, and signing with apksigner from build-tools 34 (newer ones break
  F-Droid's check; `android-bundle.sh` now picks the newest, 37). The APK already has no Google
  dependency-info block, which F-Droid and IzzyOnDroid refuse.

  **Store texts:** English and Arabic in `fastlane/metadata/android/en-US/` and `ar/`:
  `title.txt`, `short_description.txt` (≤80 characters), `full_description.txt`,
  `images/icon.png` and `images/phoneScreenshots/`, and `changelogs/10000.txt` for 1.0.0.

  **Anti-features:** none expected. No tracking, no non-free network service, no non-free
  dependency (the WebView's QR reader is part of the system, and the app has its own).

  **Submitting:** a merge request to fdroiddata (branch named after the app ID, CI must pass,
  the template filled in), or a Request for Packaging issue for first-timers. The app appears
  24–48 hours after the merge.
- **Google Play** (optional): $25 account, a data-safety form, and a yearly target-SDK update.

## Phase 5: desktop stores (1–2 days after Phases 2–3)

Flathub, winget, Scoop, a Homebrew cask (needs the notarized Mac app), AUR.

## Suggested order

Phase 0 → Phase 1 (the push starts F-Droid's 3-month clock) → 1.0.0 on GitHub Releases +
Obtainium → F-Droid recipe and request (its review is the slowest) → Linux → Windows →
desktop stores.

About 2–3 weeks of work in total before the stores, plus their review times.

## Decisions needed from you

1. The public name, and the Android app ID: keep `dev.glidesend.app` (needs the domain
   glidesend.dev) or move to `io.github.mohamedref.glidesend`. Settle it before 1.0.0.
2. The author name and email on the public commits (a GitHub noreply address keeps your
   email private).
3. Which accounts to open: public GitHub repository, Google developer verification, Apple
   Developer ($99/year), Windows signing (optional).
4. Which platforms come first after Android and macOS: Linux, Windows, or both.
5. Devices for testing: a network cable for the Mac, an older or non-Samsung Android phone, a
   Linux PC or VM, a Windows PC.

## Sources (read 2026-12-06)

- F-Droid Inclusion Policy: https://f-droid.org/docs/Inclusion_Policy/
- F-Droid scanner: https://gitlab.com/fdroid/fdroidserver/-/blob/master/fdroidserver/scanner.py
- Build metadata: https://f-droid.org/docs/Build_Metadata_Reference/
- Reproducible builds: https://f-droid.org/docs/Reproducible_Builds/
- Descriptions and screenshots: https://f-droid.org/docs/All_About_Descriptions_Graphics_and_Screenshots/
- Anti-features: https://f-droid.org/docs/Anti-Features/
- Submitting: https://f-droid.org/docs/Submitting_to_F-Droid_Quick_Start_Guide/
- Rust recipes: https://gitlab.com/fdroid/fdroiddata/-/blob/master/metadata/net.mullvad.mullvadvpn.yml
- Developer verification letter: https://f-droid.org/en/2026/02/24/open-letter-opposing-developer-verification.html
- Review backlog: https://f-droid.org/en/2026/10/16/twif.html
- IzzyOnDroid policy: https://izzyondroid.org/docs/general/AppInclusionPolicy/
