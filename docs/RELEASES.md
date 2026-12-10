# Release history

A short story of GlideSend so far, grouped by theme. Dates are release dates. Every change,
version by version, is in the [changelog](../CHANGELOG.md).

## 0.3.0 to 0.4.0: protocol-compatible base (2026-12-04)

- 0.3.0 added a TLS client certificate, certificate pinning, upload size checks, session
  expiry, a persistent device identity and folder structure.
- 0.4.0 made transfers faster: files are read ahead on the sender and written behind on
  the receiver, with up to 6 parallel uploads and parallel checksums.
- The receiver refuses transfers that do not fit on disk (HTTP 507) before any byte is sent.
- A PIN is blocked for 5 minutes after 5 wrong tries. Connections are limited to 128 in
  total and 16 per IP.
- A network scan of the local /24 networks finds devices that drop multicast.
- The command-line tool prints readable errors and a one-line summary with speed.

## 0.5.0: the chat app and a large first release (2026-12-05)

- Each device has a chat. The Devices page lists every device found or sent to before.
- Transfers show as bubbles with per-file and overall progress, speed and state.
- The Send page offers File, Media, Paste, Text, Folder and App. Texts go as messages.
- Favorites, Quick Save (Off, Favorites, On), per-file choice in a request and Receive via
  link were added.
- History keeps the last 500 finished transfers. Theme and language follow the system.
- Senders prove who they are with a certificate. A device that does not prove its name is
  marked "Not verified".
- A device can send and receive at the same time, up to 4 devices at once.
- A Receive on/off switch, Send GlideSend (APK to others), and screen-reader labels for
  switches were added.

## 0.5.0 to 0.5.3: Fast Mode and scanning a code (2026-12-05)

- Fast Mode opens a direct Wi-Fi link on Android and shows a QR code. Measured 78.0 MB/s
  Mac to tablet and 81.9 MB/s tablet to Mac, against 32.7 and 23.2 through the router.
- The phone can scan a code in the app. The scanner follows the code, then catches it with
  a short animation (0.5.2). The scanner starts faster in 0.5.2.
- The network goes on the home Wi-Fi channel when the phone is on 5 GHz. It turns off after
  10 minutes without a transfer.
- Chats show "Connected by Fast Mode" and "Disconnected" lines (0.5.3).
- Reconnect is offered from the chat and the device row. Leaving a chat ends its link.
- Mobile-data addresses are left out of links and scans (0.5.1).

## 0.5.0 to 0.5.1: speed and reliability of large transfers (2026-12-05)

- A file of 16 MiB or more goes in parts over several connections. On Wi-Fi one file went
  from 14.4 to 22.4 MB/s Mac to phone and from 13.7 to 18.1 MB/s phone to Mac.
- A dropped part is retried up to 4 more times, 0.5 s to 4 s apart.
- A new transfer from the same device is no longer refused as "busy" after a failure.
- Text fields no longer lose typed characters. Opening the app again while it is open no
  longer closes it. The app no longer stops after a permission prompt on Android.
- 0.5.1 introduced plain version numbers and a release script that builds the APK and the
  Mac app together.

## 0.5.4 to 0.5.14: transfers, resume and limits (2026-12-05)

- 0.5.4: a broken send goes on from where it stopped. The receiver keeps what arrived for
  an hour. A 629.1 MB retry moved only the missing 367.3 MB.
- 0.5.4: Retry sends only files that did not arrive.
- 0.5.5: temp files left by a closed app are deleted. The receiver shows the right speed
  for a continued file.
- 0.5.6: a retry goes on in the same message. A progress bar stays on every file message.
  "Stopped at N%" shows where a broken transfer ended.
- 0.5.7: a retry from the same device goes on without asking again. "Receive without
  asking" can be set per device.
- 0.5.9 and 0.5.10: a send waits 2 minutes for an answer. A send that stops moving for
  2 minutes ends. Queued sends to a silent device end together.
- 0.5.11 and 0.5.12: a meter shows when files do not fit. The receiver can pick what fits,
  and the sender gets "Send what fits".
- 0.5.13: Settings has a Save to folder, also for one request.
- 0.5.14: a code review brought many fixes, among them Cancel stopping a send at once,
  file names that read backwards being replaced, and the Mac CLI not following links.

## 0.5.15 to 0.5.17: battery, naming, Back and presence (2026-12-05 to 2026-12-06)

- 0.5.15: Receive is off by default. Sending never needs it.
- 0.5.15: the main card shows this device's name, which can be changed there.
- 0.5.15: Back goes one step back and leaves the app only on the Devices page.
- 0.5.15: the logo halo and the search icons no longer animate without end, which had kept
  the page redrawing. Progress is drawn at most four times a second.
- 0.5.15: Fast Mode can be turned on and off from inside the chat.
- 0.5.17: a device that goes quiet is checked and leaves the list if it does not answer.
- 0.5.17: chats show "joined" and "left" lines. Disconnect is on the device row.

## 0.5.16 and 0.5.18 to 0.5.21: Mac sharing and richer chats (2026-12-06)

- 0.5.16: on a Mac, send from Finder's Share menu, from Open With, or by dragging files
  onto a chat or the device list.
- 0.5.18: sent and received folders show as a tree in the chat, with a window for long trees.
- 0.5.18: a device you only sent to stays in your chats after a restart.
- 0.5.19: day dividers appear in chats. Left shows sooner in the open chat.
- 0.5.20: chats say "You joined" and "You left".
- 0.5.21: tree lines join folder rows. Received files say where they were saved.

## 0.5.22 to 0.5.26: notifications and background work (2026-12-06 to 2026-12-08)

- 0.5.22: "Copy texts automatically" is a per-chat switch, off by default.
- 0.5.23: notifications for what arrives while the app is not in front. They can be turned
  off in Settings.
- 0.5.23: after an update, a "What's new" view shows the notes of each release since the
  last version that ran.
- 0.5.24: on Android, a service stays up while Receive is on, so background sends arrive.
  The "Received" channel is high importance.
- 0.5.25: Forward sends a message on to another device. Tapping a notification opens its chat.
- 0.5.26: Notification style (Detailed, Compact, Minimal, Private) and "Pop up with sound"
  were added. A Mac shows transfer progress on the Dock icon.
- 0.5.26: the app opens without a flash of unstyled content.

## 0.5.27 to 0.5.29: device list and picking (2026-12-08)

- 0.5.27: the list shows requests first, then running transfers, then devices on the
  network, then the rest. Long names show in full.
- 0.5.27: Reconnect leaves the list after three minutes.
- 0.5.28: a long press picks devices. A bar offers Select all, Send, Favorites, Pin to the
  top and Delete.
- 0.5.28: filter chips show All, Online and Favorites with counts.
- 0.5.28: this device's own name shows in full on the top card.
- 0.5.29: hover colours apply only to real pointers, so a picked row stays picked on touch.

## 0.5.30: battery, translations and screenshots (2026-12-09)

- On Android, the wake lock taken for a transfer is released one minute after the last byte
  moved. Before, it could stay held for up to 30 minutes.
- Off screen, the app checks its addresses, asks about quiet devices and notes that it is up
  much less often. [Battery and background use](BATTERY.md)
- A temporary battery log in Settings measures time on and off screen, processor time and
  wake-lock time over a few days. It will be removed before the first public release.
- All 56 translated languages were translated again from scratch.
- The command-line tool can set its device model and type.
- Retried multi-connection transfers report 100% only after every part is acknowledged.
- New screenshots on every platform, in light and dark.

## 0.5.31 to 0.5.33: chats from notifications, incoming first (2026-12-09)

- 0.5.31: on a phone the device list starts near the middle of the screen, and sending
  starts from one tile (File, Media, Paste, Folder, App).
- 0.5.31: Android's Receive notification has Turn off Receive and Exit.
- 0.5.32: a device sending to you is first in the list, and its row says what is happening.
- 0.5.32: a tapped notification, banner or "Message from…" line opens its chat.
- 0.5.33: Turn off Receive on the notification answers at once.

## 0.5.34 to 0.5.36: deleting, safety and Windows and Linux fixes (2026-12-09)

- 0.5.34: a message can be deleted from a chat, and the files it brought too if you tick it.
  On a computer they go to the Trash or Recycle Bin. Sent files, your originals, are never
  touched.
- 0.5.34: a device claiming another's name without proof shows "Not verified". Requests,
  PIN tries and messages from one address are capped. A warning shows when received files
  include a program.
- 0.5.34: text or a link shared from another Android app arrives as a message.
- 0.5.34: Windows shows local times, and copy, paste and links work on Windows and Linux.
- 0.5.35 (Windows only): one GlideSend at a time; opening it again brings its window forward.
  The app file has GlideSend's icon.
- 0.5.36 (Windows and Linux only): the window and taskbar show GlideSend's icon instead of the
  Dioxus logo. Linux also runs one GlideSend at a time.

## 0.5.37 to 0.5.41: Exit, the diagnostic log and quieter chats (2026-12-09 to 2026-12-10)

- 0.5.37: Exit under Android's notification turns Receive off and ends every GlideSend
  process. The app opens next time with Receive off.
- 0.5.38: Settings › Diagnostics › Log records what GlideSend does: Receive on and off,
  devices joining and leaving, each request with its answer and duration, transfers and how
  they ended, failed connections, and a status line every few minutes. It stays on the device
  until you share, save or copy it. Share sends it in one tap. The battery log moved to the
  same section.
- 0.5.39: in Arabic, Close buttons read "غلق".
- 0.5.40: a transfer that finishes in under a second shows its speed too.
- 0.5.41: three or more Joined and Left lines in a row fold into one line, "8 updates", that
  opens with a tap.
