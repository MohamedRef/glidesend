<p align="center">
  <img src="crates/glidesend-app/icons/128x128@2x.png" alt="GlideSend's app icon: a white G on an indigo square" width="128">
</p>

<h1 align="center">GlideSend</h1>

<p align="center">
  <b>Send files, folders and text to the devices around you, over your own network: no cloud, no account, no cable.</b><br>
  A native, open-source app for Android and computers, written in Rust, with a chat for every device you send to.<br>
  It speaks the <a href="https://github.com/localsend/protocol">LocalSend protocol</a>, so it also works with the <a href="https://github.com/localsend/localsend">LocalSend</a> app, iPhone and iPad included.
</p>

<p align="center">
  <a href="https://github.com/MohamedRef/glidesend/releases/latest"><img src="https://raw.githubusercontent.com/Kunzisoft/Github-badge/main/get-it-on-github.png" alt="Get it on GitHub" height="60"></a>
  <a href="https://apps.obtainium.imranr.dev/redirect?r=obtainium://add/https://github.com/MohamedRef/glidesend"><img src="https://raw.githubusercontent.com/ImranR98/Obtainium/main/assets/graphics/badge_obtainium.png" alt="Get it on Obtainium" height="60"></a>
  <br><sub>Version 1.9.6 for Android, macOS, Windows and Linux. Check for updates in Settings › Updates.</sub>
</p>

<p align="center">
  <img alt="Written in Rust" src="https://img.shields.io/badge/code-Rust-lightblue?style=flat&logo=rust&logoColor=white">
  <img alt="UI: Dioxus 0.7" src="https://img.shields.io/badge/UI-Dioxus%200.7-blue?style=flat">
  <img alt="Protocol: LocalSend v2.1" src="https://img.shields.io/badge/protocol-LocalSend%20v2.1-blue?style=flat">
  <img alt="Minimum: Android 7.0 (API 24)" src="https://img.shields.io/badge/min-Android%207.0%20%28API%2024%29-blue?style=flat">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat">
  <img alt="Status: stable" src="https://img.shields.io/badge/status-stable-brightgreen?style=flat">
</p>

<p align="center">
  <a href="#a-chat-for-every-device">Chats</a> ·
  <a href="#voice-messages">Voice</a> ·
  <a href="#sending-and-receiving">Sending</a> ·
  <a href="#fast-mode">Fast Mode</a> ·
  <a href="#colors-and-dark-mode">Colors</a> ·
  <a href="#tablets-and-a-phone-on-its-side">Tablet</a> ·
  <a href="#right-to-left-languages">Right-to-left</a> ·
  <a href="#works-with-localsend">LocalSend</a> ·
  <a href="#speed">Speed</a> ·
  <a href="#privacy-security-and-battery">Privacy</a> ·
  <a href="#platforms">Platforms</a> ·
  <a href="#planned-features">Planned features</a> ·
  <a href="#building-instructions">Building</a> ·
  <a href="#translating">Translating</a>
</p>

<br>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/desktop-dark.webp">
    <img src="docs/images/readme/desktop-light.webp" alt="GlideSend on a computer: this computer's card, the send buttons and the devices nearby on the left; on the right, the chat with a phone called Brave Falcon, holding received trip photos with small pictures, a reply and a voice message with its waveform" width="820">
  </picture>
  <br>
  <sub>GlideSend on a computer: the devices nearby on the left, a chat with each one on the right. The devices in these pictures are made up.</sub>
</p>

<br>

## A chat for every device

<table align="center">
<tr>
<td align="center"><img src="docs/images/readme/devices.webp" alt="The device list on an Android phone: this phone's card with Receive on, Quick Save, the File, Media, Paste, Folder, App and GlideSend buttons, the All, Online and Favorites chips, search, and four devices online with their last message" width="400"></td>
<td align="center"><img src="docs/images/readme/chat.webp" alt="The chat with a MacBook on a phone: a received folder called Product launch shown as a tree of folders and files with small pictures, with Open folder and Forward, and a text reply below it" width="400"></td>
</tr>
<tr>
<td align="center"><sub>The devices nearby, online first, with the last thing each one sent</sub></td>
<td align="center"><sub>Folders arrive whole, with their tree; texts, files and photos side by side</sub></td>
</tr>
</table>

<p align="center"><sub>Forward what arrived to another device, copy texts as they come, delete a message and the files it brought, and pick up a broken transfer where it stopped.</sub></p>

- **Open any file with a tap,** sent or received, in a chat or in Media and files. On Android every type opens, APKs included. On computers, programs, installers and archives open their folder, never themselves.
- **Search** every chat, or inside one. Arabic words match with or without hamza and diacritics, and Arabic, Persian and Latin digits match each other.
- **Media and files** gathers a chat's photos and videos in a grid and its other files in a list.
- **Select all** works in chats, Media and files, incoming requests and folders. Single files can be picked out of a message to forward or delete.
- **Attach before sending:** pasted pictures and picked files wait above the message field, with room for a caption. Unsent words and files are still there after the app closes.
- **Reply from a notification** without opening the app, on Android, Mac, Windows 10 1903 or later, and on Linux with KDE Plasma or SwayNotificationCenter. On other Linux desktops, Reply opens the chat.

<br>

## Voice messages

<table align="center">
<tr>
<td align="center"><img src="docs/images/readme/voice-message.webp" alt="A voice message in the chat with a MacBook: a play button, its waveform and its length, 0:13" width="400"></td>
<td align="center"><img src="docs/images/readme/media-and-files.webp" alt="Media and files of one chat: twelve photos and videos in a grid, with a tab for files and a Select button" width="400"></td>
</tr>
<tr>
<td align="center"><sub>A voice message with its waveform and length</sub></td>
<td align="center"><sub>Media and files: everything a chat holds, in one place</sub></td>
</tr>
</table>

With the message field empty, a microphone takes the place of Send. Bars move with the voice while it records, up to 15 minutes. In the chat, a message shows its waveform and length, plays at 1×, 1.5× or 2×, and can be dragged to any point. If GlideSend closes during a recording, it comes back as a draft in the same chat.

<br>

## Sending and receiving

- **Broken sends go on by themselves.** Between GlideSend devices, a send continues from where it stopped once the other device can be reached again. A file that changed or cannot be read fails alone, and the rest go on.
- **Saved means saved.** A file counts as received only once it is on the drive. A full or missing drive is said on both devices at once.
- **In the background on Android 8 or later,** sending and receiving go on when GlideSend is swiped out of the recent apps.
- **Clipboard sync.** Copied text goes to a chosen device, or both ways when both turn it on. Text that a password manager marks as secret is left out. On Android, the clipboard is read only while GlideSend is on screen; text copied while it was closed is synced when it opens. On Linux it needs no extra tools, GNOME on Wayland included.
- **Send shortcut on computers.** One key combination sends whatever was copied last to a chosen device: files, a picture or text. On Linux with Wayland it needs KDE Plasma, GNOME 48 or later, or Hyprland.
- **Smaller photos.** Photos can go as smaller JPEGs without the place they were taken. The originals are not changed. HEIC photos on Windows and Linux need the system's HEIF support ([Windows](docs/WINDOWS.md#in-explorer), [Linux](docs/LINUX.md#what-each-desktop-has)).
- **From the file manager.** Send to in Explorer on Windows, the menus of Files, Nemo, Caja, Thunar and Dolphin on Linux, and the Share menu on a Mac.
- **Progress on the app's icon** while files move: the Dock on a Mac, the taskbar on Windows, and the dock of KDE Plasma, Ubuntu, Dash to Dock and Plank on Linux with the `.deb` or `.rpm` package.
- **Sorted by type on computers.** Received photos, videos, music and documents can go to their own folders.
- **Links for any browser.** Share via link and Receive via link exchange files with a device on the same network that has no app installed.

<sub>Clipboard sync, the send shortcut, smaller photos and sorting are off until turned on in Settings or in a chat's menu. The Windows and Linux features have not been tried on a real Windows PC or Linux desktop yet.</sub>

<br>

## Fast Mode

<p align="center">
  <img src="docs/images/readme/fast-mode.webp" alt="The Fast Mode dialog on an Android phone: a QR code, the network name, its password, the 5 GHz band and Nobody yet under Joined" width="400">
  <br>
  <sub>An Android phone opens its own Wi-Fi network and shows a code. Another phone scans it and joins; a computer picks the network and types the password.<br>No router needed, and on a tablet it ran at about 80 MB/s, more than twice the home router (<a href="BENCHMARKS.md#4-fast-mode-macbook--android-tablet-without-the-router">numbers</a>).</sub>
</p>

<br>

## Colors and dark mode

<table align="center">
<tr>
<td align="center"><img src="docs/images/readme/devices.webp" alt="The device list in indigo, light" width="260"></td>
<td align="center"><img src="docs/images/readme/color-teal-light.webp" alt="The device list in teal, light" width="260"></td>
<td align="center"><img src="docs/images/readme/color-coral-light.webp" alt="The device list in coral, light" width="260"></td>
</tr>
<tr>
<td align="center"><img src="docs/images/readme/color-indigo-dark.webp" alt="The device list in indigo, dark" width="260"></td>
<td align="center"><img src="docs/images/readme/color-teal-dark.webp" alt="The device list in teal, dark" width="260"></td>
<td align="center"><img src="docs/images/readme/color-coral-dark.webp" alt="The device list in coral, dark" width="260"></td>
</tr>
<tr>
<td align="center"><img src="crates/glidesend-app/icons/128x128@2x.png" alt="The indigo app icon" width="64"><br><sub>Indigo</sub></td>
<td align="center"><img src="crates/glidesend-app/icons/dock-teal.png" alt="The teal app icon" width="64"><br><sub>Teal</sub></td>
<td align="center"><img src="crates/glidesend-app/icons/dock-coral.png" alt="The coral app icon" width="64"><br><sub>Coral</sub></td>
</tr>
</table>

<p align="center"><sub>Three colors, each light and dark, or following the system. The app icon takes the color too: on Android once you leave the app, on a Mac in the Dock.<br>Android's themed icons get a one-color G of their own.</sub></p>

<br>

## Tablets and a phone on its side

<table align="center">
<tr>
<td align="center"><img src="docs/images/readme/tablet-light.webp" alt="GlideSend on an Android tablet in landscape: a narrow navigation rail, the send buttons with four devices in view below them, and the chat with a MacBook side by side" width="440"></td>
<td align="center"><img src="docs/images/readme/tablet-dark.webp" alt="The same tablet screen in dark mode" width="440"></td>
</tr>
<tr>
<td align="center"><sub>The device list and the chat side by side</sub></td>
<td align="center"><sub>The same screen in dark mode</sub></td>
</tr>
<tr>
<td align="center"><img src="docs/images/readme/phone-sideways.webp" alt="GlideSend on a phone held sideways: this phone's card and the send buttons on the left, the devices nearby on the right" width="440"></td>
<td align="center"><img src="docs/images/readme/tablet-upright.webp" alt="GlideSend on a tablet held upright: the device list on the left and the chat with a MacBook on the right, with a folder, a reply and a voice message" width="300"></td>
</tr>
<tr>
<td align="center"><sub>A phone on its side: what to send, and the devices beside it</sub></td>
<td align="center"><sub>A tablet held upright keeps the list and the chat side by side</sub></td>
</tr>
</table>

<p align="center"><sub>The layout for a phone on its side needs Android System WebView 105 or later.</sub></p>

<br>

## Right-to-left languages

<table align="center">
<tr>
<td align="center"><img src="docs/images/readme/arabic-devices.webp" alt="The device list in Arabic, mirrored right to left" width="400"></td>
<td align="center"><img src="docs/images/readme/arabic-chat-dark.webp" alt="A chat in Arabic and dark mode, with the folder tree mirrored right to left and an Arabic reply" width="400"></td>
</tr>
<tr>
<td align="center"><sub>Arabic: the whole app mirrors right to left</sub></td>
<td align="center"><sub>Right to left and dark mode</sub></td>
</tr>
</table>

<p align="center"><sub>59 languages, picked in Settings or following the system. File names and addresses keep their own direction inside right-to-left text.</sub></p>

<br>

## Works with LocalSend

GlideSend speaks version 2.1 of the [LocalSend protocol](https://github.com/localsend/protocol), the open protocol of the [LocalSend](https://github.com/localsend/localsend) app. It finds LocalSend devices on the network and sends to them and receives from them like any other device, so a phone with GlideSend can share with an iPhone, an iPad or a computer that runs LocalSend.

Between two GlideSend devices it adds what the protocol leaves out: a chat for each device, forwarding, resuming a broken transfer, and big files sent in parts over several connections at once. A script in this repository sends both ways between GlideSend and the official LocalSend 1.19 command-line tool ([`scripts/interop_test.sh`](scripts/interop_test.sh)).

GlideSend is a separate app, written from scratch in Rust. It is not a fork of LocalSend, and the LocalSend team does not make or endorse it.

<br>

## Speed

The same transfers with GlideSend 0.4 and LocalSend 1.19 over a simulated Wi-Fi link (6 ms round trip, 40 MB/s). Medians of several runs:

| Transfer | LocalSend 1.19 | GlideSend |
|---|--:|--:|
| 2,000 small files (64 MB) | 18.3 s | **3.2 s** (5.7× faster) |
| 50 photos of 4 MB | 5.7 s | **5.25 s** |
| One 256 MB video | 6.7 s | 6.7 s (the link is the limit) |

On real Wi-Fi, between a MacBook and a Galaxy S24 Ultra on the same router, sending big files in parts over 6 connections raised one 256 MB file from 14.4 to **22.4 MB/s** (Mac → phone) and from 13.7 to **18.1 MB/s** (phone → Mac).

<sub>Every run, script and spread is in [BENCHMARKS.md](BENCHMARKS.md). Speeds depend on the devices, the files and the network.</sub>

<br>

## Privacy, security and battery

- **Nothing leaves your network.** No account, no cloud, no advertising or analytics code. Files go straight from one device to the other ([PRIVACY.md](PRIVACY.md)).
- **Encrypted by default.** Transfers use HTTPS with a certificate per device, checked against the fingerprint the device announced. A PIN can guard what you receive, and repeated wrong PINs lock the sender out for a while.
- **Careful with what arrives.** Files stay inside the folder you chose, their sizes are checked against what the sender declared, and free space is checked before a transfer starts.
- **Updates in Settings.** Check GitHub on demand, or choose automatic checks: every 4, 6 or 12 hours, daily, weekly or on every launch. They are off by default, and Settings says when the last check was. Download in the background, pause, resume or cancel in Settings. GlideSend shows the percentage and bytes downloaded, retries interrupted transfers and offers Install after checking the SHA-256. Version history lists every release with its changes. Recognized F-Droid clients manage updates themselves.
- **Light on the battery.** GlideSend works in the background only while Receive is on or a transfer runs, keeps the phone awake only while bytes move, and checks the network less often off screen ([every background job](docs/BATTERY.md)).

<br>

## Platforms

| Platform | Status | Builds |
|---|---|---|
| Android 7.0 or later | ✅ Stable; recent releases checked by automated tests, not on a phone | ARM64 and 32-bit ARM APKs ([guide](docs/ANDROID.md)) |
| macOS 11 or later (Apple silicon), 13 or later (Intel) | ✅ Stable; recent releases checked by automated tests, not by hand on a Mac | `.app` and `.dmg`, with a Share menu extension |
| Windows 10 and 11 | 🚧 Builds, not yet tested on a real machine | x64, ARM64 and 32-bit (x86) portable ZIPs ([guide](docs/WINDOWS.md)) |
| Linux | 🚧 Builds, not yet tested on a real machine | x86-64 and ARM64 `.deb`, `.rpm`, AppImage and archive, signed with GPG, for Ubuntu 22.04, Mint 21, Debian 12, Fedora 36 or later ([guide](docs/LINUX.md), [checking a download](docs/LINUX.md#checking-a-download)) |
| iPhone and iPad | 🚫 Not planned | Use LocalSend there: GlideSend works with it |

<br>

## Planned features

| Area | Status |
|---|---|
| Send files, photos, folders and text; receive several at once; Quick Save for favorite devices | ✅ |
| A chat per device: open any file with a tap, forward, delete with the files, copy texts as they arrive, day dividers, joined and left lines | ✅ |
| Files already received are left out; your own names for other devices; a folder for one device's files | ✅ |
| Search in chats, Media and files, Select all, drafts that are kept | ✅ |
| [Voice messages](#voice-messages) with waveforms and playback speed | ✅ |
| [Clipboard sync, smaller photos](#sending-and-receiving); on computers, a send shortcut and sorting by type | ✅ |
| Share via link and Receive via link, for devices with only a browser | ✅ |
| Resume a broken transfer, by itself once the device is back; big files in parts over several connections | ✅ |
| Fast Mode: a direct Wi-Fi network from an Android phone, with a QR code | ✅ |
| Android: share sheet with your devices in its top row, a Receive tile in Quick Settings, photo picker, Save to any folder, notifications with Accept and Decline, a themed icon | ✅ |
| Mac: the Share menu, Open With, drag and drop, progress on the Dock icon | ✅ |
| Computers: keep receiving with the window closed, from an icon in the menu bar or by the clock, and start at login (off until turned on) | ✅ |
| Three colors, light and dark, and an app icon that follows the color | ✅ |
| Layouts for phones, phones on their side, tablets and computers | ✅ |
| Works with the LocalSend app, checked against its command-line tool | ✅ |
| Updates from inside the app on every platform, checked against GitHub's SHA-256, with a version history | ✅ |
| A walkthrough of the main screen on the first start | ✅ |
| Windows and Linux: notifications with Accept and Decline, and Reply with a text field in the notification (on Linux where the desktop has one, such as KDE Plasma). Not yet tried on a real machine | 🚧 |
| Windows and Linux: send from the file manager's own menu, progress on the taskbar icon, smaller HEIC photos and pictures of videos. Linux also takes the send shortcut under Wayland ([what each desktop has](docs/LINUX.md#what-each-desktop-has)). Not yet tried on a real machine | 🚧 |
| Languages: English and Arabic ✅ · the other 57 being reviewed 🚧 ([how to help](#translating)) | 🚧 |
| A 32-bit ARM (armeabi-v7a) APK for older phones: tried on a 32-bit Android 11 emulator, not yet on a 32-bit phone | 🚧 |
| Windows 10 and 11 (32-bit and 64-bit) and Linux, tested on real machines | 🚧 |
| Releases on GitHub and Obtainium | ✅ |
| F-Droid | 🚧 |
| Sending over a USB cable, with no tethering ([the idea](docs/IDEAS.md)) | ⬜ |
| An iPhone and iPad app | 🚫 the LocalSend app covers them |
| Cloud relay, accounts, ads | 🚫 a local, private app |

<sub>✅ works today · 🚧 in progress · ⬜ not started · 🚫 not planned</sub>

<br>

## Building Instructions
*One workspace builds the app for every platform: the transfer engine (`glidesend-core`), the app (`glidesend-app`) and a command-line tool (`glidesend-cli`).*

* Clone this repository
* Install Rust with `rustup`: it picks the release `rust-toolchain.toml` names
* On a computer, run `cargo run --locked -p glidesend-app`
* For the Mac app and disk image, run `./scripts/macos-bundle.sh` (add `GLIDESEND_MACOS_TARGET=x86_64-apple-darwin` for an Intel build)
* For the Android APK, set up the tools below and run `./scripts/android-bundle.sh`
* Before a pull request, run the same checks as CI:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=1
```

Build time dependencies:

<details>
  <summary>required tools</summary>

  ```
      rustup (it installs the Rust release that rust-toolchain.toml names)
      Dioxus CLI 0.7.10, for bundling the desktop and Android apps
      Android: OpenJDK 21, Gradle 9.1.0, Python 3, the Android SDK (platform 35) and NDK 29.0.14206865
      Android: cargo install cargo-ndk --version 4.1.2 --locked
      Linux: the WebKitGTK and GTK development packages listed in docs/LINUX.md
  ```
</details>

<details>
  <summary>the command-line tool</summary>

  ```
  cargo run --release -p glidesend-cli -- receive -o ~/Downloads
  cargo run --release -p glidesend-cli -- send --peer-ip 192.168.1.20 photo.jpg my-folder/
  cargo run --release -p glidesend-cli -- discover --seconds 6
  ```
  `--alias`, `--device-model` and `--device-type` set how the tool shows on other devices.
</details>

<br>

## Translating

GlideSend has 59 languages. English and Arabic are reviewed by hand; the others are being reviewed, and **corrections and new languages are welcome**. Every text is in [`crates/glidesend-app/i18n/`](crates/glidesend-app/i18n/), one JSON file per language, keyed like `en.json`. To fix or add a language:

* edit `i18n/<language>.json`, or copy `en.json` to a new file such as `i18n/sw.json` for Swahili
* translate the values only; keep every key and the placeholders such as `{alias}` and `{count}`
* for a new language, add one line with its code and its own name to `LANGUAGES` in [`src/locale.rs`](crates/glidesend-app/src/locale.rs)
* check it with `cargo test --locked -p glidesend-app locale`, which fails on a missing key or placeholder
* open a pull request; a partial translation is welcome as a draft

<br>

## About this project

GlideSend is a **personal, independent project**. It is not affiliated with or endorsed by the LocalSend project, whose open protocol it speaks; many thanks to the [LocalSend contributors](https://github.com/localsend/localsend/graphs/contributors) for it.

The project is open to development and **contributions are welcome**:

- **Bugs and ideas:** open an [issue](https://github.com/MohamedRef/glidesend/issues). The diagnostics log in Settings makes a bug much easier to fix.
- **Code:** read [DEVELOPMENT.md](DEVELOPMENT.md) first, then open a pull request. Titles follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`…), and the checks above must pass.
- **Translations:** see [Translating](#translating).

What changed in each version is in the [changelog](CHANGELOG.md) and the [release history](docs/RELEASES.md).

<br>

## License

The code is under [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE), at your option. Third-party code keeps its own license, listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

<br>

<p align="center">
  <b>A ⭐ on GitHub helps other people find GlideSend.</b>
</p>
