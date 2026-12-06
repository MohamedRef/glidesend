# Public release plan

Written 2026-12-05, at version 0.5.7. The goal: make GlideSend solid first, then publish it as
free software on Android (F-Droid and others), macOS, Linux and Windows.

Effort is in working days of development and testing, not counting waiting for store reviews
or for accounts to be approved. "Needs you" marks steps that only the owner can do: accounts,
payments, devices, and the go-ahead for anything public.

## Where it stands

| | State |
|---|---|
| Android | Works; tested on a Galaxy Tab S11 (Android 17) and a Galaxy S24 Ultra. No Google libraries in the build. The QR scanner falls back to its own reader (rqrr) when Google's is missing. |
| macOS | Works on Apple silicon; signed ad hoc only, so Gatekeeper warns other users. |
| Linux | Not built or tried. CI already compiles and lints the desktop app on Ubuntu with WebKitGTK. |
| Windows | Not built. A few parts are Unix-only (below). |
| iOS | None. iPhone users can use LocalSend, which GlideSend talks to. |
| Source | Not public: 49 changes since the last commit, no LICENSE files, no remote. |
| Tests | 109 automated tests; device tests by hand. |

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
   Cargo.toml) with the pending changes committed in readable steps. Nothing goes public
   without your OK.
8. **CI builds every platform** from a version tag and attaches the APK, DMG, Linux packages
   and Windows installer to a GitHub Release. Tests and clippy run on every push.
9. **Signing and identity**:
   - Android: back up the release key (`~/.glidesend/android-release.jks`) somewhere safe;
     losing it means no update can ever reach existing users.
   - Android developer verification: Google started requiring it on 2026-09-30 in Brazil,
     Indonesia, Singapore and Thailand, with the rest of the world reported for 2027. Without
     it, apps (F-Droid's included) install on certified phones only through a slow "advanced"
     path with warnings. Register as a developer and register the app ID. Check Google's page
     for the current dates first.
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

## Phase 4: Android stores (2–3 days of preparation, then their review)

- **IzzyOnDroid** (fastest, days to weeks): takes the signed APK from GitHub Releases.
- **Obtainium** users can follow GitHub Releases directly, with no review.
- **F-Droid** (weeks to months of review): F-Droid builds the app from source on its own
  servers, so the build must run there from a recipe: Rust, the NDK, the Dioxus CLI and the
  Android patch script. Make the build reproducible, so that F-Droid can ship APKs signed with
  your key (users can then move between F-Droid and GitHub builds, and it fits developer
  verification). Add store texts in English and Arabic, screenshots and per-version changelogs
  (fastlane layout). No anti-features are expected: no tracking, no Google services, no
  non-free network services.
- **Google Play** (optional): $25 account, a data-safety form, and a yearly target-SDK update.

## Phase 5: desktop stores (1–2 days after Phases 2–3)

Flathub, winget, Scoop, a Homebrew cask (needs the notarized Mac app), AUR.

## Suggested order

Phase 0 → Phase 1 → GitHub Releases + IzzyOnDroid → Linux → Windows → F-Droid (submit as
soon as the build recipe works, since its review is the slowest) → desktop stores.

About 2–3 weeks of work in total before the stores, plus their review times.

## Decisions needed from you

1. The public name (and with it the Android app ID).
2. Which accounts to open: public GitHub repository, Google developer verification, Apple
   Developer ($99/year), Windows signing (optional).
3. Which platforms come first after Android and macOS: Linux, Windows, or both.
4. Devices for testing: a network cable for the Mac, an older or non-Samsung Android phone, a
   Linux PC or VM, a Windows PC.
