# Privacy

GlideSend exchanges files and text with devices you choose. It needs no account, and the app
includes no advertising or analytics SDKs.

## Network and storage

Device discovery announces your device’s display name, type and certificate fingerprint to
peers on the local network. Transfers go directly between devices or between a device and a
browser when link sharing is enabled. Android Fast Mode can create a direct Wi-Fi link and show
the credentials in a QR code for the device you want to connect.

Settings, trusted devices and chat history are stored on your device. Received files are saved
to the folder you choose. Removing a chat removes its history from GlideSend. Files already
saved to the destination remain there.

The 0.5.30 test builds keep a battery log, a file in the app's own folder that records how long
the app was on and off screen and how much work it did in the background. It is never sent
anywhere. You see it in Settings › Other › Battery log, and it leaves the device only if you
copy it. It will be removed before the first public release.

## Android permissions

GlideSend uses the network and Wi-Fi permissions for discovery, transfers and Fast Mode.
Fast Mode may request Nearby devices access or the location permission on Android 12 and older.
Camera access is requested when you scan a QR code. Transfer notifications and a foreground
service keep you informed while the app runs in the background. GlideSend opens Android’s
file and media pickers so you can grant access to individual files or folders.
