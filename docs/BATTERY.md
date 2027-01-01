# Battery and background use

GlideSend should cost nothing while nobody uses it. This page lists everything the app does
when it is not on screen, how often, and why.

## When GlideSend runs in the background

On Android, the app keeps running after you leave it in only two cases:

- **Receive is on.** Other devices can send to you while the app is closed, and Android shows a
  notification while that is possible. Receive is off by default, and sending never needs it.
- **A transfer is running.** The notification shows its progress until it ends.

With Receive off and no transfer running, nothing runs once you leave the app.

Both also hold after you swipe GlideSend out of Recents, on Android 8 and later: it goes on
without a screen for as long as its notification is there. **Exit** in that notification ends it.
Opened again, it starts afresh; while a transfer runs or a request waits for an answer, it shows
that first and starts once it is over. On Android 7, and on phones that close every app swiped
away, swiping it away still ends it.

## What keeps the phone awake

- **Wake lock.** GlideSend holds a partial wake lock only while bytes move. It is taken for
  three minutes at a time and renewed every minute while data still flows. It is released one
  minute after the last byte moved, even if no other update comes. Before 0.5.30, the lock could
  stay held for up to 30 minutes after a transfer ended.
- **Multicast lock.** Android drops multicast packets unless an app asks for them. GlideSend
  needs them to hear other devices announce themselves, so it holds the multicast lock only
  while the app is on screen, with Receive on or off.
- **No endless animations.** Nothing on screen animates without end. Transfer progress is
  redrawn at most four times a second.

## What runs while the app waits

| Job | On screen | Off screen |
|---|---|---|
| Announce this device to the network (only while Receive is on) | every 30 s | every 30 s |
| Check this device's own network addresses | every 3 s | every 15 s |
| Ask a quiet device whether it is still there | after 20 s of silence, 5 s for the open chat | after 120 s of silence |
| Note on disk that this device is still up | every 30 s | every 120 s |
| Update the transfer notification | every 1 s during a transfer | every 10 s, and at once when a transfer starts |
| Show transfer progress on the Dock icon (Mac only) | every 0.5 s during a transfer | every 0.5 s during a transfer |

The network is scanned when the app starts, when Receive is turned on, when the device joins
another network, when you tap refresh, when a computer wakes from sleep, and on Android when you
come back to the app a minute or more after the last scan. Each scan runs once and ends after a few seconds.
With each scan, favorites that are not on the network are asked once at their last address.

Each question to a quiet device wakes the Wi-Fi radio. That is why the app asks much less often
while it is off screen. The "joined" and "left" lines in chats still appear, at most a couple of
minutes late.

## Measuring it

A battery log measures this over a few days. It is off until you turn it on: **Settings ›
Advanced › Developer options**, then **Battery use**. **Battery log › Show** then shows, for each
of the last seven days:

- how long the app was on screen and off screen;
- how long it was ready to receive while off screen;
- the processor time it used;
- how long it kept the phone awake for transfers (Android);
- how many presence checks and network scans it made, and how many times it started.

**Copy log** copies an hourly table to paste into a spreadsheet. The log is a file in the
app's own folder. It never leaves the device unless you copy it, and it keeps about 800 KB at
most. Turned off, it adds nothing more.
