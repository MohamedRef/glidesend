# Fast Mode

Fast Mode lets an Android device create a direct Wi-Fi network for file sharing. Show its QR
code to a nearby device or enter the displayed network name and password in Wi-Fi settings.
GlideSend discovers peers after they join.

In tests with a Samsung SM-X730 tablet and a MacBook on 2026-12-04, the direct link transferred
files at 78.0 MB/s from Mac to tablet and 81.9 MB/s from tablet to Mac. See the measurements
below for the home-router baseline and channel details.

## What is built

- **The phone opens the network** (Android): Devices › the Fast Mode button (a dot with two
  arcs) › Turn on, with a random network name (`DIRECT-SS-GlideSend-XXXX`) and password (12
  characters, 60 bits, in groups of four). **Channel:** when the phone is on 5 GHz Wi-Fi it asks
  for that same channel first, then any 5 GHz channel, then any band. Left to choose, Android
  put the network on channel 161 once, which the Mac could not find ("Could not find network"),
  and on a channel other than the home Wi-Fi's the radio switches between the two: the
  tablet's home Wi-Fi fell to 5–10 MB/s while Fast Mode was on, against 15–31 MB/s on the same
  channel (table below).
  The dialog shows a QR code (the standard `WIFI:` code, checked to decode exactly with macOS's
  CoreImage reader), the name, the password (Copy), the band and how many devices joined. A card
  on the Devices page shows it is on, with Stop.
- **It closes by itself** after 10 minutes without a transfer, when Wi-Fi is turned off, and
  when the app closes, so the phone's Wi-Fi goes back to normal. An app update or a force stop
  ends the app without closing the network (seen on the tablet: it stayed open after the
  update), so at each launch the app asks Android for its network and closes one named
  `DIRECT-SS-GlideSend-…` (seen closed 4 s after the next launch). Other apps' networks are
  left alone.
- **Finding each other.** A device that joins gets a new address, which GlideSend notices
  (every 3 s) and scans that network at once. Every scan hit is now also told about the scanner
  (`POST /register`, as LocalSend's HTTP discovery does), so the phone lists the Mac that found
  it; the phone also scans when Android reports a new device in the group.
- **Scanning the code in GlideSend** (Android, as SHAREit's Send): the Fast Mode dialog now
  offers *Show code* (the network above) and *Scan code*; a scan button next to it opens the
  scanner directly. The scanner shows the camera full screen (the page's `getUserMedia`; wry
  would ask Android for the Camera permission, but takes a prompt dismissed with Back for yes,
  so GlideSend asks first, from `MainActivity`, and the page only opens the camera once it is
  allowed; the page asks for continuous focus where the camera has it) and hands Rust a greyscale copy of the part of the picture on the screen,
  scaled to 640 pixels on its longer side, each time the camera has a new picture (at most 25 a
  second) and Rust has answered the last. Rust finds every QR code there with `rqrr`, read or
  not yet, and drops shapes that can't be a code; `judge` picks a Fast Mode code first, then any
  code read, then the largest code not read yet, and `read_scanned_code` sorts what was read:
  a Wi-Fi Direct network (`DIRECT-xy…`, a WPA password of 8–63 characters) is joined; another
  Wi-Fi code or any other code is named and scanning goes on. Rust answers with the code's four
  corners, and the page moves the brackets there (centre, size, turn; they turn the shortest
  way, since they look the same a quarter turn round) with a 140 ms glide: they follow a code
  before it reads, lock green on a Fast Mode code, go red on another code, and drift back to the
  middle 0.5 s after the code leaves view. Reading took 2.8 ms (no code) to 4.4 ms (a code) for
  a 640 × 360 picture on the test tablet (SM-X730), about as on the Mac. Where the WebView has
  Android's own QR reader (`BarcodeDetector`, the Shape Detection API backed by Google Play
  services; the tablet has it), the page reads each picture with it in place and sends Rust only
  the codes found, with their corners, and Rust checks them (`page_sightings`) and judges them
  the same way. On the tablet the first picture came 2.56 s after the scanner opened, and the
  phone's code locked 3.93 s after it opened; a picture took 27.6 ms in the page and 2.2 ms in
  Rust. The log line `glidesend scanner:` (logcat, `RustStdoutStderr`) gives these times, and
  since 0.5.2 where the time before the first picture goes: the permission (`go_ms`), the
  camera's stream (`camera_ms`), the video playing (`play_ms`) and the reader (`reader_ms`, now
  set up while the camera starts; with 0.5.2 the first picture came at 0.74 s and the code
  locked at 1.06 s, the stream taking 0.58 s of it). **The catch** (0.5.2): on a Fast Mode code the picture
  stops, dims and blurs, and the code, cut out of it, comes to the front: to the middle,
  upright, larger, with the brackets round it (380 ms); a green line reads it (280 ms); a check
  pops and two rings go out from it, into the network; the scanner fades, about 1.3 s in all.
  The phone joins the network from the moment the code locks, so the catch costs no time when
  the join takes longer. The join took 0.44 s on the tablet once (GlideSend on the other phone
  found 43 ms after) and 4.45 s the next time (found 142 ms after): Android had switched the
  tablet's Wi-Fi Direct off while idle, set it up again in 47 ms, then spent 4.25 s scanning
  for the group on every channel, since the code carries no channel. Where Android asks for less motion, only the check shows, in place. If
  the camera doesn't start, the scanner
  says why, with *Try again* and, when Android says Camera isn't allowed
  (`checkSelfPermission`, asked from Rust over JNI), *Open settings* (App info).
- **Joining it beside the phone's own Wi-Fi.** The phone joins as a Wi-Fi Direct member
  (`WifiP2pManager.connect` with `WifiP2pConfig.Builder().setNetworkName().setPassphrase()`,
  Android 10+), not with `WifiNetworkSpecifier` as planned below: that one shows Android's
  "connect to device" confirmation and, on most phones, drops the home Wi-Fi; a Wi-Fi Direct
  member keeps it. When Android reports the link (`requestConnectionInfo`: formed, not the
  owner, the owner's address), GlideSend asks the phone that showed the code for GlideSend on
  ports 53317 and 53318, every second for up to 20 s, tells it about this phone (`/register`),
  and opens it as a tap does, so files picked before scanning go at once. A card on the Devices
  page shows *Joining…* / *Connected* with Leave; joining gives up after 30 s, and the card says
  why (permission, Wi-Fi off, Android 9 or older, busy, not found, the network closed).
- **The phone that showed the code opens the chat** (as SHAREit does): a device that shows up
  on its network's addresses (192.168.49.x, not .1) where it wasn't before closes the code and
  opens that device's chat, once, so files picked first go to it (`AppState::found`,
  `a_device_joining_from_the_code_opens_its_chat_on_the_phone_that_showed_it`). Measured
  2026-12-05: the tablet scanned the phone's code and each side was on the other's chat; then
  268.4 MB went from the tablet (the CLI) to the phone app over the phone's network in 2.47 s,
  108.7 MB/s, md5 matching. LocalSend and GlideSend can't be told apart on the network (both
  register the same LocalSend v2.1 fields), so on a computer running both, the chat that opens
  is the first one found.
- **Inside the chat** (0.5.15), as SHAREit shows it: a strip under the chat's bar shows the
  direct link with that device, with a switch that turns it on (the code to show or scan) or
  ends it, and Reconnect once the link has dropped. In the device list (0.5.17) a linked device
  shows Disconnect on its row, which ends the link without opening the chat and waits while a
  transfer with that device runs. Reconnect shows on the row for 3 minutes after the link
  drops (0.5.27), then stays only in the chat, so the list does not fill with old links.
- **On a Mac** the same button explains how to join (Wi-Fi menu, the password shown on the
  phone), and a notice says when the Mac is on a phone's network (it has no internet there).

Where the code is: `crates/glidesend-app/src/fastmode.rs` (every decision: names and passwords,
channel and band order, waiting for the group, idle limit, closing a leftover network, the QR
code, reading a scanned code, joining and giving up; 20 tests), `scanner.rs` (the camera page,
the QR reader, the brackets and the catch; 11 tests: reading, where the corners are, following a
code that doesn't read yet, ignoring shapes that aren't codes, choosing among codes, naming a
refused camera, checking the codes Android's reader found, odd sizes, 400 odd pictures (a panic
would close the app), the page's start and catch messages, and that every element and step of
the catch has its markup and style),
`android/kotlin/dev/glidesend/app/FastModeHost.kt` (only calls `WifiP2pManager` and reports its
answers as JSON events), `platform.rs` (the JNI glue), `ui.rs` (`FastModeDialog`,
`FastModeCard`, `FastJoinCard`, `find_fast_mode_host`). A debug build on a computer can play the phone's part for looking at the
screens: `GLIDESEND_DEV_FAST_MODE=5180` (or `2412`, or `denied`), see `devpage.rs`.

Not built from the plan below: the `glidesend://fast` link that would pin the host's certificate
before the first byte (the usual TLS pinning after discovery still applies; the code stays the
standard `WIFI:` code so that any phone camera can join too).

## Tried on the tablet

1. Turn on: Android asked for "Nearby devices"; the dialog showed the QR code (photographed
   from the tablet's screen, it decodes to exactly the network name and password), 5 GHz and
   "Nobody yet".
2. The Mac joined `DIRECT-SS-GlideSend-…` with the password at the first try (802.11ax,
   channel 36, 80 MHz, WPA2) and got 192.168.49.110. The card on the tablet said "1 device".
   The Mac has no internet there, so the test ran as a background job that brings it back.
3. Within 11 s of joining, the Mac app listed the tablet (`192.168.49.1`) and the tablet listed
   the Mac. Two discovery bugs had to be fixed for that: the tablet scanned before the Mac had
   its address (it now scans 4 s and 12 s after a device joins), and the Mac app dropped a scan
   asked for while another was running (it now runs it afterwards).
4. Stop closed the network within 3 s; both devices went back to the home Wi-Fi.
5. Refusing the permission: "Fast Mode needs the Nearby devices permission" appears and the app
   carries on (6 of 6 tries). Before, the app froze when the prompt closed (3 of 3 tries); the
   cause was a lost wake-up in tao's Android event loop, fixed in `vendor/tao`
   (`vendor/README.md`). Allowed again afterwards, Turn on and Stop worked as before.

## What SHAREit's fast mode is

It is not a special radio protocol. The receiving phone opens its own Wi-Fi network, the other
device joins it, and the files go over ordinary TCP on that network. The Wi-Fi name and password
reach the other device out of band (a QR code, sometimes Bluetooth), so nobody types them.

Why it is faster: on a home network every byte crosses the air twice (sender → router →
receiver), and the router's other traffic shares that airtime. On the phone's own network each
byte crosses once. It also works where there is no router, or where the router keeps devices
apart (guest networks, "client isolation").

## How GlideSend would do it

The LocalSend protocol does not change: HTTP/1.1, TLS, certificate pinning and discovery stay as
they are. Only the network underneath changes.

1. **Host (Android).** `WifiP2pManager.createGroup(channel, config, listener)` with
   `WifiP2pConfig.Builder` (API 29+): `setNetworkName("DIRECT-xy-…")`, `setPassphrase(…)`,
   `setGroupOperatingBand(GROUP_OWNER_BAND_5GHZ)`, and on failure `GROUP_OWNER_BAND_AUTO`. The phone
   becomes an access point at `192.168.49.1`. Laptops and iPhones see it as an ordinary WPA2
   network, so they join without any Wi-Fi Direct support of their own.
2. **QR code.** The host shows two codes:
   - the standard `WIFI:T:WPA;S:<ssid>;P:<psk>;;` code, which any phone camera can join;
   - a `glidesend://fast?...` link carrying the address, the port and the host's certificate
     fingerprint, so the joining app pins the host's certificate before the first byte.
3. **Join (Android).** `WifiNetworkSpecifier` + `ConnectivityManager.requestNetwork`, then
   `bindProcessToNetwork(network)` while the transfer runs, and `bindProcessToNetwork(null)` after.
   Android shows its own "connect to device" confirmation; that cannot be skipped.
4. **Join (Mac).** The user picks the `DIRECT-…` network in the Wi-Fi menu, or scans the QR code
   with the phone that hosts it. GlideSend on the Mac then finds the phone by discovery or by the
   subnet scan (`192.168.49.0/24`), which already works without multicast.
5. **Teardown.** `removeGroup()` when the transfer ends or after a short idle timeout, so the phone
   goes back to its normal Wi-Fi.

Permissions: `NEARBY_WIFI_DEVICES` with `neverForLocation` on Android 13+, `ACCESS_FINE_LOCATION`
with `maxSdkVersion="32"` below that, and `CHANGE_WIFI_STATE`.

## Known limits

- One radio: a phone hosting the group may drop or slow its own Wi-Fi connection while the group
  runs (it depends on the chip). Mobile data keeps working.
- Some countries block 5 GHz channels for phone-hosted networks; `GROUP_OWNER_BAND_AUTO` then
  falls back to 2.4 GHz, which is slower than a good router.
- Setting up the group takes a few seconds, so it only pays off for large transfers.
- iPhones cannot host. Two Macs cannot use it (no Android in the middle).

## Why not the alternatives

- `WifiManager.startLocalOnlyHotspot`: the app cannot choose the band, name or password, and many
  phones put it on 2.4 GHz.
- Wi-Fi Aware: works only between some Android phones, never with a Mac.
- Mac-to-phone Wi-Fi Direct negotiation: macOS has no Wi-Fi Direct API for apps, so the Mac has
  to join the phone's network as a normal Wi-Fi client (step 4).

## Measured

2026-12-04, MacBook and the SM-X730 tablet, one 256 MiB file per run, 6 connections, medians
of 5 runs in MB/s (range). Mac → tablet sends from the Mac CLI to the tablet app; tablet → Mac
from the CLI on the tablet to the Mac CLI. Details in `BENCHMARKS.md`, section 4.

| Network | Mac → tablet | Tablet → Mac |
|---|---|---|
| Home router, Fast Mode off | 32.7 (30.1–33.0) | 23.2 (21.1–25.2) |
| **Fast Mode, on the home Wi-Fi's channel** (36) | **78.0 (76.5–81.0)** | **81.9 (75.6–90.9)** |
| Fast Mode, on another channel (48; before the channel choice) | 71.8 (68.6–72.6) | 51.3 (49.4–53.0) |
| Home router while Fast Mode is on, same channel | 31.4 (20.2–33.5) | 15.5 (10.4–25.4) |
| Home router while Fast Mode is on, another channel | 5.1 (3.8–5.7) | 10.0 (5.5–12.3) |

Each byte crosses the air once instead of twice, and the router's other traffic is not in the
way. On the same channel the tablet's radio does not switch between two channels, which is why
tablet → Mac gains most from the channel choice. The home Wi-Fi still slows while Fast Mode is
on, so the dialog says to stop it when done.

## Notes on the uploaded blueprint

The blueprint the user shared proposes the same design (autonomous group owner, QR bootstrap,
LocalSend protocol unchanged). Two of its claims are wrong for GlideSend:
- Joining with `WifiNetworkSpecifier` is not silent; Android asks the user.
- GlideSend's receiver did not ask senders for certificates. Since this release it does (see the
  changelog), except while browsers are served.

Its throughput figures (60–100 MB/s) come from sources that could not be checked, so they are
not used here.
