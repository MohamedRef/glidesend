# Privacy

GlideSend exchanges files and text with devices you choose. It needs no account, and the app
includes no advertising or analytics SDKs.

## Network and storage

Device discovery announces your device’s display name, type and certificate fingerprint to
peers on the local network. Receive is off until you turn it on: until then nothing can send to
your device. Transfers go directly between devices or between a device and a
browser when link sharing is enabled. Android Fast Mode can create a direct Wi-Fi link and show
the credentials in a QR code for the device you want to connect.

GlideSend makes no connection to any server of its own or of anyone else on its own: no
automatic update checks, no crash reports, no usage counts. Every connection it makes is to a
device on your local network (or to one you type in), and transfers to devices that run
GlideSend are encrypted with each device's own certificate.

The one exception is the one you ask for: **Settings › Other › Updates › Check now** asks
GitHub (api.github.com) for the latest release of GlideSend, and **Update** downloads its file
from GitHub. GitHub sees your network address and the app's version, as any website would;
nothing else is sent. The download is used only when its SHA-256 matches the one GitHub
publishes for it, and the new version must be signed like the one you have.

Settings, trusted devices and chat history are stored on your device, in a folder only your
user account can read. On Android they are left out of cloud backups and device-to-device
copies, so the device's private key never leaves it. Received files are saved to the folder you
choose; on macOS and Windows they are marked as coming from another computer, so the system
checks them before they open. Removing a chat removes its history from GlideSend. Files already
saved to the destination remain there.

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
Camera access is requested when you scan a QR code. Transfer notifications and a foreground
service keep you informed while the app runs in the background. GlideSend opens Android’s
file and media pickers so you can grant access to individual files or folders. Installing an
update you downloaded from Settings › Other › Updates asks you, once, to allow GlideSend to
install apps; Android's own installer then asks before it installs.
