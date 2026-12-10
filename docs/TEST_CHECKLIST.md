# GlideSend test checklist

Written for 0.5.34, for a tester with a Windows PC, an Android phone and an iPhone running
LocalSend.

## Setup

Three devices take part: a Windows PC and an Android phone running GlideSend 0.5.34, and an iPhone running LocalSend. Tick each item as it passes. If one fails, leave it unticked and add a comment on it.

- [ ] **Windows:** unzip the ZIP that matches the PC. Most PCs take x64; Windows on ARM laptops (Snapdragon) take arm64. Run glidesend-app.exe from the unzipped folder.
- [ ] **Windows:** if "Windows protected your PC" appears, choose More info, then Run anyway. This build is not signed yet.
- [ ] **Windows:** when Windows Firewall asks, allow GlideSend on Private networks. The Wi-Fi network itself should be set to Private in Windows settings.
- [ ] **Android:** install GlideSend-0.5.34-android-arm64v8.apk and allow installing from this source when asked. Android 7 or later on a 64-bit phone.
- [ ] **Android:** allow notifications and Nearby devices when GlideSend asks.
- [ ] **iPhone:** install LocalSend from the App Store and allow Local Network access when iOS asks.
- [ ] All three devices are on the same Wi-Fi network: not a guest network, and with any VPN turned off.
- [ ] Give each device a clear name (Settings in GlideSend, Settings in LocalSend), so every report says which device did what.

## Finding devices and the main screen

Receive is off when GlideSend first starts; sending works without it, but a device is only found by others while Receive is on.

- [ ] Turn Receive on in GlideSend on Windows and on Android. Each shows the other within about 10 seconds.
- [ ] With LocalSend open on the iPhone, the iPhone appears in GlideSend on both Windows and Android.
- [ ] Both GlideSend devices appear in LocalSend's Send tab on the iPhone.
- [ ] Your own name and tags show on the main card; a long name wraps instead of being cut.
- [ ] Devices that are online are listed first. The All, Online and Favorites chips each show the right devices.
- [ ] Long-press a device to start picking: mark one as a favorite, pin one, and check both show.
- [ ] Pick two devices and send one photo to both at once. Both receive it.
- [ ] Turn Receive off on Android. Windows shows it offline within about a minute. Turn Receive back on and it returns.

## Sending between Windows and Android

Run each item in both directions unless it says otherwise, and open what arrived to check it is whole.

- [ ] One photo. The receiver asks first; accept, and the photo opens.
- [ ] Ten or more photos in one send.
- [ ] A video over 1 GB. Note the speed shown and how long it took.
- [ ] A folder with subfolders. The chat shows the folder tree, "… more" opens the full list when it is long, and "Saved in" says where it went.
- [ ] A text message and a link. The link opens when tapped or clicked.
- [ ] Decline a send on the receiver. The sender shows it was declined.
- [ ] Cancel a send halfway, once from the sender and once from the receiver.
- [ ] Resume: during a big send, turn Wi-Fi off on the receiver for about 10 seconds, then on, and send again. It continues where it stopped, and the file opens.
- [ ] Send in both directions at the same time. Both finish.
- [ ] Send a file with the same name twice. The second is saved as "name (1)".
- [ ] Send a folder named like a file already in the save folder (for example a folder "Trip" when a file "Trip" exists). It is saved as "Trip (1)".

## iPhone with LocalSend

Keep LocalSend open on screen with the iPhone unlocked while it receives: iOS pauses it in the background.

- [ ] iPhone to Android: photos and a video from LocalSend. Android asks, accepts, and the files open.
- [ ] iPhone to Windows: the same.
- [ ] Android to iPhone: photos and a video. LocalSend asks, and the files appear where LocalSend saves them (Photos or Files).
- [ ] Windows to iPhone: the same, plus a PDF or other document.
- [ ] A text message from the iPhone shows as a chat message in GlideSend; a text from GlideSend shows in LocalSend.
- [ ] A folder from Windows to the iPhone arrives with its subfolders.
- [ ] Share via link: in GlideSend on Android or Windows, choose Share via link, pick files, and open the link in Safari on the iPhone. The download works.
- [ ] Lock the iPhone during a send to it. Note what happens, then unlock and send again: it should finish.
- [ ] The iPhone's name shows correctly in GlideSend, without "Not verified" next to it.

## Chat features

Every device has its own chat holding what was sent and received. Check these on both Windows and Android.

- [ ] The chat shows day dividers, and lines for "You joined", "You left", and the other device joining and leaving.
- [ ] Forward a received file to another device from its message.
- [ ] Copy a text message and paste it in another app.
- [ ] Turn on Copy texts automatically in one chat. A text from that device lands on the clipboard by itself; a text from another chat does not.
- [ ] Delete a received message (the bin icon). The dialog offers to delete its files too, unticked, with their size. Leave it unticked: the files stay.
- [ ] Delete another received message with the box ticked. On Windows the files go to the Recycle Bin and can be restored; on Android they are gone.
- [ ] Delete a sent message. Only the chat entry goes; the original files on the sender stay.
- [ ] Long-press to pick several chats and delete them, with and without the files box. A line afterwards says what was deleted.
- [ ] Disconnect in a chat ends the connection, and the chat says so.
- [ ] Close GlideSend and open it again. The whole history is still there.

## Android only

- [ ] Share photos from the Gallery to GlideSend, pick a device, and they send.
- [ ] Share a link or text from Chrome to GlideSend. It waits as a message until you pick a device, then sends.
- [ ] Save to: pick a folder in Settings. New files land there, and Forward still works for them.
- [ ] With Receive on, lock the phone and send from Windows. A notification asks; accept it from there, and the transfer runs with progress in the notification.
- [ ] Try the notification style "Pop up with sound" in Settings, and check it pops up and plays a sound.
- [ ] Tap a GlideSend notification. It opens that device's chat.
- [ ] Turn off Receive from the notification. It stops at once.
- [ ] The Back button steps back inside GlideSend before it leaves the app.
- [ ] Fast Mode: turn it on. A QR code appears. Scan it with the iPhone Camera and join the DIRECT-… Wi-Fi it offers.
- [ ] With the iPhone on the Fast Mode network, open LocalSend. Android appears; send a video both ways and note the speed.
- [ ] Leave Receive on overnight. In the morning, send a screenshot of Settings, Battery log, and of Android's battery use for GlideSend.
- [ ] Settings › Diagnostics › Log shows what GlideSend did, newest at the bottom. Share opens Android's share sheet with the log as a file; Save to Downloads puts a copy in Download › GlideSend.

## Windows only

Nobody has run GlideSend on a real Windows PC before this test, so every rough edge here is worth a comment.

- [ ] The window opens without errors and the text is sharp. Note the Windows version (10 or 11) and the screen scaling.
- [ ] Chat times show the PC's local time, with the date.
- [ ] Copy and paste work in GlideSend. A link in a message opens in the browser.
- [ ] Show in folder opens File Explorer with the file selected, including for a file whose folder name has spaces or commas.
- [ ] Send an .exe or .apk to the PC. GlideSend warns that it is a program. In its file Properties, Windows says it came from another computer.
- [ ] Switch the language to Arabic in Settings. The layout turns right to left and nothing overlaps; switch back to English.
- [ ] Drag the window narrow and wide. Nothing is cut off.
- [ ] Receive a large file while the PC is low on space (optional). GlideSend refuses it before it starts, saying there is not enough room.

## Safety checks

- [ ] Set a PIN on Windows. A send from Android asks for it: a wrong PIN is refused, the right one goes through.
- [ ] With the same PIN set, send from LocalSend on the iPhone. LocalSend asks for the PIN, and only the right one works.
- [ ] Turn on Quick Save for a favorite device. Its files arrive without asking; a device that is not a favorite still asks.
- [ ] Name check: rename the iPhone in LocalSend to exactly the Android phone's name. GlideSend on Windows marks it "Not verified". Rename it back afterwards.
- [ ] Auto-copy ignores texts from that "Not verified" device.
- [ ] On Android, turn Wi-Fi off with mobile data on. Nothing reaches GlideSend over mobile data; turn Wi-Fi back on.
- [ ] Turn Wi-Fi off on one device. The others show it offline within about a minute, and its chat says it left.

## How to report a problem

Comment on the item that failed and leave it unticked. Each report needs:

- Which device and its system version (for example Windows 11, Android 14, iOS 18).
- What you did, what you expected, and what happened instead.
- A screenshot or a short screen recording.
- The time it happened, to the minute.
- For a failed send: file type, size, and how far the progress got.
