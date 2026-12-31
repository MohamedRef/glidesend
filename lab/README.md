# GlideSend Lab

One window for Quick Share, LocalSend, AirDrop and AirPlay on a computer, to find out what works on
real devices. It is not part of GlideSend, its workspace or its releases.

| | Send | Receive | Notes |
| --- | --- | --- | --- |
| Quick Share | yes | yes | Same Wi-Fi only. Sending to a phone goes through a QR code. |
| LocalSend | yes | yes | GlideSend's own engine. |
| AirDrop | Mac only | macOS does it itself | Through the system's AirDrop. |
| AirPlay | sound, to speakers that take unencrypted AirPlay 1 | no | AirPlay 2 devices are listed only. |

Every attempt is written to `Downloads/GlideSend Lab/lab-log.txt`.

`cargo run` opens the window; `src/cli.rs` lists the commands without one. The check of Quick Share's
messages against the protocol's own definitions needs `protoc` and those files:
`GLIDELAB_PROTOS=<folder> cargo test --lib -- --ignored`.

Quick Share is written from [NearDrop's protocol notes](https://github.com/grishka/NearDrop/blob/master/PROTOCOL.md)
(Unlicense).
