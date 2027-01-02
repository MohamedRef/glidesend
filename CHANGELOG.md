# Changelog

## 1.9.6 (2027-01-02)

### Added

- **Files that are here already** are not received twice. A request says how many of its files are on this
  device (same name and size, and not changed since) and leaves them out; a tap takes one again. From a
  device received from without asking, a file is left out only when every byte is the same.
- **Your own names for other devices**: the pencil beside a device's name, in its chat and its info. Only
  this device shows the name, and the device's own stays under it.
- **A folder for one device's files** ("Folder for its files", in its chat's ⋮ menu). It is optional: without
  one, files go to the usual folder. It needs an encrypted connection on both sides, which proves who sends.

### Known limits

- A file that comes without asking is compared once it has arrived, so it still takes its time on the
  network; it is only not kept twice.
- Tested with automated tests and a real transfer to the Linux app. Not tried on a phone or tablet, on a Mac
  or on Windows.

## 1.9.5 (2027-01-01)

### Added

- **Sending from a browser** ("Receive via link"): a Stop button, the percent sent and the time left. The
  browser asks before the page is closed in the middle of a transfer (Safari on iPhone may not ask), and the
  device is free for the next one right away.

### Fixed

- **Manual sending** takes an address pasted with its port, as Troubleshoot shows it
  ("192.168.1.20:53317"); the port goes to its own field.
- **Favorites on another network or behind a VPN** are asked at their last address when the app starts and
  at every scan, so they show as on the network without sending to them first.

### Known limits

- Tested with automated tests, and the browser page in Chromium in Arabic and English. Not tried on a real
  phone or tablet, in Safari on iPhone or over a real VPN.

## 1.9.4 (2027-01-01)

### Changed

- **Arabic:** every text is standard Arabic instead of Egyptian dialect: the app, the browser pages and
  the release notes. Numbers take the right form, and a chat's status line fits on small phones.
- **Finnish:** clearer words for transfers, clipboard settings and browser sharing. Thanks to Ewoc2026.
- **57 languages:** wording corrected in a review of every language. Left-out files are counted with
  plural forms, and the port message and the battery log say the same thing everywhere.

### Fixed

- **Short messages** at the bottom of the screen were never wider than half of it, so on a phone one
  sentence took four lines or more and was gone before it could be read. They now use the whole width.
- **Finnish, Android:** two different buttons were both called "Sulje". Both buttons of the notification
  show in full.

### Known limits

- Tested with automated tests on every system, and by hand on an Android 15 emulator in Arabic and
  Finnish. Not tried on a real phone or tablet, and the corrected languages were not checked by native
  speakers.

## 1.9.3 (2027-01-01)

### Fixed

- **Android, Save media to gallery:** photos and videos inside a received folder stay in that folder,
  so copying or moving it takes everything. Those sent on their own still go to Pictures/GlideSend.
- **Android, Save media to gallery:** received photos and videos show in the gallery right away. Until
  now they could stay out of it until Android looked through the storage by itself.
- **Sync clipboard:** turning it off also turns off **Copy texts automatically** if syncing had turned
  it on, so GlideSend asks before that device's texts arrive again. If you turned it on yourself, it
  stays on. For a device that was syncing before this version, turning syncing off turns both off.

### Known limits

- If you turned Sync clipboard off in an older version, Copy texts automatically may still be on for
  that device: check it in the chat's menu.
- Tested with automated tests on every system, and by hand on an Android 15 emulator. Not tried on a
  real phone or tablet.

## 1.9.2 (2027-01-01)

### Fixed

- **Android 12 and later:** GlideSend no longer closes when the system's colors change, such as with
  a new wallpaper. If Android ever re-creates its screen for another change, GlideSend opens again
  on its own.

### Known limits

- Tested with automated tests and on an Android 15 emulator. Not tried on a real phone or tablet.

## 1.9.1 (2027-01-01)

### Changed

- **Android:** the 32-bit and the 64-bit APK each have their own internal version number, so F-Droid
  can offer GlideSend to both kinds of phones. Updates install over older versions as before.

### Fixed

- **Android, phones whose web view was never updated:** dialogs and the navigation bar take the
  whole width of the screen, and the button at the end of a device's row is in its place. Back goes
  one step back instead of leaving the app, and the walkthrough opens on the first start.

### Known limits

- Tested with automated tests and on emulators: the 64-bit APK on Android 15, the 32-bit one on
  Android 11. Not tried on a real phone or tablet, 32-bit phones included.
- On web views older than Chrome 84, buttons and texts in a row still sit close together. Updating
  Android System WebView fixes it.

## 1.9.0 (2026-12-31)

### Added

- **Updates:** automatic checks every 4, 6 or 12 hours, and a line that says when the last check
  was.

### Changed

- **Updates:** "Every 3 launches" and "Every 4 launches" are gone. Whoever had one of them now
  checks every 6 hours.

### Fixed

- **Settings:** pressing Settings in the menu from inside one of its pages goes back to the list of
  pages.
- **Sending many files:** a receiver that takes only a few connections at once no longer ends the
  send halfway, or stays busy after one that failed.
- **Android, work profile and other users:** received files go to that profile's own
  Download/GlideSend and photos to its gallery. Before, they stayed inside the app, with a message
  about a Storage permission that Android does not offer there.
- **Android:** opening a text field no longer makes Android's web view contact Google.

### Known limits

- Tested with automated tests, on an Android 15 emulator with a work profile, and in the app on a
  Mac. Not tried on a real phone or tablet, or on a real Windows or Linux PC.

## 1.8.2 (2026-12-31)

### Fixed

- **Phone on its side:** what to send is on one side and the devices are on the other. Before, no
  device was in view.
- **Tablets:** more devices show at once, and an upright tablet has the list and the chat side by
  side.
- **Linux, GNOME on Wayland:** syncing the clipboard no longer takes the focus from the window you
  type in, and needs no extra tools.
- **Mac:** the menu bar is in the app's language and changes with it.

### Known limits

- Tested with automated tests, and in the app on Linux. Not tried on a phone, a tablet, a real
  Windows PC, a Mac or a full GNOME desktop.
- The new layout for a phone on its side needs Android System WebView 105 or later. An older one
  keeps the previous layout.

## 1.8.1 (2026-12-31)

### Fixed

- **Receiving:** a file counts as saved only once it is on the drive. A full or missing drive, or a
  file too big for it, is said on both sides at once. A slow drive no longer holds up other devices.
- **Sending:** a file that changed or cannot be read fails alone and the rest go on. A broken send
  goes on by itself, also with a PIN, and Retry works after a restart.
- **Finding devices:** the search starts again after sleep and when the network changes.
- **Browser pages** keep working when files are added or removed, and a broken download goes on from
  where it stopped.
- **Android:** GlideSend goes on sending and receiving when it is swiped out of Recents (Android 8
  and later). Android 7 to 10 asks for Storage and saves in Download/GlideSend. Sent files still
  open after a restart, and text copied while the app was closed is synced when it opens.
- **Voice messages** can be recorded on Windows. A recording that ends by itself is kept.
- **Notifications** also come when GlideSend starts at login without a window. A reply that was not
  delivered is said.
- **Search** finds Arabic, Persian and Latin digits, accents and other Arabic spellings.
- **Linux:** the packages are built to run on Ubuntu 22.04, Mint 21, Debian 12, Fedora 36 and later. Copy and
  paste need no extra tools.
- **Windows, Mac and Linux:** the computer stays awake while files move, the window cannot get lost,
  and an update no longer fails because of the user's name on Windows.
- **Settings:** a PIN being typed is kept when you go back. When the drive of the save folder is away,
  Settings says where files go meanwhile.
- **Arabic:** file and device names keep their order, and connection errors are translated.
- The Android app is about 0.4 MB smaller to download. It no longer carries photo decoders that only the computer
  apps use.

### Known limits

- Tested with automated tests, and in the app on Linux. Not tried on a phone, a real Windows PC or a
  Mac. Check a transfer once after you swipe the app out of Recents.
- A send in which one file failed shows as Failed, although the other files arrived.

## 1.8.0 (2026-12-29)

### Added

- **Open any file in a chat with a tap,** sent or received. Files you sent open from where you
  picked them, also in Media and files. On computers, folders you sent open too.
- **On Android, every type of file opens,** including APKs and files of an unknown type. Text files
  such as `.md` are offered to text apps. Android still asks before it installs an APK.

### Known limits

- A file shared into GlideSend from another app opens only until GlideSend restarts. After
  that, a line says it can no longer be opened.
- On computers, programs, installers and archives open their folder, never themselves.
- Tested with automated tests on computers. Opening files has not been tried on a phone.

## 1.7.0 (2026-12-27)

### Added

- **Reply in the notification on Windows and Linux,** as on Android and a Mac. It needs Windows 10
  1903 or later, or KDE Plasma or SwayNotificationCenter on Linux. On other Linux desktops, Reply
  opens the chat.
- **Send from the file manager.** On Windows, GlideSend is in Explorer's Send to menu. On Linux it is
  in the menu of Files, Nemo, Caja, Thunar and Dolphin. If you delete the entry, it stays deleted.
- **Progress on the app's icon:** on the taskbar button on Windows, and in the dock of KDE Plasma,
  Ubuntu, Dash to Dock and Plank. On Linux it needs the deb or rpm package.
- **Send shortcut on Linux with Wayland:** KDE Plasma, GNOME 48 or later, and Hyprland.
- **Smaller photos take HEIC on Windows and Linux.** Windows needs its HEIF and HEVC extensions, and
  Linux needs libheif's tools. Without them, the photo is sent as it is.
- **Pictures of videos in chats on Windows,** without FFmpeg.

### Fixed

- Windows notifications appear when a button's text has an apostrophe, as in some languages.
- Linux packages: the deb names the packages it needs, and the menu entry says GlideSend instead of
  GlidesendApp.
- Start at login on Linux works when the program's path has a dollar sign, a quote or a backslash.

### Known limits

- Tested on a Linux computer with stand-in desktop services, and with automated tests on Windows. Not
  tried on a real Windows PC, or a real KDE, GNOME or Hyprland desktop. HEIC photos and pictures of
  videos on Windows have no automated test.

## 1.6.0 (2026-12-27)

### Added

- **Waveforms for voice messages.** Bars move with your voice while you record. In the chat, a voice
  message shows its waveform and length before it plays, and fills as it plays. Drag it to move, and
  choose 1×, 1.5× or 2×. Other audio files get the same bar; files over 12 MB show plain bars.
- **Recordings survive a closed app.** If GlideSend closes while you record, the recording comes back
  as a draft in the same chat at the next start.
- **Share via link** shows file sizes and has light and dark mode.
- **Settings › About** links to the project on GitHub.

### Changed

- Starting one audio file pauses the others.
- GlideSend deletes its own copy of a voice message or pasted picture once no message, draft or queue
  uses it. Files you picked are never touched.

### Fixed

- **Receive via link:** when one file fails, the rest still go. Each file shows its result, and Send
  again sends only the failed ones.
- Voice recording on Linux no longer gives an empty file on some computers.

### Known limits

- Tested on a Linux computer and in Chromium with a test microphone. Not tried on a phone, a Mac or
  Windows.

## 1.5.0 (2026-12-26)

### Added

- **Select all, in every list.** Tick everything at once in a chat, in Media and files, in an
  incoming request, in the folder window and in the Apps window.
- **Pick single files out of a message** to forward or delete them. Texts you picked can be copied.
- **Media and files:** press Select, hold or right-click to pick several, then Forward or Delete.
- **Paste on Home** takes files, pictures or text, and the card shows small pictures of the files.
- **Drafts:** a "+N" button shows the rest of the files, and Clear selection empties the draft.
- **Keyboard:** while selecting, Ctrl+A (Cmd+A on a Mac) selects all, and Delete asks to delete.

### Changed

- Long lists open faster. In a chat with 10,000 files on a computer, the delete window opened in
  0.9 seconds instead of 3.3.

### Fixed

- Actions on several devices reach only the devices shown on screen. Before, a picked device hidden
  by a filter was still changed or deleted.
- Short messages at the bottom of the screen no longer cover the action buttons.

### Known limits

- Tested on a Linux computer only. Not tried on a phone, a Mac or Windows, including pasting a
  picture on Android and holding by touch in Media and files.

## 1.4.1 (2026-12-25)

### Changed

- **Small files go faster between GlideSend devices.** In a test on a computer, 2,000 small files
  took about half the time.
- **Folders with thousands of files** are much lighter on the device that receives them.
- **Long chats and Media and files open faster.** Older messages and pictures load as you scroll.
- **Updates offer the newest release.** Check now stays available after an update was found, and
  Download takes the newest one.
- The history keeps the newest 500 messages of each chat, at most 2,000 in all.
- Clearer Arabic wording, and correct counts in every language.

### Fixed

- **Sends survive a weak connection.** Files and parts that break off are sent again, and what
  arrived stays. If the receiving device runs out of space, the sender says so.
- **Devices are found on every network this device is on,** and sooner. On Android they are also
  found while Receive is off and GlideSend is on screen.
- **Chats, favorites and settings survive a damaged file.** GlideSend keeps a copy of each and reads
  it when needed.
- Long drafts, and words typed just before quitting, are kept. Leaving a chat while recording keeps
  the recording above the message field.
- Clipboard sync waits up to two minutes for a device that is not found yet, and the newest text
  stays.
- Large text no longer overlaps or gets cut off.
- Addresses and PINs can be typed in Arabic digits.
- Errors about files that cannot be read or saved are in plain words, in every language.
- Menus, tabs and Manual sending work from the keyboard, and screen readers name every field.

### Known limits

- These changes passed automated tests on computers. They have not been tried on a phone, a Mac or
  Windows, nor between two devices on real Wi-Fi.
- Broken sends are repaired best when both devices have 1.4.1.

## 1.4.0 (2026-12-23)

### Added

- **Voice messages.** When the message field is empty, a microphone takes the place of Send. Record,
  then send or delete. Voice messages and audio files play in the chat. A recording can be up to
  15 minutes long.
- **Broken sends go on by themselves.** When the connection to a GlideSend device breaks, the send
  continues from where it stopped once the device can be reached again. A send that was declined or
  cancelled does not.
- **Clipboard sync.** Turn on Sync clipboard in a chat's ⋮ menu to send the text you copy to that
  device. Turn it on on both devices to sync both ways. It is off by default, and leaves out
  passwords that a password manager marked as secret. On Android, GlideSend reads the clipboard only
  while it is on screen.
- **Send shortcut (computers).** Choose a device in Settings › Send, then press Ctrl+Alt+G on Linux,
  Ctrl+Alt+Shift+G on Windows or ⌥⌘G on a Mac to send what you copied last: files, a picture or
  text. It is off by default and not available on Linux with Wayland.
- **Smaller photos.** Settings › Send can send photos as smaller JPEGs, at most 2048 pixels on the
  longer side and without the place they were taken. It is off by default, and your originals are
  not changed.
- **Version history.** Settings › Updates lists every release with its changes, and links to GitHub.

### Changed

- **Settings** opens as a list of pages with a search field. Wide windows show the list and the open
  page side by side.
- **Tap a received photo, video or document** to open the file itself. Another button opens its folder.
- **Messages can have several lines.** On computers, Enter sends and Shift+Enter starts a line. On
  phones, Enter starts a line.
- **Unsent messages are kept.** Words you typed and files waiting in a chat are still there after
  GlideSend closes, unless Save to history is off.
- **Received files keep the date of the sender's file,** so they may not appear first in a folder
  sorted by date.
- Lists of up to 10 MB, about 40,000 files, can be sent at once. A longer list gets a clear message.

### Fixed

- Cancel works while photos are being made smaller. A broken connection is no longer shown as declined.
- Devices are found again after this device joins another network.
- The device list says when Receive is off and lets you turn it on. A wrong PIN is named as such.
- Enter presses the button that has the focus, so on Decline it declines. Windows and file lists can
  be used from the keyboard.
- A notification reply that could not be sent is kept. Messages still waiting when GlideSend closes
  are kept as not sent.
- If an update in place cannot finish, the previous files are put back.

### Known limits

- These changes passed automated tests on computers. They have not been tried on a phone, and the
  send shortcut has not been tried on Windows or a Mac.
- On Windows and Linux, HEIC photos are sent as they are, even with Smaller photos on.

## 1.3.1 (2026-12-19)

### Changed

- **Attach before you send.** Pictures pasted into a chat and files picked there no longer go
  at once. They wait above the message field, where the cross on each takes it out. Add more,
  type a caption if you like, and Send sends them together, with your words right after them.

## 1.3.0 (2026-12-19)

### Added

- **Search inside a chat.** Tap the magnifier in a chat's top bar. Typing jumps to the newest
  match and shows how many there are; the arrows, Enter and Shift+Enter step to older and newer
  ones. The words found are highlighted, with the same Arabic spelling rules as the chats search.
- **Media and files.** Open it from a chat's ⋮ menu: the chat's photos and videos in a grid and
  its other files in a list, the newest first. Tap one to open it, or its chat button to go back
  to its message.
- **Paste pictures.** Paste a picture into the message field to send it: from the keyboard's
  clipboard on Android, or with Ctrl+V or Cmd+V on a computer.
- **Sort received files by type (computers).** Settings › Receive can move received photos,
  videos, music and documents into a GlideSend folder in Pictures, Videos, Music or Documents.
  It is off by default. A received folder keeps its structure, and a folder you picked wins.

## 1.2.0 (2026-12-17)

### Added

- **Update controls in Settings.** Use the icons beside the progress bar to pause, resume or
  cancel. The bar shows the percentage and download size. On Android you can follow progress
  in a notification while using another app.
- **Release notes.** Expand What's new to browse the download table and links. On phones, swipe
  sideways to see other platforms while the processor column stays visible.

### Fixed

- **Interrupted downloads.** GlideSend retries using GitHub's download and asset links. After a
  restart, check for updates to resume a matching download. GlideSend checks the file size and
  SHA-256 before offering Install.

## 1.1.1 (2026-12-17)

### Fixed

- **Chat search.** On phones, results stay visible above the keyboard. Arabic searches match
  more spellings of hamza and alif, including combining marks. Results stop at 200 matches.
- **Thumbnails.** Replaced or deleted files no longer keep their old previews when reopened.
  Very short videos get a preview even when FFmpeg finds no frame one second in.
- **Notifications.** A request that needs you to choose which files fit opens the app without
  offering a reply before the files arrive.
- **Background settings.** If the system reports an error removing the login entry, GlideSend
  keeps both switches on and tells you what happened.
- **Windows transfers.** Windows can now receive large files in parallel parts from GlideSend
  and resume interrupted transfers.

## 1.1.0 (2026-12-17)

### Added

- **Devices in Android's share sheet.** The devices you send to most appear in the system share
  sheet (Android 10 and later) and when you hold the app icon. Picking one sends straight to it.
- **Receive tile in Quick Settings (Android).** Tap it to turn Receive off, or to open GlideSend
  with Receive on.
- **Photo and video thumbnails in chats.** Photos and videos show a small picture instead of an
  icon. On computers, video thumbnails need Quick Look (Mac) or ffmpeg (Windows and Linux).
- **Keep running in the background (computers).** Closing the window keeps GlideSend receiving,
  with its icon in the menu bar or by the clock. GlideSend can also start when you log in.
  Both are off by default. On Linux the icon needs libayatana-appindicator3.
- **Search in chats.** Find devices by name, texts by their words and files by their names. A
  result opens its chat on that message. Arabic letters match with or without hamza and
  diacritics.
- **Reply from a notification.** On Android and Mac, type a reply in the notification of
  something received, and it goes back without opening the app. On Windows and Linux, Reply opens
  the chat ready to type. Notifications set to Private have no Reply.

### Changed

- **Security.** A share goes straight to a device only when GlideSend offered that device in the
  share sheet. On Windows, start at login runs reg.exe from the system folder.

## 1.0.4 (2026-12-12)

### Added

- **Updates in Settings.** Download an update and keep using GlideSend. See the percentage and
  downloaded size alongside the total, cancel a download, or install when you are ready.
- **Optional update checks.** Check daily or weekly while the app runs, or every one, three or four
  launches. Automatic checks are off by default. A dot on Settings points to an available update. Downloads and installation
  still need a tap. Store-managed copies keep using their store.

### Changed

- **Phone layout.** The update controls have larger touch targets on Android. Release notes expand
  inside Settings, and the update panel adapts to narrow screens and right-to-left languages.

## 1.0.3 (2026-12-12)

### Fixed

- **Encrypted transfers.** GlideSend no longer retries over HTTP when a secure connection fails.
  If a device no longer appears, turn on encryption on that device.
- **Device discovery.** GlideSend limits each device description to 64 KiB to keep memory use
  in check when several devices answer together. This limit does not apply to files.
- **Android network settings.** Only the app's own local WebView address can use HTTP.
  Update checks and downloads require HTTPS on all platforms.

## 1.0.2 (2026-12-12)

### Added

- **F-Droid.** The Android build is now reproducible: F-Droid builds the same APK from the tag and
  ships it signed with our key, so a copy from GitHub and a copy from F-Droid update each other.
  A copy that an F-Droid client installed has no Settings › Other › Updates; the store updates it.

### Changed

- **The update window shows only what changed.** The list of files to download, which the app
  picks itself, is left out. Release notes are now plain text, one line per point, so they read
  the same in the app and on GitHub.

## 1.0.1 (2026-12-12)

### Fixed

- **Settings › Language** showed System each time Settings opened again, whatever language was
  picked. The app itself was in the picked language; only the list showed the wrong entry.
- **The receive PIN and Receive via link** were lost when GlideSend closed. They are now kept,
  like every other setting.

### Changed

- **All 59 languages are complete.** The 154 texts added since 0.5 (updates, the walkthrough,
  logs, notifications and more) showed in English everywhere except Arabic. They are now
  translated into every language.

## 1.0.0 (2026-12-11)

The first stable release, for Android, macOS, Windows and Linux.

### Added

- **Updates on request.** Settings › Other › Updates › Check now asks GitHub for the latest
  release. The file for this device is used only when its SHA-256 matches the digest GitHub
  publishes:
  - **Android:** the APK goes to Android's installer, after a check that it is GlideSend signed
    with the same key.
  - **Mac:** the app is replaced after a check that it has the same signature.
  - **Windows ZIP, Linux tarball and AppImage:** they replace their own files and start again.
  - **`.deb` and `.rpm`:** the system installer opens.
- **A walkthrough of the main screen** on the first start, one part at a time, the rest of the
  screen dimmed. Settings › Other › Walkthrough shows it again.
- **Notifications with Accept and Decline on Windows and Linux**, as on Android and the Mac:
  toasts on Windows, the desktop's notification service on Linux.
- **Logs:**
  - Extra logs (battery use, sending and receiving, finding devices) under Settings › Advanced
    › Developer options, off by default.
  - A crash is always logged, and its log is offered at the next start. Holding About opens the
    log.
- **Signed Linux packages.** Each Linux package comes with an OpenPGP signature (`.asc`), and
  a signed `SHA256SUMS` covers every file of the release. The key and how to check a download
  are in [docs/LINUX.md](docs/LINUX.md#checking-a-download).
- **More packages:**
  - Android for 32-bit phones (`armeabi-v7a`).
  - Windows for 32-bit PCs (`x86`).
  - The Mac app for Intel as well as Apple silicon.

### Changed

- **A new Android signing key.** Builds from before 1.0.0 must be uninstalled once before this
  one installs. Every later release uses the same key, so updates install over it.

## 0.5.55 (2026-12-11)

### Fixed

- **Changing the color no longer closes GlideSend on Android.** Switching the launcher alias
  closes the app's window on One UI, so `glideSendShowColor` only notes the color and the switch
  happens in `onStop` when the person left the app: the screen still on, and GlideSend's own
  activity on top of its task (not a picker, the share sheet or a permission question over it).
  The app's colors still change at once.

## 0.5.54 (2026-12-11)

### Fixed

- **The Android icon takes the color picked in Settings.** R8 dropped `glideSendShowColor` from
  release builds (Rust reaches it by name over JNI and it was missing from the keep rules), so
  the launcher icon stayed indigo in 0.5.51–0.5.53. It is kept now, and a test checks that every
  activity method Rust calls by name is in the keep rules.

## 0.5.53 (2026-12-11)

### Fixed

- **The All, Online and Favorites chips always show**, also with no device on the network; they
  were hidden whenever the list had no row at all.
- **Refresh checks the devices listed on the spot** (`check_devices_now`): each is asked for its
  `/info` at once, and one that does not answer within 2 s leaves right away, instead of after
  two unanswered rounds of the presence check (20–30 s). The scan for new devices runs as before.
- **Wi-Fi lost or changed**: the address check (every 3 s on screen) has the devices checked at
  once, and with no local network left (`local_ipv4_networks` empty) all of them leave at once.
- The port notice says "this device" instead of "this computer" (it shows on phones too).

## 0.5.52 (2026-12-11)

### Changed

- **The Mac app keeps its permissions across updates.** macOS ties what the user allowed (the
  Downloads folder, notifications, the Share extension) to the app's signature, and the ad hoc
  one changed with every build, so each update asked again. `scripts/macos-bundle.sh` now signs
  with the maintainer's own certificate ("GlideSend Code Signing", in its own keychain named in
  `~/.glidesend/macos-sign.env`) when it is there, else ad hoc as before. The designated
  requirement is now the bundle id and that certificate. This version asks once more.

## 0.5.51 (2026-12-11)

### Changed

- **A new logo**: a bold, round-ended "G" turned 12° to the left, white on a squircle
  (`scripts/icon/brand.py` draws it; `scripts/icon/make_icons.sh` writes every icon from it, the
  Windows `.ico` included). The notification icon and the receive emblem take the "G" too.

### Added

- **Colors** (Settings › General › Color): indigo, the logo's and the new default, teal (the
  colors until now) and coral. Each is a Material 3 scheme in light and dark (`data-accent` in
  main.css), and the page opens on its background from the first paint.
- **The app icon follows the color**: on Android the launcher icon (one activity-alias per color,
  only the chosen one enabled; some home screens drop the shortcut on a change), on a Mac the
  Dock icon while GlideSend runs (the bundle keeps indigo), on Windows and Linux the window and
  taskbar icon.
- **Themed icons** (Android 13+, One UI): the monochrome layer is the new "G", so the launcher
  paints it in the system's colors.
- The receive page in a browser and Android's own colors (status bar, splash) are indigo.

## 0.5.50 (2026-12-11)

### Changed

- **Ready for a public release**: the package and bundle ids (`dev.glidesend.app`), the crates
  (`glidesend-core`, `glidesend-app`, `glidesend-cli`), the folders (Download/GlideSend on
  Android) and the Fast Mode networks (`DIRECT-GS-GlideSend-…`) took their final names.
- **On Android, this version installs as a new app** beside the earlier test builds: Android keeps
  each app's data to itself, so its chats start empty. The test build can be uninstalled.

## 0.5.49 (2026-12-10)

### Changed

- **The device list is ordered by the latest exchange** (a send, a receive, a Fast Mode link):
  devices on the network no longer jump to the top; each keeps its place, marked by its green
  dot. Requests and transfers under way, and pinned chats, still come first.
- **GlideSend opens on the Online chip.** The chip picked stays until the app closes. In the
  first seconds, while devices are still being found, an empty Online list says it is looking.

## 0.5.48 (2026-12-10)

### Fixed

- **A finished send keeps its files open to forward** while the app runs, instead of letting go
  of them as it ended: files shared in from another app, which Android opens to GlideSend only
  until it stops, can be forwarded right after they were sent. The latest 300 sent files stay
  open; older sends let go of theirs.

## 0.5.47 (2026-12-10)

### Fixed

- **A sent file that this device had received goes on from its own copy.** When Android does
  not keep a pick open (a file shared in from another app, or a refused grant), the send records
  where this device saved the received file of the same name and size; older sends get it when
  the history loads. Forward opens it there, through the picked save folder on Android.

### Added

- **The log notes each pick:** how many files came, how many were kept open to forward later,
  and the reason Android gave for any it did not keep.

## 0.5.46 (2026-12-10)

### Added

- **Sent files can be forwarded after a restart.** The history keeps where each sent file was
  picked: its path on a computer; on Android, the picked item, which GlideSend asks Android to
  keep open to it (the latest 200 files, so the save folder's own permission is never pushed
  out of Android's limit). Forward opens it there again, or says it is no longer on this
  device. Files shared into GlideSend from another app are open to it only until it stops, and
  files sent before this version have no place kept: those still say they cannot be sent again.

### Changed

- **Forward opens whenever messages are picked**, also when none of them can go: its sheet says
  why for each file.

## 0.5.45 (2026-12-10)

### Changed

- **The devices below one that leaves Forward slide up into its place** with their own easing,
  once it has faded out, the gap between rows included, so nothing jumps when it goes. One that
  comes online opens its place first, pushing those below down, then fades in.

## 0.5.44 (2026-12-10)

### Changed

- **Forward shows that its devices are online**: each has the device list's green dot, and a
  refresh button beside "Send to" (beside the title for a single message) looks for devices
  again. With none online it says so, instead of "No other device is nearby".
- **Devices fade in and out of an open Forward sheet.** One that goes offline fades out where
  it is, then its row closes up; one that comes online opens its row and fades in. With reduced
  motion they simply appear and go.

## 0.5.43 (2026-12-10)

### Added

- **Accept and Decline on a request's notification**, on a Mac and on Android. The request is
  answered right there, and GlideSend is not opened or brought forward. Accept asks to unlock
  the device first. A request too big for the free space has no buttons: a tap opens its card,
  which offers what fits. A tap on the notification itself still opens that chat.

### Fixed

- **Forward lists the chat's own device.** It was left out, so forwarding in the chat with the
  only device online said no device was nearby. It now comes first, marked "This chat".

## 0.5.42 (2026-12-10)

### Added

- **Picking messages in a chat.** A long press on a message (a right-click on a computer), or
  "Select messages" in the chat's ⋮ menu, puts ticks beside the messages. The top bar shows how
  many are picked and Select all; Forward and Delete take the typing box's place.
- **Forward lists each file first**: on this device (and where), a text, or left out because
  it is no longer on this device, did not finish, or can no longer be sent again from here.
  The files of messages next to each other go as one send.
- **Delete lists the received files**, each with its own tick and All, none ticked until you
  tick them, to delete them from this device too. A file already gone says so. Files you sent
  are never touched: they are your originals.

### Changed

- **Every word the app shows comes from its language files** (`crates/glidesend-app/i18n`),
  by name, with English as the base; the browser pages too. Counts follow each language's
  plural rules, so Arabic now reads "المحادثتين" and "12 محادثة".

### Fixed

- **Deleting always says what went.** The line after a delete, and the move of ticked files to
  the Trash, ran in the dialog that had just closed and could be dropped with it.

## 0.5.41 (2026-12-10)

### Changed

- **Joined and Left lines in a row fold into one line.** Three or more of them with nothing
  between them show as "8 updates · 23:04 – 23:06"; a tap shows them in place as before, and
  another folds them again. One or two stay as they are, and a message, a file, a Fast Mode
  line or a new day starts a new run. Nothing is removed.

## 0.5.40 (2026-12-09)

### Fixed

- **A fast transfer shows its speed.** A finished transfer showed no speed when the receiver
  counted it as shorter than 0.2 s, and its clock started only at the first progress report,
  about 0.1 s in: a 7 MB file that arrived in 0.3 s showed its size alone. The receiver now
  counts from the moment it lets the transfer in, and a finished transfer shows its speed
  however short it was. A running one still waits 0.2 s before showing a figure.

## 0.5.39 (2026-12-09)

### Changed

- In Arabic, the Close and Dismiss buttons read "غلق" instead of "قفل".

## 0.5.38 (2026-12-09)

### Added

- **Settings › Diagnostics › Log.** GlideSend writes down what it does: Receive turned on and
  off, devices joining and leaving, each request it sends and receives with its answer and how
  long it took, transfers starting, breaking off and ending, connections that failed or were
  turned away, notification taps, and a status line every few minutes (every 30 seconds while
  a transfer is open). A transfer that hangs shows as a request with no answer. The log keeps
  about 2 MB on the device and opens at its newest lines. **Share** sends it with one tap
  (Android's share sheet; on a Mac it is saved and shown in Finder), **Save to Downloads** keeps
  a copy, **Copy** and **Clear** do what they say. On Android the same lines go to the system log
  (`adb logcat -s GlideSend`), and a crash inside the app is written down with where it
  happened.

### Changed

- The battery log moved to the new Diagnostics section of Settings.

## 0.5.37 (2026-12-09)

### Changed

- **Exit under Android's notification turns Receive off and ends every GlideSend process.**
  Before, Exit closed the app but kept Receive as it was, so GlideSend took up receiving again
  at its next start. Receive is now saved as off first, and any other GlideSend process (one
  that relaunches the app) is ended too. Until it is opened again, no other device finds it.

## 0.5.36 (2026-12-09)

Windows and Linux builds only.

### Fixed

- **The window shows GlideSend's icon** in its title bar, the Windows taskbar and the Linux
  window list. It showed the Dioxus logo, the framework's default.
- **Linux runs one GlideSend at a time**, as Windows does since 0.5.35: opening it again brings
  the open window forward. Only the same user's GlideSend is asked; another user's is left alone.

## 0.5.35 (2026-12-09)

A Windows build only.

### Fixed

- **Windows runs one GlideSend at a time.** Opening it again brings the open window forward,
  also when it is minimized, instead of starting a second copy beside it.
- **The Windows app has GlideSend's icon** in File Explorer and its version in the file's
  Properties. It had a blank icon when built on a Mac.

## 0.5.34 (2026-12-09)

### Added

- **Delete a message from a chat, and the files it brought if you want.** Every finished message
  has a delete button (an icon). For a message you received, the dialog offers to delete its
  saved files from this device too, unticked until you tick it, with their size: on a Mac and
  Linux they go to the Trash, on Windows to the Recycle Bin, on Android they are deleted for
  good (the dialog says which). Folders a received folder made go with its files when they are
  left empty. For a message you sent, only the chat entry goes: the files you sent are your
  originals and are never touched. Deleting whole chats offers the same tick box for the files
  received in them, and a line afterwards says what went.
- **Text or a link shared to GlideSend from another Android app** now waits for a device as a
  message, as shared files do. It did nothing before.

### Security and privacy

- **A device that may be pretending is marked.** A device that once proved who it is (favorite
  or not) is remembered; another device claiming its name without proof shows *Not verified*,
  and auto-copy takes texts only from devices that proved themselves.
- **Floods are capped.** One waiting request per address, a 256 KiB cap on what a request may
  show, at most 30 messages a minute from one address without asking, a PIN lockout across all
  addresses after 30 wrong PINs in 5 minutes, and an upload that stalls for a minute is closed.
  Discovery answers each address at most once in 30 seconds.
- **Fast Mode sends what is waiting only to the first device that joins.**
- **Names cannot hide what they are.** Device and file names lose hidden direction and
  zero-width characters before they are shown, the real extension of a file is never cut off,
  and every name Windows reserves (COM0–9, LPT0–9 and their ¹²³ forms) is renamed.
- **A warning when received files include a program** ("open it only if you trust who sent
  it").
- Received files are marked as downloaded (quarantine on the Mac, Mark of the Web on Windows).
- Android: GlideSend's private files are left out of backups, and a share of a `file://` path or
  of GlideSend's own files is refused. Linux: the private folder is readable by you alone.
- Connections that arrive on the phone's mobile-data link are dropped: receiving stays on the
  local network.
- GlideSend still sends nothing to any server: it only talks to devices on your network.

### Fixed

- **Windows shows chat times in local time, with the date.** They were in UTC.
- **Copy, paste and opening links work on Windows and Linux** (Linux uses wl-copy, xclip or
  xsel, whichever is there).
- **Forward and auto-copy work for files saved in a folder picked on Android.**
- **A folder whose name a file already has in the save folder is saved beside it**
  ("Trip (1)"), instead of stopping the transfer.
- A file whose last reply got lost is no longer reported as declined when the sender tries it
  again.
- Linux: a file name that is not valid UTF-8 keeps its name instead of becoming
  "unnamed.bin".
- Windows: the free-space check before receiving works.
- Show in folder: Mac app bundles are revealed, not opened, and Windows paths with spaces or
  commas select the file.

### Faster

- Progress is redrawn at most ten times a second, and the progress bar no longer animates, so
  the screen does less work during a transfer.
- The receive server checks for old sessions once every 30 seconds when idle instead of twice a
  second.

## 0.5.33 (2026-12-09)

### Fixed

- **"Turn off Receive" on Android's notification answers at once.** Receive went off at the tap,
  but with no transfer the notification looks again only every 10 seconds, so it stayed for
  seconds with nothing to show the tap was taken. Now the button goes as it is tapped, and a
  change to Receive (there or in the app) updates the notification right away: it goes, unless
  files are still moving.

## 0.5.32 (2026-12-09)

### Changed

- **A device sending to you is first in the list, and its row says what is happening.** A label
  at the top of the row reads *Waiting for your answer* (a request), *Receiving* or *Sending*
  (with the chat's own progress bar and how much of how much), *Waiting for … to accept* or
  *Waiting for its turn*, in the words its chat uses. The Online and Favorites chips never hide
  a device with something under way.

### Fixed

- **A tapped notification opens its chat.** Android's notifications now open GlideSend with an
  intent of their own: with the launcher's, Android could just bring a running GlideSend forward
  and drop the chat it was asked to open. The notification that stays while files move opens the
  chat of the device they move with (when they all move with one).
- **In the app, a tap anywhere on a request banner or on a "2 files from…" / "Message from…"
  message opens its chat**, not only a tap on the banner's text. Its buttons keep doing what they
  say.

## 0.5.31 (2026-12-09)

### Changed

- **The device list starts near the middle of a phone's screen.** On a phone the top of the
  main page takes less room: the device's name is smaller and breaks between words, its badges
  take a row of their own under it, Quick Save fits on one line with an ⓘ that opens its
  explanation, and the send tiles are shorter. Wider windows keep the explanation in view.
- **Send GlideSend is a tile** with File, Media, Paste, Folder and App instead of a full-width
  row. Its dialog says what it is for: giving the app to someone who doesn't have it.
- **No Text tile on phones.** A chat's message box sends text there; computers keep the tile.

### Added

- **Turn off Receive and Exit under Android's Receive notification.** Turn off Receive does what
  the switch on the main page does. Exit closes GlideSend altogether: the notification goes, the
  app leaves Recents and its process ends. Receive stays as it was set for the next start.

## 0.5.30 (2026-12-09)

### Fixed

- **Android no longer keeps the phone awake after a transfer.** The wake lock taken while bytes
  move was released only when the transfer notification next changed. Once a transfer ended,
  the notice stopped changing, so the lock could stay held for up to 30 minutes. It is now
  released one minute after the last byte moved, by a timer of its own.
- Retried multi-connection transfers report 100% only once, after the receiver acknowledges
  every part.

### Changed

- **Less background work off screen.** While the app is not on screen it checks its own network
  addresses every 15 s instead of every 3 s, asks a quiet device whether it is still there after
  120 s of silence instead of 20 s, and notes on disk that it is still up every 120 s instead of
  every 30 s. The transfer notification looks every 10 s while no transfer runs, and at once
  when one starts. On a Mac, the Dock progress bar does the same instead of looking twice a
  second. [docs/BATTERY.md](docs/BATTERY.md) lists every background job.
- **All 56 translated languages were translated again from scratch**, from the English, by
  language groups, and checked for placeholders, spacing and brackets. English (India) is plain
  English. Translations of strings the app no longer uses were removed.
- **New screenshots** for MacBook, Windows 11, Linux, an Android phone and an Android tablet, in
  light and dark, each shown inside its device. Linux and Windows are marked as untested
  previews in the README.

### Added

- **A temporary battery log:** Settings › Other › Battery log shows, for the last seven days,
  time on and off screen, time ready to receive off screen, processor time, time the phone was
  kept awake for transfers, and how many presence checks, network scans and starts there were.
  Copy log copies an hourly table. It is a measuring aid for the next few days and will be
  removed before the first public release.
- **The command-line tool can say what it is:** `--device-model` and `--device-type` (mobile,
  desktop, web, headless or server) set how it shows on other devices; before, it was always a
  headless device named after its operating system.
- **The README has screenshots** (`docs/screenshots/`), taken from a demo setup with made-up
  devices, and is reorganised: features, battery, performance, security, install, build and
  layout. [docs/RELEASES.md](docs/RELEASES.md) tells the release history by theme.
- **Debug builds can draw a phone's screens on a computer:** `GLIDESEND_DEV_PHONE="name|model"`
  shows that name and model on the top card, the App tile and Send GlideSend, as Android does.
  The README's phone-size screenshots use it.

## 0.5.29 (2026-12-08)

### Fixed
- **Every picked device shows as picked.** On a phone or tablet the web view keeps the hover
  state on the last thing a finger touched, and the list's hover colour came later in the
  stylesheet than the picked one, so the last row touched turned dark again while it was still
  picked. Hover colours now apply only where a pointer really hovers (a mouse or trackpad), for
  every row, menu item and button, so nothing stays highlighted after a tap; with a mouse a
  picked row stays picked under the pointer, a shade lighter.

## 0.5.28 (2026-12-08)

### Added
- **Pick devices in the list.** A long press on a device (a right-click on a computer) picks
  it, as in a chat list: its picture turns into a check, and a bar takes the list's head with
  how many are picked. Taps then pick or unpick others; Back, Escape or the cross ends it, and
  so does unpicking the last. The bar acts on all of them at once: **Select all** (those shown),
  **Send** (the files waiting in the card, or files picked then, to each picked device on the
  network; one opens its chat), **Favorites** (added, or removed when all are), **Pin to the
  top** (pinned chats come right after requests and running transfers, the latest pinned first,
  with a pin mark; kept between runs) and **Delete** (asks first: the messages go, the files
  stay where they are, and a device on the network or a favorite stays listed).
- **Filter chips** over the list: **All**, **Online** and **Favorites**, with how many each
  shows, and a word when a chip shows nobody.

### Fixed
- **This device's own name shows in full** on the card at the top, on more lines when it needs
  them, instead of "Muhamme…".

## 0.5.27 (2026-12-08)

### Changed
- **Devices on the network come first.** The list puts a request waiting, then a transfer
  running, then the devices on the network, then the rest; the latest chat first within each.
  A device off the network with a newer chat no longer sits above one you can send to now.
- **Reconnect leaves the list after three minutes.** After a Fast Mode link drops, the list
  offers Reconnect for three minutes (the list looks again every half minute while one may be
  up); the chat keeps offering it as long as nothing links the two.

### Fixed
- **Long device names show in full** in the list, on a second line when they need one, instead
  of being cut ("Muham…" beside its time and Reconnect).

## 0.5.26 (2026-12-08)

### Fixed
- **Opening the app is smooth.** The stylesheet was a link Dioxus adds only after the first
  render, which the window already shows: for a moment the page was unstyled, then it jumped
  into place. The stylesheet is now in the page's head, with the theme's background, so the
  first paint is the finished page, dark or light as it will be (Android's web view also shows
  the window's own background, not white, until it draws). And the page no longer slides up,
  nor every device row in, at the start: entrance animations end at once until a moment after
  the page has drawn (the page's own frames, so a slow cold start counts), and play for what
  comes later. They end rather than being switched off, so none replays when opening ends.

### Added
- **Notification style** in Settings, under Notifications: **Detailed** (who, file names and
  sizes, the text itself, opening up to more lines), **Compact** (who and one short line),
  **Minimal** (who and what, without names or text) and **Private** (only that something came).
- **Pop up with sound**, on by default: off, notifications go quietly to the list (Android: a
  low-importance channel of their own; a Mac: no sound, and from macOS 12 no banner).
- **A Mac shows transfer progress on the Dock icon**, a bar while bytes move, gone when they
  stop. Android shows it in the transfer notification, as before; notifications on a Mac
  cannot carry a bar.

## 0.5.25 (2026-12-08)

### Added
- **Forward.** A finished message in a chat can go on to another device: **Forward** under it
  opens the devices on the network now (but the one it is with); a tap sends it there and opens
  that chat, where it shows as any send does. A text goes as a text; received files go from
  where they were saved, with their folders (a 16-file, 4-level folder came through identical);
  sent files go from where they were sent, while the app still holds them (not after a
  restart). Received files that are no longer where they were saved are left out, and the
  banner says how many.
- **A notification opens its chat.** Tapping one opens GlideSend on the chat with the device it
  is about, also when the tap starts the app. On Android the device goes in the notification's
  intent (each notification its own); on a Mac in the notification's identifier, read by a
  notification-centre delegate, and the window comes up even if it was minimized. Notifications
  on a Mac are grouped by device.

## 0.5.24 (2026-12-08)

### Fixed
- **Android: notifications for what arrives in the background, for real.** Android freezes an
  app in the background within seconds unless a service of its own runs, and a frozen app takes
  no connections, so a send to GlideSend in the background waited until it was opened again (in
  front, where nothing is announced). The service that kept GlideSend up a minute after each
  transfer now stays up the whole time Receive is on, with its quiet "GlideSend is ready to
  receive · Receive is on" notification; turning Receive off stops it. Its wake lock is taken
  only while bytes move (renewed each minute, let go a minute after they stop), so waiting costs
  no battery.
- **Android: the notifications pop up.** 0.5.23's "Received" channel had default importance,
  which on Samsung shows only an icon in the status bar. The channel is now high importance
  (shown on screen); 0.5.23's channel is removed.

## 0.5.23 (2026-12-08)

### Added
- **Notifications for what arrives in the background.** While GlideSend is not in front, a
  request waiting for an answer, files or a folder that arrived, a text, and a text copied by
  *Copy texts automatically* each come as a notification: who, and what (the text's first line,
  the files' names and size). Tapping it opens GlideSend. In front, the screen says it and
  nothing pops up. On a Mac the system asks once, as receiving first starts, whether GlideSend
  may notify; on Android they go in a "Received" channel of their own. **Settings → General →
  Notifications** turns them off (on by default).
- **What's new after an update.** The first start of a new version shows the short notes of
  every release since the version that ran before on that device, newest first, on a timeline
  ("0.5.21 → 0.5.23 · 2 updates"): the newest open, older ones folded with how many changes
  each holds. A new install shows nothing. **Settings → Other → What's new** shows every
  release's note at any time. The notes are the English and Arabic files under
  `fastlane/metadata/android/*/changelogs/<versionCode>.txt` (500 characters at most), the same
  files F-Droid shows, baked in at build time; the release script stops when the new version
  has none.

## 0.5.22 (2026-12-08)

### Added
- **Copy texts automatically**, a switch in each chat's ⋮ menu, off by default. With it on, every
  text that device sends goes to the clipboard as it arrives, and its bubble says "Copied".
  Its texts are taken without asking (files still ask, unless *Receive without asking* is on),
  and turning the switch on takes a text already waiting. A long text, which goes as a file
  (`message.txt`), is copied whole once saved: 2.7 MB (28,000 lines, English and Arabic)
  came through byte for byte on a Mac. On Android a text past what its clipboard holds as
  text (about 400 KB here) goes there as a link to a copy of the text, which apps paste as
  text. Texts sent as files are taken without asking up to 32 MB; a bigger one asks.

## 0.5.21 (2026-12-06)

### Added
- **Tree lines in folder sends.** Each row of a folder's tree, in the chat bubble and in the
  whole tree's window, is joined to its folder by a line, as in a file manager: a line runs
  down each level while that level has more rows, and the last row of a folder gets a rounded
  corner.
- **"Saved in …" on received files.** A received bubble says where its files went, the short
  way ("Download › GlideSend" on a phone, "Downloads" on a computer); hover shows the whole
  path. Files that went to different folders (photos to the gallery) name each.

## 0.5.20 (2026-12-06)

### Added
- **"You joined" and "You left" in chats.** When this device becomes visible to others (its
  Receive switch goes on and receiving starts) every chat says "You joined"; when it stops (the
  switch goes off, or receiving fails) it says "You left". A chat shows these lines from its own
  first line on. When the app quits while visible, its next start adds the "You left" at the
  time it was last up (within about 30 s).

## 0.5.19 (2026-12-06)

### Added
- **Day dividers in chats.** As in chat apps, a centred label marks where each day starts:
  Today, Yesterday, the weekday within the last week, else the date ("Sun 29 Nov", or
  "31 Dec 2025" for another year). Messages, files and lines under it show only their hour.

### Changed
- **Left shows sooner in the chat you are looking at.** The device whose chat is open is checked
  every 5 s once it goes quiet, so its Left line comes within about 15 s (other devices: about
  30 s).

## 0.5.18 (2026-12-06)

### Added
- **Folders show as their tree in a chat.** Files sent or received with their folders are drawn
  as the folders they came from (Trip › day 1 › beach.jpg), each folder with how many files it
  holds and their size; a received folder opens where it was saved. While a request waits,
  tapping a folder leaves out all its files, or takes them back. A deep or long tree shows its
  top three levels and eight rows; **… more** opens the whole tree in a window that scrolls,
  where each folder folds with its arrow.

### Changed
- **GlideSend names no other app.** Tips, errors and settings that spoke of LocalSend now speak
  of GlideSend only, and failures saved by an older version come back in the new words.

### Fixed
- **A device you only sent to stays in your chats.** It was left out of the saved history, so
  its chat disappeared when GlideSend restarted; now it is kept, also when it goes offline.

## 0.5.17 (2026-12-06)

### Added
- **Disconnect from the device list.** A device linked through Fast Mode shows Disconnect on
  its row, which ends the direct link (as the Fast Mode switch in its chat does) without
  opening the chat. It waits while a transfer with that device runs.
- **Joined and Left in every chat.** A centred line with the time marks when the device came on
  the network ("S24 Ultra joined · 14:05") and when it went away ("… left"), among the messages
  in time order. The lines are kept with the chat's history.

### Fixed
- **A device that went away no longer shows as online.** A device that stops answering (its
  app closed, its Receive switch turned off, or it left the Wi-Fi) used to stay "Online" until
  GlideSend restarted. Now a device that stays quiet for 20 s is asked whether it is still
  there, and after two unanswered asks it leaves the list. A send that cannot reach a device
  checks at once.
- **Open With › GlideSend now shows up on a Mac.** 0.5.16 claimed every item at once, which
  Finder leaves out of Open With; GlideSend now names the kinds of files (pictures, video and
  sound, text, PDF, documents, archives, apps, any other file) and folders.

## 0.5.16 (2026-12-06)

On a Mac, send from Finder's Share menu and by dragging files into GlideSend.

### Added
- **GlideSend in the Share menu on a Mac.** In Finder, right-click files or folders › Share ›
  GlideSend (or the Share button of any app that shares files). GlideSend opens with them
  waiting on the Devices page; tap a device to send them, as with files shared to GlideSend on
  Android. A small share extension inside the app hands the files over; it shows no window.
- **Open With › GlideSend** for any file or folder, never as the default app for it.
- **Drag and drop on a Mac.** Drop files or folders on a chat to send them to that device at
  once, or on the device list to keep them waiting until you pick a device. While you drag,
  the pane they would go to is marked and says where they go. Folders keep their structure
  (`folder/sub/file`), as with the Folder button.

## 0.5.15 (2026-12-05)

Less battery, a name you choose on the main page, Back that goes one step back, and Fast Mode
from the chat.

### Changed
- **Receive is off by default, and sending never needs it**, as in LocalSend. Off, this device
  runs no server, does not announce itself and keeps no multicast lock on Android, so other
  devices neither list nor reach it; it still finds the devices it can send to (it listens
  without answering, and scans the network when it starts and when you tap refresh). Turn
  Receive on with the switch on the main card; showing or scanning a Fast Mode code turns it
  on by itself, since that link goes both ways. A device where Receive was turned on keeps it
  on.
- **The main card shows this device's name, and you can change it there.** Tap the name to
  rename it (Enter keeps it, Escape leaves it). By default it is the device's own name: on
  Android, Settings › About › Device name; on a Mac, the computer name. A name you type takes
  its place on other devices; clearing it goes back to the device's name. Under the name, tags
  as on the device rows: the device's own name (when it goes by another), its model, HTTPS and
  its address.
- **A new name reaches other devices at once.** Renamed while receiving, a device was still
  announced by its old name; now it announces the new one right away.
- **Fast Mode from inside the chat**, as in SHAREit: a strip under the chat's bar shows the
  direct link with that device, with a switch that turns it on (the code to show or scan) or
  ends it, and Reconnect once the link has dropped.

### Fixed
- **Back goes one step back**: it closes the scanner, a dialog or menu, the chat, or Settings,
  and only on the Devices page does it leave the app. Before, Back and the back gesture left
  the app from every screen.
- **GlideSend no longer drains the battery while it sits open.** The halo around the logo on
  the main card breathed without end, which kept the page redrawing about 110 times a second:
  80% of a core on the tablet with nothing happening. It now breathes three times when
  receiving starts, and the "Looking for devices" icons cycle three times.
- **A transfer no longer redraws the chat hundreds of times a second.** Progress is drawn at
  most four times a second (the bar still moves smoothly), which also lets TalkBack, Voice
  Access and other accessibility tools read the screen during a transfer: before, the chat
  never settled and a running transfer's Cancel could not be found by them. They read its
  progress in steps of ten percent.

## 0.5.14 (2026-12-05)

Fixes from a review of all the code.

### Fixed
- **A file that arrives but cannot be saved under its name no longer reports success.** A
  file sent in parts whose final rename failed was started over by the sender's retry and
  counted as sent; now the sender is told "the other device could not save *name*".
- **Cancel stops a send at once**, also while the receiver takes nothing, while files are
  being hashed, and while the receiver's answer is still arriving.
- **Cancel then Retry** no longer leaves an upload running that the chat cannot stop, nor
  starts the next queued send while the receiver still has the old one open (Retry waits
  the few seconds until the cancelled try has ended).
- **Removing a favorite** in the Favorites dialog now reaches the receiver at once (with
  Quick Save on Favorites it could still send without asking until the next change).
- Files the receiver declined are not sent again on Retry.
- A continued request counts and offers only the files still to come: no "Doesn't fit" for
  bytes already here, and files that arrived before cannot be left out by mistake.
- Free space for a transfer that goes on after a break leaves out what is already here.
- **A different file with the same name and size** is no longer continued from an old
  file's bytes: GlideSend senders now send when each file last changed, and a kept file is
  taken up only when that matches too.
- A part sent again because its answer was lost is answered "already here" instead of
  failing the transfer after five tries.
- Turning Receive off now closes the connections senders keep open; connections of devices
  that left the network are closed after about 1.5 minutes instead of holding their slot.
- Slow transfers (under about 1 MB/s) can no longer be closed by a message from the same
  device.
- LocalSend 1.17 and older are found by multicast again (their announcements carry both
  `announce` and `announcement`), and a device type GlideSend does not know counts as a
  desktop instead of making the device invisible.
- A device found by a network scan must hold the certificate of the fingerprint it reports.
- Names longer than 200 bytes are shortened (keeping the extension), and characters that
  can make a name read backwards ("photo\u202Egpj.exe") are replaced.
- Android: the transfer service is started again when Android refused it (app in the
  background) and keeps the device awake for transfers longer than 30 minutes; bold text,
  a SIM or network country change and similar no longer restart the app mid-transfer; a
  share is not taken again when GlideSend is reopened from Recents; "Send GlideSend" tapped
  twice no longer shares a half-copied APK.
- Android save folder: a folder picked under Documents shows its real path, and a file the
  folder refused to name is no longer counted as saved.
- "Create checksums" and "Parallel uploads" are kept across restarts.
- The transfer notification shows the folder picked for that request.
- The Fast Mode code closes by itself once the other device is back.
- The Mac CLI no longer follows links inside a folder it sends.
- Web Share keeps at most 256 visits at once.

## 0.5.13 (2026-12-05)

### Added
- **Save to another folder** (LocalSend's "Destination"). Settings → Receive → **Save to**
  shows where received files go, with the full path; tap it to pick another folder, and
  **Back to Downloads** returns to the default. On Android the system folder picker is used
  and any folder on the device's storage or an SD card / USB drive can be picked, not only
  Download: GlideSend keeps lasting access to it and writes through Android's storage
  provider, so large files, parts sent at once and transfers that go on after a break all
  work there as in Download. The free space shown and checked is that folder's drive's.
- **A folder for one request.** A request card shows "Save to *folder*"; tap the folder to
  pick another one for that request alone (× goes back). Its free space is the one checked.
- A transfer that goes on after a break goes on in the folder it started in, even if the
  folder was changed in between.
- If the picked folder is gone at start (a drive unplugged, access taken back on Android),
  files go to Downloads meanwhile and a notice says so; the folder stays picked.

### Changed
- With a picked folder, photos and videos stay in it instead of moving to the gallery
  folder (the gallery shows them from there); "Save media to gallery" says so and is off.
- **Send GlideSend is on Android only.** The Mac app no longer offers it and no longer
  carries the APK, so it is smaller.
- Temp files of a file being received keep at most 150 bytes of its name, so very long names
  stay within the 255 bytes a file name may have.

## 0.5.12 (2026-12-05)

### Fixed
- **The request banner no longer takes everything when it does not fit.** Its Accept is
  replaced by **Choose**, which opens the chat with the request card, and the banner says
  "Doesn't fit: *X* free here". (Found on the tablet with 0.5.11, a test build.)
- A disabled Accept (files chosen do not fit, or none chosen) now looks disabled.

## 0.5.11 (2026-12-05)

### Added
- **Files bigger than the free space are no longer just refused.** A request to a GlideSend
  device that takes more than half its free space shows a meter on the request card: how
  much the chosen files need and how much is free there, red when it does not fit. Accept
  stays off until the chosen files fit. When several files do not fit together, one tap
  picks what does: **Most files** (the smallest first) or **Most data** (the set that fills
  the room best, worked out exactly, not just largest first), or **Take what fits** when both
  are the same. Files can still be tapped off by hand; the meter follows.
- **Quick Save asks when a request does not fit**, instead of taking it and failing. The
  notification says "Only *X* free here. Open to pick what fits".
- **The sender is told how much room there is.** A send the receiver has no room for ends
  with "*device* has only *X* free; these files need *Y*" and a **Send what fits** button
  that sends again just the files that fit there.
- If the space goes in the meantime (another app fills the disk after Accept), the transfer
  ends with "Not enough space here: these files need *Y*, *X* is free".

## 0.5.10 (2026-12-05)

### Changed
- **A device that did not answer is not asked again about the sends queued for it.** When a
  send gets no answer in 2 minutes, the sends waiting behind it for the same device end too,
  each with "*device* didn't answer within 2 minutes" and its own Retry, instead of asking
  two more minutes each. Sends to other devices go on as before.

## 0.5.9 (2026-12-05)

### Fixed
- **The app no longer stops while Android has its page frozen.** A send to the Mac ended
  with "declined" after two minutes, yet the phone's notification said "Waiting for
  GlideSend-macos to accept" for ten minutes more, until the app was opened. Android freezes
  a hidden WebView's page process even while GlideSend runs its transfer service, and Dioxus
  ran nothing until the page confirmed the last screen change: not the send's result, not
  the notification, not the timer that stops the service. Now the app waits for the page
  at most 1 s, goes on without it, and sends what changed meanwhile as one change when the
  page is back (vendor/README.md).
- **A send waits for an answer for a limited time.** A GlideSend receiver gives up asking
  after 2 minutes and now says it was not answered, so the sender shows "*device* didn't
  answer within 2 minutes" (with Retry) instead of "declined". The sender itself stops
  waiting after 2 min 10 s, for receivers that cannot answer at all (left the network,
  LocalSend). Cancel while waiting ends the request at once, which takes the question down
  on the receiver.
- **A send that stops moving ends.** When not a byte leaves for 2 minutes (the receiver
  vanished mid-transfer), the send stops with "The connection was lost" and Retry, instead of
  waiting about 15 minutes for TCP to give up.

### Changed
- **The status bar icon moves only while bytes move.** Waiting for an answer and "ready to
  receive" now show a still "S" instead of Android's animated arrow.

## 0.5.8 (2026-12-05)

### Changed
- **The chat menu shows whether *Receive without asking* is on.** Off, the old menu showed
  only an empty space where its tick would be, so it could not be told from on. It now has a
  switch, with a line saying what the current setting does (including when Quick Save lets
  the device in anyway), and stays open so the switch is seen to turn. A shield next to the
  device's name in the chat bar shows it is on without opening the menu. The menu is wider,
  with an icon for each choice and a line between them.

## 0.5.7 (2026-12-05)

### Added
- **A retry goes on without asking again.** When the same device (proven by its
  certificate) goes on with a transfer that was accepted here and broke off, within the hour
  its files are kept, the receiver no longer asks to accept it again: the message continues
  on its own. A request that adds any file that transfer did not have, or comes from another
  device, is asked about as usual.
- **Receive without asking, per device.** A chat's new menu (⋮ in its top bar) has
  *Receive without asking*: what that device sends arrives at once, whatever Quick Save is
  set to, as Quick Save's *Favorites* mode does for favorites. Only a sender whose
  certificate proves it is that device counts. The choice is saved (`trusted.json`), and
  Quick Save's hint says when such devices exist. *Clear chat* moved into the same menu.
- Checked on the tablet (Quick Save off): the 629.1 MB send killed 8 s in stopped at 42%
  after the first request was accepted; the second send went on without any Accept on screen
  (263.7 MB kept, 365.4 MB moved in 12.3 s) and ended in the same message, md5 matching.
  With *Receive without asking* on, a new 41.9 MB file arrived in 1.6 s with no question;
  with it off again, the same file was asked about and declining it refused it (HTTP 403).

### Fixed
- `scripts/release.sh` stopped with macOS error -600 when it reopened the Mac app right
  after closing the old one; it now tries again after 2 s.

## 0.5.6 (2026-12-05)

### Changed
- **A retried transfer goes on in the message it stopped in.** On the receiving device a
  transfer whose sender broke it off used to show "Cancelled", and the Retry arrived as a new
  "Received" message under it. Now the receiver is told which transfer a request continues
  (`continues` on `IncomingTransferRequest` and `SessionStarted`), and that same message takes
  it up again: it moves to the end of the chat, as a retried send already did on the sender,
  keeps the files that had arrived, and goes on from what was kept. A transfer the sender
  broke off (`ServerEvent::SessionStopped`) shows **Stopped at N%**; one the receiver's own
  user cancelled is deleted and stays **Cancelled**, and a later send of it is a new message.
- **The progress bar stays.** Above the line with the sizes and the speed, every file message
  shows its bar: while it moves (percent · MB of MB · speed), full once it arrived (size ·
  speed), and frozen in grey where a broken transfer stopped (percent · MB of MB), on both the
  sender and the receiver. How far it got is now kept in the history, so the bar survives a
  restart.
- Checked on the home Wi-Fi, Mac CLI → the tablet's app (Galaxy Tab S11), the 629.1 MB file
  with its sender killed 8 s in: a minute later the tablet's message read "Stopped at 45%"
  (269.4 MB of 600.0 MB, grey bar); the second send's request came up in that same message,
  went on from the 283.0 MB kept (346.2 MB moved in 10.5 s, 33.1 MB/s), and ended there as
  Received with a full bar, no second message; the md5 matched and no temp file was left.

## 0.5.5 (2026-12-05)

### Fixed
- **Temp files a closed app left behind are deleted.** What a receiver keeps for a broken
  transfer lives in the running app; when the app was closed or killed, its hidden
  `.….glidesend.part` files stayed in the destination folder for good (a 4 GB file's part
  took its space). The receiver now deletes its own temp files that nothing has touched for an
  hour, at start and every 10 minutes, and never one that a transfer or a kept file still uses
  or anything else in the folder.
- **The receiver showed a continued file's speed too high.** A file that went on from
  261.9 MB kept on the tablet showed 47.1 MB/s, all 629.1 MB counted against the time of the
  last 367.3 MB (28.7 MB/s). The receiving app is now told what was there before
  (`ServerEvent::FileResumed`) and counts only the new bytes, as the sender does.

## 0.5.4 (2026-12-05)

### Added
- **A broken send goes on from where it stopped.** Between two GlideSend devices, when a
  transfer breaks (the Fast Mode link ends, Wi-Fi drops, the sender cancels), the receiver
  keeps what reached its disk of each file that was arriving in parts: the finished parts, and
  the start of every part that was cut, as far as it was written. **Retry** then sends only the
  rest. Measured over a relay that ends the link after 40.0 MiB of a 64 MiB file: the receiver
  had kept 39.9 MiB, and the retry moved 24.1 MiB instead of 64. After a cancel at 35.5 MiB,
  the retry went on from 35.1 MiB. On the home Wi-Fi, Mac CLI → the tablet's app (Galaxy Tab
  S11), a 629.1 MB file whose sender was killed 8 s in: the tablet had kept 261.9 MB, the retry
  moved the other 367.3 MB in 12.8 s (28.7 MB/s), and the file's md5 matched.
  - Only the same device can continue a file: one proven by its TLS certificate, sending the
    same file name and size, within an hour. The receiver keeps at most 16 such files and
    deletes them after that hour, or at once when its own user cancels the transfer.
  - The sender asks with `glidesendResume=true` on prepare-upload, and the receiver answers
    with `"glidesendResume": {fileId: [[start, end], ...]}`, the ranges it already has. The
    official LocalSend app neither asks nor gets the field and sends whole files as before.
    Checked with LocalSend 2.2 on the tablet both ways: GlideSend → LocalSend (2 files,
    41.9 MB) and LocalSend → GlideSend (40 MiB), every md5 matching.
  - A device that comes back from another network (its old connections hang on a network
    that is gone) replaces its own old transfer at once instead of waiting a minute for it
    to time out, when its certificate proves it is the same device.
- **Retry sends only what did not arrive.** Files of a send that already arrived are not sent
  again (they used to arrive twice, as *name (1).ext*), and the chat shows *Went on from the
  39.9 MB already there* under a send that continued. The button under a failed, cancelled or
  declined send is now called **Retry**.

### Changed
- Large files go in parts to a GlideSend receiver also with one connection set in Settings,
  so they can be continued too.
- The speed shown counts only the bytes that moved on this try.

## 0.5.3 (2026-12-05)

### Added
- **Connected and Disconnected in the chat.** A Fast Mode link now shows in the chat of the
  device on the other end: *Connected by Fast Mode* when it joins this phone's network or this
  phone joins its, *Disconnected* when the link ends (the network closes or empties, or this
  phone leaves it), each with its time. The lines are kept with the chat's history and cleared
  with it.
- **Reconnect,** from the chat and from the device's row in the list, as SHAREit and Xiaomi's
  ShareMe offer *Connect again*: on the phone that showed the code it opens the network again
  and shows the code and the network's name and password; on the device that scanned it opens
  the scanner. The device keeps its chat and history.
- **Leaving a chat ends its Fast Mode link,** as leaving SHAREit's transfer screen does: this
  phone leaves the network it joined, or closes the one it opened when that device is the only
  one on it. During a transfer with that device it asks first.

### Changed
- **The caught code is sharp.** The camera's picture of the code, cut out and enlarged, was a
  blur. Rust now sends the code it read, drawn again, and the reading line reveals it over the
  photo as it passes, turned as the code was.
- **Devices show by their name.** Under its alias a phone now shows the name Android gives it
  (Settings › About › Device name, the one Bluetooth and Quick Share use), without the owner's
  name and with the maker in front: *Samsung S24 Ultra* and *Samsung Tab S11* rather than
  *Samsung SM-S928B* and *Samsung SM-X730*. A phone with no name shows its maker and model as
  before; a model typed in Settings still wins.

### Fixed
- **The phone that showed the code kept reopening the chat.** A device on the home Wi-Fi too
  announces itself from both networks, so its address went back and forth, and each time it
  came back to the Fast Mode network counted as joining: back closed the chat and it opened
  again. A device now opens its chat once per network.

### Development
- 96 tests in all, every one passing; `clippy -D warnings` and `cargo fmt --check` are clean.

## 0.5.2 (2026-12-05)

### Changed
- **Catching the code.** When the scanner reads a Fast Mode code, the camera picture stops,
  dims and blurs, and the code, cut out of the picture, comes to the front: it moves to the
  middle of the screen, turns upright and grows, with the green brackets round it. A green line
  reads it, a check pops and two rings go out from it, into the network, and the scanner fades
  (about 1.3 s; it used to hold the locked brackets 450 ms and close). The phone joins the
  network from the moment the code locks, as before, so the catch runs while it joins. Where
  Android asks for less motion, only the check shows, in place.
- **Stop sharing.** The *Share via link* card has *Stop sharing*: back to sending to devices,
  with the files chosen still chosen.

### Faster
- **The scanner's QR reader gets ready while the camera starts**, not after it, and the video
  no longer waits for continuous focus to be set. On the tablet (one scan each) the first
  picture came 0.74 s after the scanner opened (2.56 s in 0.5.1) and the phone's code locked at
  1.06 s (3.93 s): the camera's stream took 0.58 s, the video 0.03 s more, and the reader was
  ready 2 ms after the go. The catch then showed for 1.31 s.

### Development
- The scanner's log line (`glidesend scanner:`) now says where the time before the first
  picture goes: the permission (`go_ms`), the camera's stream (`camera_ms`), the video playing
  (`play_ms`), the reader (`reader_ms`), and when the catch had shown (`caught_ms`).
- 93 tests in all, every one passing; `clippy -D warnings` (macOS and Android) and
  `cargo fmt --check` are clean.

## 0.5.1 (2026-12-05)

### Fixed
- **The link's code pointed at mobile data.** On a phone with Wi-Fi and mobile data both on,
  the first address GlideSend listed was mobile data's (`rmnet_data1`, 10.71.252.90 on the test
  phone), so the code under *Share via link* led nowhere, and the network scan probed the
  carrier's network too. Mobile-data interfaces (`rmnet*`, `ccmni*`, `seth_lte*`, `pdp*`,
  `v4-*`, `clat*`, `wwan*`) are now left out of links and scans
  (`mobile_data_is_told_apart_from_the_local_network`).
- **Files added from a dialog never reached the link.** *Send GlideSend › By link* showed the
  APK in *Share via link*, but a browser got 403: the dialog closed at once, and the task that
  hands the files to the link's server was tied to it and dropped. The same happened to apps
  added from the *App* dialog while the link was on. Those updates now run detached, as
  transfers do.

### Development
- **Versions.** Every release has its own Semantic Version (MAJOR.MINOR.PATCH):
  `scripts/release.sh [patch|minor|major]` (patch when left out) raises it in `Cargo.toml`, then
  builds the APK and the Mac app together from the same code and restarts the Mac app from
  `dist/macos`. The files are named as LocalSend names its releases:
  `GlideSend-0.5.1-android-arm64v8.apk`, `GlideSend-0.5.1-macos-arm64.dmg`. Android's
  `versionCode` and macOS's `CFBundleVersion` are worked out from the version,
  MAJOR × 10000 + MINOR × 100 + PATCH (0.5.1 → 501), so they only go up and are not shown (dx
  always wrote `versionCode` 1, so every APK looked the same to Android). Settings shows the
  version.
- 91 tests in all, every one passing; `clippy -D warnings` (macOS and Android) and
  `cargo fmt --check` are clean.

## 0.5.0 (2026-12-05)

Measured results are in [BENCHMARKS.md](BENCHMARKS.md).

### Faster
- **One large file over several connections.** Between two GlideSend devices, a file of 16 MiB
  or more is sent as parts of 8–32 MiB, about four per connection, over the same 6 connections.
  Each part is a normal upload request with `offset` and `length` added, and the receiver
  writes it in place with positional writes (`pwrite`). A connection that finishes early takes
  the next part, as in a download manager, so one slow connection does not hold up the end.
  The receiver announces this with `"glidesendRanges": true` in its prepare-upload answer; the
  official LocalSend app ignores the field and gets whole files as before. Checksummed files
  ("verify integrity") are always sent whole. The receiver refuses parts that overlap, run past
  the end of the file or do not match their `Content-Length`. On real Wi-Fi (MacBook ↔
  Galaxy S24 Ultra, 256 MB, medians) one file went from 14.4 to 22.4 MB/s Mac → phone (+56%)
  and from 13.7 to 18.1 MB/s phone → Mac (+32%).
- **A dropped part is sent again.** A part whose connection breaks (a Wi-Fi hiccup, or the
  phone pausing the app) is retried up to 4 more times, 0.5 s, 1 s, 2 s and 4 s apart, instead
  of failing the whole transfer. Busy (409) and server errors (5xx) are retried too; a refusal
  (403) or a bad request (400) is not. The bytes of the failed try are taken back out of the
  progress, so it never counts a byte twice.
- **`glidesend-cli send --connections N`** sets the number of parallel connections. Towards
  a GlideSend receiver it may go up to 12 (its server accepts 16 per address), towards
  official LocalSend it stays at most 6. The default stays 6 everywhere, in the CLI and the
  app; `scripts/bench/connections_wifi.sh` compares counts on real Wi-Fi (BENCHMARKS.md).

### More reliable
- **No more "receiver busy" after a failed send.** When a transfer broke (Wi-Fi drop, or the
  phone app frozen in the background), the sender's cancel could be lost too, and the receiver
  then answered every new transfer with HTTP 409 for a minute. Now the same device may start a
  new transfer once its old session has had no upload running for 2 seconds. Another device
  still gets 409, and so does the same device while an upload is running.
- **A request whose sender left disappears.** If the sender gives up while "accept?" is on
  screen, or nobody answers within 120 s, the request is taken down instead of staying on
  screen with nothing behind it.
- **The app no longer stops after a permission prompt (Android).** When the prompt closed,
  its answer and the app's return to the screen arrived together, and the event loop (tao)
  lost the wake-up: the screen and every task of the app stopped until it was restarted.
  Seen when Fast Mode was refused the Nearby devices permission (3 of 3 tries froze; 6 of 6
  work now). The fix is upstream tao's (tauri-apps/tao#1304), applied to tao 0.34.8 in
  `vendor/tao` until Dioxus uses a tao release that has it.
- **A send or a scan no longer stops when the screen that started it closes.** Dioxus ends a
  task together with the component that started it: Manual sending's dialog closed right after
  starting a send, which then stayed at "Waiting to accept" with nothing running (found on the
  tablet). Transfers and network scans now run on their own (`spawn_detached`).
- **Typed text is no longer lost.** Text fields wrote the app's copy of their value back into
  the field at every screen update, so while the app was busy, a key pressed before the update
  arrived was erased. On the tablet, typing an address into Manual sending during a 2 GB
  transfer lost characters in 3 of 6 tries (`192.8.1.4` for `192.168.1.4`); now 6 of 6 arrive
  whole (with the app idle, 20 of 20 before and after). Fields now only report what is typed,
  and the message box is emptied once its message is sent.
- **Opening the app again while it is open no longer closes it.** A launch that clears the task
  (Samsung does this after an update) makes Android start a second MainActivity before it ends
  the first. The Rust UI belongs to the first, and the second aborted the app (`ndk_context`
  asserts no activity is set; 3 of 3 on the tablet). That second activity now opens GlideSend
  again in a fresh process (`RestartActivity`, in its own `:restart` process): 3 of 3 came back
  ready to receive, and an update installed while the app was open no longer closed it. A
  normal launch while the app is open keeps the running app.

### More secure
- **Senders prove who they are.** Like official LocalSend, the receiver now asks a sender for
  its TLS client certificate; the handshake proves the sender holds the key, and the SHA-256 of
  the certificate identifies it. The certificate is optional, so browsers and plain clients
  still connect, and while browsers are served (Web Share, Receive via link) the receiver does
  not ask, as upstream does. Quick Save for favorites only lets in a sender whose certificate
  matches the favorite: a device that merely claims a favorite's fingerprint is asked like
  anyone else (tested both ways in `hardening.rs`).
- **A device that does not prove its name is marked.** A sender that claims a known device's
  fingerprint without that device's certificate no longer changes the device's address or name.
  When it claims a favorite, its request and its bubbles say "Not verified: this device did not
  prove it is <name>". On the tablet, with Quick Save on Favorites, such a sender was asked
  about with that warning and the favorite's stored address stayed as it was, while the real
  favorite (with its certificate) came in without a question. The server now tells the app
  which senders proved themselves (`proven`).

### Easier to find devices
- **Connect by scanning a code, as in SHAREit (Android).** Fast Mode now offers *Show code* and
  *Scan code*, and a scan button sits next to it on the Devices page. *Scan code* opens the
  camera inside GlideSend; pointing it at the other phone's code joins that phone's network as
  a Wi-Fi Direct member, beside this phone's own Wi-Fi (no Android confirmation, no lost
  internet), finds GlideSend there and opens it, so files picked first go at once. The code is
  read in Rust (`rqrr`) from what the screen shows, one picture after another as fast as the
  camera makes them (reading one 640 × 360 picture took 2.8–4.4 ms on the test tablet). The
  corner brackets glide onto a code the moment it is in view, anywhere on the screen, turn and
  follow it as the camera moves (even before it reads), then snap green with a check mark and the
  picture holds still for a moment before joining; a code that isn't a Fast Mode code turns them
  red and says what it is. When the camera can't start, the scanner says why with *Try again*
  and, for the Camera permission, *Open settings*. GlideSend asks Android for Camera itself
  before the page opens the camera: wry, which asked before, takes a prompt dismissed with Back
  (an empty answer) for yes, so on the test tablet the page tried the camera without the
  permission, failed as if another app had it, and was never asked again until a restart. Tests: a small, dim, noisy code near the edge is read; the corners
  given are within a module of the code's; a code too spoilt to read is still followed; shapes
  that aren't codes are not; a Fast Mode code wins over other codes in view; a refused camera
  is named as such whatever error the page got; 400 pictures of
  noise, stripes, blocks and cut-off codes are read without a panic; the joining steps, the time
  limit and every refusal.
- **Send GlideSend to someone who doesn't have it, as in SHAREit.** A *Send GlideSend* row
  under the send buttons offers the app's own APK (`GlideSend-<version>-android-arm64v8.apk`) three
  ways: **Quick Share, Bluetooth and more** (Android's share sheet; the installed APK is copied
  to the cache and handed out through a `FileProvider` that serves only that copy), **by link
  and QR code** (Web Share with the APK; the link now comes with a code a phone's camera opens,
  for the Fast Mode network's address when this phone opened one, so a phone without the app
  can join from the Fast Mode code, then download and install from its browser), and **to a
  device in the list** (such as one with LocalSend). The Mac app carries the APK of the same
  build (`Contents/Resources/GlideSend.apk`) and offers the link and the list.
- **Receive on/off (battery).** A switch on the *This device* card stops receiving: the server
  and discovery stop, the port closes, and on Android the multicast lock is let go and the
  foreground service is not kept for receiving. This device still sends and can still find
  others by scanning the network. Turning on Web Share or *Show code* turns receiving back on.
  The choice is kept across restarts. A transfer coming in when it is switched off finishes
  first. Test: `serving_stops_and_starts_again_without_leftovers` (5 starts and stops; each one
  left a cleanup task behind before the fix).
- **Found devices learn about this one.** Each device the scan finds is also sent this device's
  details (`POST /register`, as LocalSend's HTTP discovery does), so on hotspots and Fast Mode
  networks, where multicast often does not get through, it lists this device too. The request
  pins the certificate the scan saw (tested: a device presenting another one is told nothing).
- **New networks are scanned at once.** The app checks its addresses every 3 s; when it joins
  another network (a hotspot, a phone's Fast Mode network) it scans that network straight away.
- **Fast Mode** (SHAREit's direct link; see `FAST_MODE.md`). On Android the Fast Mode button
  opens the phone's own Wi-Fi network and shows a QR code that a phone camera joins with, the
  network name and its password. A Mac joins from its Wi-Fi menu; the two then find each other
  by themselves. Tried with an Android tablet and a MacBook: **78.0 MB/s Mac → tablet and 81.9
  MB/s tablet → Mac, against 32.7 and 23.2 through the home router** (medians of 5 runs, one
  256 MiB file, `BENCHMARKS.md` section 4). The network goes on the home Wi-Fi's channel when
  the phone is on 5 GHz Wi-Fi (on another channel the tablet's own Wi-Fi fell to 5 MB/s and a
  Mac once could not find the network), then any 5 GHz channel, then any band. It turns off
  after 10 minutes without a transfer, and a network left open by an app update or a force
  stop is closed at the next launch. Needs the "Nearby devices" permission (Location on
  Android 12 and older).
- **The CLI is found on any port.** It listened and announced on its server's port instead of
  LocalSend's multicast port, so no device heard it. It now uses 53317 like every device, and
  the announcement carries its own port. A CLI on port 53352: the tablet did not find it in
  20 s before; after, it found it within 1 to 2 s in 3 of 3 tries.
- **Discovery works next to LocalSend on a Mac.** LocalSend for macOS holds UDP 53317 without
  letting other apps share it, so GlideSend's multicast socket could not open there: the Mac
  app fell back to scanning and the CLI had no discovery at all. GlideSend now binds the group
  address itself (224.0.0.167:53317), which macOS allows next to LocalSend, and announces from a
  socket of its own. The tries above ran with LocalSend open on the Mac, so they needed both
  changes (with only the port change, the tablet still did not find the CLI).

### App
- **Screen readers name the switches.** Each settings switch carries its label, and Quick
  Save's three choices form a radio group. On the tablet (uiautomator): 5 of 5 switches named,
  none before; Quick Save's choices are radio buttons. Whether TalkBack also reads each switch's
  on/off state was not checked: uiautomator shows no checked state for this WebView.
- **Clearing a chat also takes its device off the list** when nothing else keeps it there (no
  heart, not on the network now), and the chat closes. Before, the device stayed listed until
  the next start, which dropped it anyway (only devices with history are saved).
- **A chat with each device.** The same interface on Android and macOS. The Devices page lists
  every device found on the network or sent to before, with the last transfer and its time;
  opening one shows the chat with it. Above the list, LocalSend's send buttons let you choose
  first: the files wait in a card until you tap a device, which sends them and opens its
  chat. Each transfer is a bubble, sent on one side and received
  on the other: its files with icons by type (photo, video, audio, APK, document), a bar for
  each file and one for the whole transfer, speed and amounts, and its state (waiting, on its
  way, arrived, refused, cancelled, failed). A request to receive shows Accept and Decline in
  the chat and in a card at the top of any page. From the chat you can send photos and
  videos, files, a folder (desktop) or a text message or link, and cancel, retry or open the
  folder of any transfer, while other transfers keep running. On wide windows the device
  list and the chat sit side by side (from 1000 px); narrower, the chat takes the window, and
  on Android the Back button closes it. Colors are LocalSend's Material 3 teal scheme (light,
  dark, or follow the system).
- **Send and receive at the same time.** The receiver now holds one transfer for each sending
  device, up to 4 devices at once, instead of one transfer in all. While a device's transfer
  is still moving, its next one is refused as busy (409); a transfer quiet for 2 s is
  replaced. The free-space check counts the bytes the other transfers still expect. On the
  sending side, sends to different devices run at once and sends to one device wait their
  turn. Tested on Wi-Fi: the phone sent a 100 MB file to the Mac while receiving 4 × 64 MB
  from it; both arrived, the sent file byte for byte (SHA-256).
- **History.** The chats keep the last 500 finished transfers between launches
  (`history.json` in the app's config folder); the bin icon in a chat clears it. Settings ›
  Save to history turns this off (nothing is kept on disk then).
- **LocalSend's Send page.** File, Media, Paste, Text, Folder and App, in a 3 × 2 grid:
  - **Text** opens a box to type or paste into. A message up to 4096 bytes goes as a message
    (LocalSend's preview); a longer one goes as `message.txt`. **Paste** takes the clipboard.
    Received messages have **Copy**, and **Open link** when the whole message is a web link
    (`http`/`https` only). A received message is answered as LocalSend answers it (204: the
    text came with the request, nothing is uploaded or saved); before, it was taken as a file
    and `message.txt` waited for an upload (found on the tablet). With Quick Save on, a message
    is in the chat at once (LocalSend opens it and waits for a tap); the CLI prints it. A
    message that is asked about shows its text in the request card and the notification
    ("Message from …"), so it can be read before accepting.
  - **Folder** now works on Android too (the system folder picker; the files keep their
    sub-folders, at most 10,000 files and 32 levels deep).
  - **App** (Android) lists installed apps with their icons and sends the chosen ones as
    `<name>.apk`. GlideSend lists itself too, as LocalSend does, so it can be passed on.
  - Waiting files can be taken out one by one (Edit).
- **Nearby devices header** as in LocalSend: scan, send to an address (Manual sending sends the
  waiting files to that device at once, as LocalSend does; found on the tablet, where it only
  opened the chat), favorites (heart) and a send-mode menu (gear): **one recipient** (the
  choice is cleared after sending), **several recipients** (the choice stays, so the same files
  can go to the next device) or **share via link**. Each device row shows its model, HTTPS or HTTP and its address, and an info button
  opens its details (type, model, IP, port, protocol version, fingerprint). Below the list:
  **Troubleshoot** (why devices may not see each other and what to try, with this device's
  addresses) and LocalSend's note about being on the same Wi-Fi.
- **Favorites.** The heart in a chat, or Add to favorites in device info, saves a device
  (`favorites.json`, with its last address); the Favorites list opens their chats. **Quick
  Save** is now Off / Favorites / On, as in LocalSend, and is remembered between launches.
- **Choose which files to take.** In a request with several files, tapping a file leaves it out;
  Accept shows how many come in. The sender's chat then shows only the files taken and says
  how many were left out (a new `ReceiverAccepted` progress event tells the sender).
- **Receive via link** (LocalSend 1.18). Settings › Receive via link serves a page at
  `https://<address>:<port>/receive` from which any browser on the network sends files here. It
  uses the normal LocalSend upload API, so each transfer is asked about (or Quick Saved) and
  needs the PIN when one is set. Tested from a browser: two files arrived byte for byte.
- **Save media to gallery** (Android, on by default as in LocalSend): received photos and videos
  move to `Pictures/GlideSend`. If the move fails they stay in `Download/GlideSend`.
- **Keyboard (desktop):** Enter accepts the request on screen and Escape declines it, or closes
  the open dialog (LocalSend 1.19 added accept/decline shortcuts).
- **Device type and model** can be set in Settings › Network. The receiver's answers use them
  at once; the multicast announcement after the next start.
- **Plain errors.** An unreachable device gives "Couldn't reach the device. Make sure GlideSend
  or LocalSend is open on it and it is on the same Wi-Fi." instead of a library error.
- **Icons:** Google's Material Icons Round, under Apache-2.0, written as SVG in `src/icons.rs`.
  A new logo, a rounded "S" (`scripts/icon/logo.svg`); `scripts/icon/make_icons.sh` rebuilds
  the app icons from it.
- **Send a folder** (desktop): the folder's structure is kept and symlinks are not followed.
  The new "Manual sending" button adds a device by IP and port.
- **Theme and language follow the system** by default: Arabic on an Arabic device, English on
  any other, dark when the system is dark. Settings can fix either one instead, and the choice
  is remembered between launches. Android reports changes while the app runs, including a
  per-app language picked in Android's settings.
- **Port fallback.** If port 53317 is taken (for example by LocalSend on the same computer),
  the app receives on the next free port (53318…) and says so. Multicast discovery then falls
  back to the network scan, with a plain-language notice. Server errors are shown instead of
  failing silently.
- After receiving, one "saved to …" message appears, and it hides itself after 5 seconds.
- The network scan always probes LocalSend's standard port 53317. Before this, after a port
  fallback it probed the app's own port (53318), so it found no devices.
- In Arabic, sizes and paths keep their left-to-right order ("150.3 MB", not "MB 150.3").
- Device rows show the address badge, then the model, as LocalSend does. An "HTTP" badge
  appears only for unencrypted devices.
- **Where received files went.** A received transfer in the chat has an "Open folder" button
  that shows the files in the file manager: Finder
  with the file selected (one file) or the folder that holds them all, Explorer on Windows,
  `xdg-open` on Linux. On Android the folder is offered to every file manager that opens
  folders: the system Files app (`vnd.android.document/directory`) and apps such as MiXplorer
  (`resource/folder`), one entry per app. One app opens directly, with several you choose.
  Without any, the system's Downloads view opens. Samsung's My Files does not register for
  opening folders, so Android cannot offer it.
- With parts arriving over several connections, progress keeps the highest count reported, so
  the bar never moves back. An empty received file now shows up in the list too.
- After accepting, every file of the transfer is listed at once, at zero, before its first
  bytes arrive.
- The speed shown for a transfer stops counting when the transfer ends. Before, a finished
  transfer kept dividing by the time since it started, so the speed fell while the page stayed
  open (42 MB/s shown for a transfer that ran at 1.3 GB/s). A send's speed now counts from its
  first bytes instead of from the wait for the receiver to accept.

### macOS
- `scripts/macos-bundle.sh` builds `dist/macos/GlideSend.app` and
  `GlideSend_<version>_<arch>.dmg`. It adds `NSLocalNetworkUsageDescription` to Info.plist,
  signs ad hoc (or with `GLIDESEND_SIGN_IDENTITY`), and checks the signature. Bundle name
  "GlideSend", app icon included, macOS 11 or later.

### Android
- **Work on the screen that stopped updating after leaving the app (not yet confirmed on a
  phone).** Dioxus 0.7.10 sends every screen change to the WebView over a local WebSocket and,
  until the page confirms it, runs nothing else of the app: not the screen, not the receive
  events, not the notification. Two causes were found:
  - Android may destroy that socket in the background, and the change on its way was lost.
    GlideSend now builds Dioxus with the fix used in the Steps, Batna and Kabar apps
    (`vendor/`, see `vendor/README.md`): changes stay queued until the page confirms them, and
    a reconnecting page gets them again.
  - On the Galaxy S24 Ultra the socket survived, and the app still froze: the page confirms a
    change only when it draws a frame, and a page in the background draws none. The page now
    applies and confirms changes right away while it is hidden, again when it becomes visible,
    and 100 ms after a change if no frame came. On the Mac, a window hidden during a 264 MB
    receive showed the finished transfer when it came back. The phone build with this fix
    has not been tried on a phone yet.
- **The screen and notification stopping at 98 % with the app in front.** During back-to-back transfers the phone kept receiving while its screen and
  notification stayed at 98 %. The exact cause was not caught, so every link between the app
  and the page now recovers by itself (details in `vendor/README.md`): a change the page has
  not confirmed within 2 s is sent again; each reconnecting page is handshaked on its own
  thread with a 10 s limit, so one half-open connection cannot block the next; the page
  confirms on the socket the change came from; and a restarted server stores its new address
  before handing it out. Each part has a test that fails without it. On the Galaxy S24 Ultra,
  8 back-to-back sends of 256 MB with the chat open, then 4 more while the phone sent a file
  of its own, all reached the end on the screen and in the notification.
- **Receiving in the background, one transfer after another.** Android freezes an app in the
  background a few seconds after its service stops, and a frozen app takes no connections, so
  a sender's second transfer failed. The service now stays up for a minute after the last
  transfer, with a "GlideSend is ready to receive · Idle: 1 min" notification, then stops.
  Tested: 3 back-to-back sends of 256 MB to the phone with the app in the background all
  arrived; before, the second one failed to connect.
- **Files picked in a chat go to that device.** The picker hands its files over as one batch
  when it closes, and the batch goes to the chat that opened it. Files shared from another
  app wait in a card on the Devices page until you choose a device.
- **The transfer notification shows the transfer.** While sending or receiving, it shows the
  other device, the file on its way (with "+2 more" for files moving at the same time), a
  progress bar, the amount moved out of the total in KB, MB or GB, the speed, the folder files
  are saved to (or come from) and how many files are done. It updates once a second, uses the
  upload or download icon, and opens the app when tapped. An incoming request shows who wants
  to send how much. The title carries the numbers ("42% · 120 MB / 286 MB · 21 MB/s"), since
  Samsung phones show only the title and the bar while it is collapsed; expanded, it adds the
  time left. Its updates come from the same app loop as the screen, so the frozen screen above
  froze it too, and the same fix applies.
- **The transfer service keeps transfers alive in the background.** Android destroys a
  background app's network connections within about 5 seconds, which broke transfers and left
  the sender of an unanswered request with "connection reset". The service now also runs
  while a request waits for an answer and for Quick Save receives, which started without it.
  Every second the app also checks that something still needs the service and stops it
  otherwise, so its notification can no longer stay behind after a transfer.
- `scripts/android-bundle.sh` was run for the first time and fixed against what dx 0.7.10
  really generates. Each run starts from a fresh generated project, because dx rewrites its
  Gradle files but keeps Kotlin files copied in by an earlier run. `patch_android_project.py`
  raises `compileSdk` to 35, needed for `Service.onTimeout(startId, fgsType)`, while
  `targetSdk` stays at dx's 34. It also adds R8 keep rules for the members Rust calls over JNI.
- Release signing in `android-bundle.sh` fixed:
  - `zipalign` now uses `-P 16`, which aligns native libraries to 16 KB. The old `-p` aligned
    them to 4 KB only.
  - `zipalign` and `apksigner` are taken from the newest SDK build-tools, so they no longer have
    to be on `PATH`.
  - The keystore password is read with `env:`, so it no longer shows up in the process list.
  - The signature is verified after signing.
  - The signed APK is copied to `dist/android/GlideSend_<version>_<abi>.apk`.
  - Without a keystore the script warns that the release APK is unsigned.
- Checked in the signed release APK:
  - It is signed with APK Signature Scheme v2 and v3, and it is not debuggable.
  - `lib/arm64-v8a/libmain.so` has 16 KB-aligned LOAD segments.
  - The share intents (`SEND`, `SEND_MULTIPLE`) are present.
  - The permissions `FOREGROUND_SERVICE_DATA_SYNC` and `POST_NOTIFICATIONS` are present.
  - The service has `foregroundServiceType="dataSync"`.
  - After R8, the Kotlin classes and members that Rust and wry call over JNI are still present
    under their names, and the JNI functions are exported.
- Fixes after the first test on a phone (Galaxy S24 Ultra):
  - **Media button crashed the app.** It asked the Photo Picker for up to 200 items. The system
    picker allows at most `MediaStore.getPickImagesMaxLimit()` (100 by default), so androidx
    threw `IllegalArgumentException` on the UI thread. The picker now uses the system limit.
    If the Photo Picker is missing, the document picker shows photos and videos instead.
  - **"System" theme stayed light in dark mode.** dx's Android theme was
    `Theme.AppCompat.Light`, and for apps that target API 33+ the WebView's
    `prefers-color-scheme` follows the theme. The theme is now DayNight.
    `MainActivity` also reports the system dark mode to Rust at start and on every change, so the
    app switches while it is open. The status bar and navigation bar use the app's colors in
    both modes.
  - **One activity per process.** tao/wry start the Rust UI once per process, and a second
    `initialize_android_context` asserts, so a second or re-created activity closed the app.
    This could happen in three ways:
    - Sharing from another app opened a second activity, because `singleTask` was in the
      reference manifest but never applied.
    - Changing dark mode, font size, language or display size re-created the activity.
    - Back finished the activity, and Android before 12 then re-created it on the next launch.
    Now the activity is `singleTask` and handles those configuration changes itself, and Back
    moves the app to the background.
  - **File button** opened the Photo Picker, which shows only photos and videos. It now opens
    the system document picker for any file type. Media keeps the Photo Picker.
  - **Crash-proofing:**
    - Starting the transfer foreground service from the background can be refused on
      Android 12+. That refusal is now caught, and the transfer goes on without the service.
    - An unreadable shared or picked item no longer ends the executor thread and the app.
    - A failed JNI call no longer leaves its Java exception pending.
  - **Branding:** The app is named "GlideSend" instead of "GlidesendApp". The launcher icon
    is the GlideSend logo instead of the default Android robot, as an adaptive icon with a themed
    (monochrome) layer, drawn from vectors only (no bitmaps, so it is sharp at every size; Android
    7, which has no adaptive icons, gets the whole logo as one vector). The bitmaps dx writes for
    the icon are removed. Loaded from the APK file as a file manager does (`getPackageArchiveInfo`,
    `loadIcon`) on the phone and the tablet, it draws the logo. Other devices now see the phone's model (for example
    "Samsung SM-S928B") instead of "android".
  - Checked on the phone after these fixes: the Media button opens the picker, the "System"
    theme follows dark mode, and the phone and the Mac find each other.

### CLI
- A missing or unreadable input file is named in the error (`cannot read <path>: …`).
- `glidesend-cli receive --receive-link` also takes files from browsers at `/receive`.
- When the receiver takes only some of the files, the summary says so:
  `[COMPLETE] 2 of 3 file(s) (the receiver left out 1), …`. `receive` prints a message as
  `[MESSAGE] <sender>: <text>`.
- `receive` says when discovery could not start, and why, instead of running without it.

### Development
- New tests: `crates/glidesend-core/tests/hardening.rs` (13 tests, among them favorites and
  certificates, choosing files, and Receive via link), `tests/ranged.rs` (5 tests: parts cover
  a file exactly, large files sent in parts arrive intact over HTTPS with correct progress, the
  receiver refuses bad ranges) and unit tests in the core (7) and the app (15). All 50 tests
  pass; `clippy -D warnings` (desktop and Android) and `cargo fmt --check` are clean.
- Fast Mode tests: 14 in `fastmode.rs` (the Wi-Fi's channel, then 5 GHz, then any band;
  refusals, waiting for the group, closing a network made after Stop or left by an earlier run,
  idle limit, events as Kotlin writes them, QR escaping and drawing, noticing a phone's
  network), `a_scanned_device_learns_who_scanned_it` and
  `a_message_comes_with_its_request_and_nothing_is_saved` in `hardening.rs` and
  `a_message_is_one_text_and_arrives_when_accepted` and
  `work_started_by_a_closing_dialog_keeps_running` in the app,
  `a_sender_claiming_a_favorite_without_proof_is_marked_and_changes_nothing` in the app and
  `starts_next_to_an_app_that_does_not_share_the_port` in the core (macOS) and
  `clearing_a_chat_forgets_a_device_known_only_from_it` in the app (each fails without its
  fix), `the_app_goes_out_as_one_apk_named_after_its_version` and
  `the_logo_is_a_vector_of_the_whole_squircle` in the app. 90 tests in all.
- Interop with the LocalSend 1.19 app, re-run on the tablet after the changes above, both ways:
  the GlideSend CLI sent LocalSend 2 files (md5 checked), the GlideSend app sent it a message,
  and LocalSend sent the CLI a message and a file (md5 checked).
- `android-bundle.sh` builds with JDK 21 when it is installed (`GLIDESEND_JAVA_HOME` names
  another): Android's lint stops on JDK 25's version string.
- `FAST_MODE.md`: the SHAREit-style direct Wi-Fi link: what is built, what was tried on the
  tablet, the measurements, and what is not built.

## 0.4.0 (2026-12-04)

Measured results are in [BENCHMARKS.md](BENCHMARKS.md).

### Faster
- **Read-ahead on the sender.** Files are read on a blocking thread in 1 MiB chunks with 4 chunks
  queued ahead, so disk reads overlap encryption and network writes. Android file descriptors use
  the same path with positional reads (`pread`), replacing 64 KiB reads that were re-chunked twice.
- **Write-behind on the receiver.** Network chunks are queued without copying and written by a
  blocking thread with vectored writes (`write_vectored`). This removes two memory copies per
  chunk (`BufWriter` and `tokio::fs::File`) and keeps the async runtime free of disk work.
- **Smarter parallel uploads.** Up to 6 uploads at once (was 2). A small file takes one slot and a
  file of 8 MiB or more takes three, so small files fill the link while at most two big files run
  together. 6 stays under official LocalSend's limit of 8 connections per device.
- **Parallel checksums.** With "verify integrity" on, files are hashed in parallel (one per CPU
  core) instead of one after another.
- Final name selection and rename now happen in one blocking step instead of several async ones.

### More reliable
- No more panics in the receive path: path resolution returns errors instead of `assert!`
  (release builds use `panic = "abort"`, so a panic would have closed the app).
- The server keeps running when `accept()` fails temporarily (too many open files, aborted
  connections). Before, one such error stopped receiving until restart.
- TLS clients must finish the handshake within 10 s, so idle sockets no longer pile up.
- The receiver refuses transfers that do not fit on disk (HTTP 507) before any byte is sent,
  and the sender shows "Receiver does not have enough free storage". Disk-full during a transfer
  still fails cleanly and the next transfer works.
- Windows reserved names (`CON`, `NUL`, `COM1`…) are renamed (`_CON`) instead of failing.

### More secure
- PIN brute-force protection: after 5 wrong PINs an IP gets HTTP 429 for 5 minutes (official
  LocalSend blocks after 3). Applies to receiving and to Web Share.
- Connection limits: 128 in total, 16 per IP (official LocalSend: 64 / 8).

### Easier to find devices
- **Network scan fallback.** Besides multicast, GlideSend now asks every address of the local
  /24 networks for `/api/localsend/v2/info` (64 at a time, HTTPS then HTTP). Devices behind
  hotspots or guest Wi-Fi that drop multicast now show up. It runs once at start, and the app has
  a "Scan network" button. Devices appear as soon as they answer.

### CLI
- Errors are printed as readable messages with exit code 1 (no more Rust debug dumps).
- After sending: `[COMPLETE] 51 file(s), 478.2 MB in 0.93 s (514.1 MB/s)`, timed from the
  first byte (the receiver's "accept?" wait is not counted).
- Per-file lines only for files of 8 MB or more, so sending thousands of files stays readable.

### Development
- `Cargo.lock` is committed.
- New tests: `crates/glidesend-core/tests/hardening.rs` (7 tests) and 2 more unit tests.
  All 23 tests pass; `clippy -D warnings` and `cargo fmt --check` are clean.
- Benchmark tools in `scripts/bench/` (data generator, harness, Wi-Fi link simulator).

## 0.3.0

mTLS client certificate, certificate pinning, HTTP/1.1 only, upload size checks, session
expiry, Web Share PIN fix, positional reads for Android file descriptors, persistent identity,
folder structure. (Fixes from the review plan.)
