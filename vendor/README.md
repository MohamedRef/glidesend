# Patched dependencies

Two Dioxus 0.7.10 crates and tao 0.34.8 are built from here instead of crates.io, through
`[patch.crates-io]` in the root `Cargo.toml`. The tao section is at the end. Both are the published 0.7.10 sources
(MIT OR Apache-2.0, © DioxusLabs; the license texts are in this folder) with one fix,
marked "Study apps patch" in the code.

They are copied unchanged from `vendor/` of MohamedRef/study-libs at commit
`1be06a51df8e958046ef0d975396a3370e88f154`, where the same fix already ships in the
Steps, Batna and Kabar apps. Upstream PR DioxusLabs/dioxus#5812 is the same idea.
Remove this folder and the patch table once a Dioxus release carries an equivalent fix.

## Why: the screen stopped updating after leaving the app

Dioxus sends every screen change to the WebView over a localhost WebSocket and waits
for the page to say "applied" before it renders again. When Android freezes an app in
the background it destroys the app's TCP sockets, this one included. Upstream 0.7.10
then loses the change that was on its way, or refuses the page's reconnect. Either way
the next render waits forever: taps still scroll and highlight, but nothing on screen
changes until the app is restarted.

## What changed

- `dioxus-desktop/src/edits.rs`: each webview keeps its changes queued until the page
  acknowledges them by sequence number. A new socket for the same webview takes over
  and is sent the oldest unacknowledged change again; a socket that dies during the
  handshake no longer panics the accept loop. Test:
  `cargo test --manifest-path vendor/dioxus-desktop/Cargo.toml --lib reconnect`.
- `dioxus-interpreter-js/src/js/native.js` (and `src/ts/native.ts`, kept in step by
  hand): every change starts with its 8-byte little-endian sequence number; the page
  skips one it already applied, acknowledges the highest, survives a change that
  throws, and only the current socket reconnects. `build.rs` was removed because it
  needs Bun to regenerate the JS, so edit `native.js` directly.

## GlideSend's own change on top

`dioxus-interpreter-js/src/ts/native.ts` (marked "GlideSend patch") and the same logic
in the minified `src/js/native.js`, which is the file that ships. The page applies a
change from a frame callback (`requestAnimationFrame`), and a hidden page gets none, so
it confirmed nothing and the app stopped running while in the background. Now a hidden
page applies queued changes at once, the page applies them again when it becomes
visible (`visibilitychange`), and a 100 ms timer applies them if no frame came. Applying
is idempotent (each change carries its sequence number), so the frame, the timer and
the visibility event may all fire.

## GlideSend's changes for the stuck screen during transfers

On the phone the screen once stopped at 98 % while files kept arriving, and the
notification stopped with it. Dioxus runs nothing, the notification loop included,
until the page confirms the last change, so one lost confirmation holds the whole app.
These changes make every link of that loop recover by itself. They are marked
"GlideSend patch" in the code.

- `dioxus-desktop/src/edits.rs`
  - Each new connection does its WebSocket handshake on its own thread with a 10 s
    timeout. Before, the handshake ran on the accepting thread with no timeout, so one
    half-open connection kept every later reconnect from being accepted.
  - A change the page has not confirmed after 2 s is sent again on the same socket.
    The page skips one it already applied and confirms again, so a lost confirmation
    costs 2 s instead of the whole app.
  - When the server has to restart, it stores its new address before it wakes the code
    that hands the address to the page. Before, the page could be sent the old address.
  - A failed accept that the OS reports as aborted or interrupted no longer restarts
    the server.
  - Tests: `an_unacknowledged_edit_is_sent_again` and
    `a_stalled_handshake_does_not_block_the_next_connection` next to the existing one.
- `dioxus-interpreter-js` (`src/ts/native.ts` and the shipped `src/js/native.js`): the
  page confirms a change on the socket that change came from. After a reconnect the
  newest socket may still be opening while the app waits on the old one.

Checked on the Mac by these tests, then on the Galaxy S24 Ultra on 2026-12-04: 8 back-to-back
sends of 256 MB with the chat open, and 4 more while the phone sent a file of its own, all
reached the end on the screen and in the notification.

## GlideSend's change for an app that stopped in the background (Android)

On the phone a send to the Mac ended with "declined" after two minutes, but the notification
said "Waiting to accept" for ten more, until the app was opened. Android freezes a hidden
WebView's page process even while the app itself runs a foreground service for a transfer,
and a frozen page confirms nothing, so Dioxus ran nothing: not the send's result, not the
notification, not the timer that stops the service.

- `dioxus-desktop/src/edits.rs` and `src/webview.rs`: the app waits for the page to apply a
  change for at most `PAGE_BEHIND_AFTER` (1 s). After that it goes on without the page. What
  it renders meanwhile is collected in the same change buffer and sent as one change once
  the page has applied the one in flight. A buffer holds any number of renders: the end
  marker is added only when it is sent. One shared timer thread wakes the app when the time
  is up. Test: `a_page_that_stops_answering_does_not_hold_the_app`.

## GlideSend's change for the microphone on Windows

`dioxus-desktop/src/protocol.rs` and `src/webview.rs` (marked "GlideSend patch"): the page
comes from `https://dioxus.index.html/` on Windows, as on Android, instead of `http://`.
WebView2 gives the microphone only to a secure page, so no voice message could be recorded.
The socket the page's changes come over stays `ws://127.0.0.1`, which Chromium lets a secure
page open (tried in Chromium with both schemes).

## GlideSend's change for the tray icon

`dioxus-desktop/src/app.rs` (marked "GlideSend patch"): a click on the tray icon also restores a
minimized window. Before, it asked for the focus, which a minimized window does not take.

## tao 0.34.8: the app stopped after a permission prompt (Android)

`tao/` is the published tao 0.34.8 (Apache-2.0, © The Tauri Programme in the Commons
Conservancy; its `LICENSE` is in that folder) with one change in
`src/platform_impl/android/mod.rs`, marked "GlideSend patch". It is upstream's fix,
tauri-apps/tao#1304 (commit `beb8824915`, August 2026), which no tao release that Dioxus
0.7.10 can use carries yet.

Tao read the queued user events, among them Dioxus's "poll the app", only when the looper
reported a wake. When the activity's event pipe and the wake became ready at the same time,
the looper returned the pipe and the wake was lost, which Android's documentation allows
("All return values may also imply ALOOPER_POLL_WAKE"). Nothing then polled the app again,
so every later wake-up went nowhere and the screen and all of the app's tasks stopped.

On the tablet (Samsung SM-X730, Android 17) this happened when a permission prompt closed:
its answer woke the app at the same moment the activity resumed. Turning Fast Mode on with
the Nearby devices permission refused froze the app on 3 of 3 tries; with the fix the
refusal message appeared on 6 of 6 tries. Counters added for the diagnosis (and removed)
showed the cause: after the prompt, the tap's event still reached Rust, but no wake-up
followed. Now every pass of the loop reads the queued events, as upstream does.

There is no automated test: the looper exists only on Android.
