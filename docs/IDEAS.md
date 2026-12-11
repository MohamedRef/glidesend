# Ideas for later

Ideas that were looked at and kept for later, not planned for a version yet.

## Sending over a USB cable (Android Open Accessory)

**What for:** sending with only a cable between the devices: no Wi-Fi, no tethering, and the
computer does not take the phone's mobile data.

**Why the "File transfer" choice alone is not enough:** that USB mode is MTP. The computer sees
the phone's storage like a USB stick, not a device on a network, so the two apps cannot talk
through it.

### The way: Android Open Accessory (AOA)

This is what wired Android Auto uses.

1. The computer sends the AOA control requests over the cable (51, 52 and 53).
2. Android asks once: "Open GlideSend for this USB accessory?"
3. The two apps then have a bulk USB pipe between them.
4. The existing protocol is tunnelled through that pipe. On the computer, the phone shows up as a
   peer at a local port.

So chats, Accept and resume all work unchanged, and the device can carry a "USB" mark. It works
whichever USB mode the user picked (charging or file transfer).

**Where it works:**
- **Mac with Android, and Linux with Android:** yes. The computer side uses user-space USB, with
  the `nusb` crate (a new dependency, which needs the user's OK).
- **Phone with phone:** yes, with a USB-C OTG cable. One phone is the host through Android's
  UsbManager control transfers.
- **Windows:** unsure. The accessory-mode device probably needs a WinUSB driver bound, so we must
  check whether it can work without the user installing anything.

**Speed:** about USB 2.0 bulk speed on most phones, roughly 30–40 MB/s; still to be measured on a
real phone. The gain is working without Wi-Fi, not beating a good Wi-Fi.

**Work:**
- **Computer (Rust):** the AOA handshake, the pipe and a local tunnel.
- **Android:** a thin Kotlin shim for the `UsbAccessory` intent filter and its file descriptor.
- **App:** marking the peer as a USB peer, and preferring the cable when a device is also on Wi-Fi.

**First step:** a prototype between a Mac and an S24, to see Android's prompt and measure the
speed, before deciding.

### Kept as fallbacks

- **USB tethering:** probably works already, because the tether interface (`rndis0`) counts as a
  local network.
  - Windows and Linux support it natively.
  - macOS has no RNDIS support, so it depends on whether the phone uses NCM.
  - The computer may route its internet through the phone.
- **A mailbox over MTP:** the computer copies files into a folder on the phone, and the app
  watches it. It works on Windows with no driver, but it is slow, files show up late, and there is
  no real chat or Accept.
- **Mac with Mac over Thunderbolt Bridge:** multicast may find the other Mac, but the subnet scan
  skips link-local addresses (169.254.x.x). That would need a small change.
