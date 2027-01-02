# Privacy

GlideSend exchanges files and text with devices you choose. It needs no account, and the app
includes no advertising or analytics SDKs.

## Network and storage

Device discovery announces your device’s display name, type and certificate fingerprint to
peers on the local network. Receive is off until you turn it on: until then nothing can send to
your device. Transfers go directly between devices or between a device and a
browser when link sharing is enabled. Android Fast Mode can create a direct Wi-Fi link and show
the credentials in a QR code for the device you want to connect.

GlideSend sends no crash reports or usage counts. It connects to devices on your local
network or to an address you enter. Transfers between GlideSend devices are encrypted with
each device's own certificate.

On Android the system's web view draws GlideSend's screens. GlideSend gives it no way to the
internet, so it cannot ask Google what could fill a text field, as it does in other apps.

On direct installations, **Settings › Updates** checks GitHub for the latest release when you
choose **Check now** or enable a schedule. Scheduled checks are off by default. When you start
an update download, GlideSend first asks GitHub whether a newer release came out, then can retry
the download in the background using GitHub's download and asset links. GitHub receives your IP address, app version and the requested file or byte range.
GlideSend saves partial downloads in its private updates folder so you can resume them.
Cancelling deletes the partial download. GlideSend checks the file size and SHA-256 before it
offers to install the update. Recognized F-Droid clients handle their own updates.

Settings, trusted devices, the names and folders you give other devices, chat history and unsent drafts (the words typed in a chat and the
files waiting above its message field, kept by where they are on your device) are stored on
your device, in a folder only your user account can read. With Save to history off, drafts
are not written to disk either. On Android they are left out of cloud backups and device-to-device
copies, so the device's private key never leaves it. Received files are saved to the folder you
choose; on macOS and Windows they are marked as coming from another computer, so the system
checks them before they open. Removing a chat removes its history from GlideSend. Files already
saved to the destination remain there.

Clipboard sync is off for every device. Turned on in a chat's menu, text you copy on this
device is sent to that device as a message, only while it is on the same network, and nothing
is sent anywhere else. On Android the clipboard is read only while GlideSend is on screen. A
password that a password manager marked as secret when copying it is not sent; one copied from an
app that sets no such mark is a text like any other.

Smaller photos (Settings › Send) is off. Turned on, each photo is sent as a new, smaller JPEG
made on this device, without the camera's notes such as where it was taken. The copy is kept in
GlideSend's private folder for 30 days, so the chat can show it and a broken send can go on.

The microphone is used only while you record a voice message in a chat (the microphone button
next to the message field). The recording is sent to that device alone, and kept in GlideSend's
private folder (the 300 newest) so the chat can play it again.

The send shortcut (Settings › Send, computers) is off. With a device picked there, GlideSend
reads the clipboard only when you press the shortcut, and sends what it holds to that device.

Settings › Advanced › Developer options has extra logs, all off unless you turn them on: a
battery log (how long the app was on and off screen and how much work it did in the
background), and the detail of sending and receiving or of finding devices, added to the
diagnostic log below. They are files in the app's own folder, never sent anywhere, and they leave
the device only if you copy or share them.

Since 0.5.38 GlideSend also keeps a diagnostic log in the app's own folder, to find the cause of
a problem afterwards: when Receive was turned on or off, devices joining and leaving, each
transfer request and how it ended, and connections that failed. It holds device names, network
addresses and file names, never what the files hold, PINs or keys, and keeps about 2 MB at most.
It is never sent anywhere by itself. You see it in Settings › Advanced › Log, or by holding
Settings › About; it leaves the device only when you share, save or copy it there, and Clear
empties it. When GlideSend closed because of a problem, the log notes it and the next start
offers to show it. On Android the same lines also go to the system log, which apps cannot read
without a developer connection.

## Android permissions

GlideSend uses the network and Wi-Fi permissions for discovery, transfers and Fast Mode.
Fast Mode may request Nearby devices access or the location permission on Android 12 and older.
Camera access is requested when you scan a QR code. On Android 10 and older, Storage
access is requested when you turn on Receive, to save received files in Downloads. Transfer notifications and a foreground
service keep you informed while the app runs in the background. GlideSend opens Android’s
file and media pickers so you can grant access to individual files or folders. Installing an
update you downloaded from Settings › Updates asks you, once, to allow GlideSend to
install apps; Android's own installer then asks before it installs.
