# Transfer benchmarks

The synthetic benchmarks compare GlideSend 0.4 and 0.3 with LocalSend on 2026-12-04.
"LocalSend" is the official `localsend-cli` 1.19.0 built in release mode
from the upstream repository (it uses the same Rust core as the app). Every transfer is HTTPS with
mutual TLS, exactly as between real devices.

**Machine:** Linux, 2 vCPU, 8 GB RAM. Files are read from and written to a RAM disk, so the
numbers measure the software, not the disk.

**Metrics**
- *Transfer time*: from the first byte appearing in the receiver's folder until every byte is
  there. Discovery, the TLS handshake and the "accept?" prompt are not included.
- *CPU*: sender + receiver CPU seconds for the whole transfer (lower = less battery on phones).
- Values are medians (3 runs on localhost, 2 runs on the Wi-Fi simulation).

## 1. Localhost: how fast is the software itself?

Sender and receiver share the same 2 CPU cores, so this shows CPU efficiency.

| Data | LocalSend → LocalSend | GlideSend 0.3 → 0.3 | **GlideSend 0.4 → 0.4** |
|---|---|---|---|
| 1 file, 1 GiB | 615 MB/s, CPU 2.70 s | 818 MB/s, CPU 2.10 s | **1077 MB/s, CPU 1.70 s** |
| 2000 files × 32 KiB | 44 MB/s (1.48 s) | 106 MB/s (0.62 s) | **186 MB/s (0.35 s)** |

Mixed pairs (GlideSend 0.4 with official LocalSend on the other side):

| Data | GlideSend 0.4 → LocalSend | LocalSend → GlideSend 0.4 |
|---|---|---|
| 1 file, 1 GiB | 663 MB/s | 972 MB/s |
| 2000 files × 32 KiB | 142 MB/s | 53 MB/s |

## 2. Simulated Wi-Fi: 6 ms round trip, 40 MB/s

Sender and receiver sit in separate network namespaces and can only reach each other through
`scripts/bench/wifi_proxy.py`, which adds 3 ms each way and caps each direction at 40 MB/s
(a good real-world Wi-Fi 5/6 link between a phone and a laptop).

| Data | LocalSend → LocalSend | GlideSend 0.3 → 0.3 | **GlideSend 0.4 → 0.4** | GlideSend 0.4 → LocalSend |
|---|---|---|---|---|
| 2000 files × 32 KiB | 18.33 s | 9.50 s | **3.21 s** | 3.34 s |
| 50 photos × 4 MiB | 5.71 s | 5.25 s | **5.25 s** | 5.26 s |
| 1 file, 256 MiB | 6.72 s | 6.72 s | **6.72 s** | 6.72 s |

## 3. Real Wi-Fi: MacBook ↔ Galaxy S24 Ultra (parts over several connections)

Measured on 2026-12-04 on a home Wi-Fi network, both devices on the same router. Mac → phone
sends from the Mac CLI to the phone app; phone → Mac sends from the CLI running on the phone to
the Mac CLI. "Whole files" is GlideSend 0.4 without parts (one connection per file); "parts"
sends files of 16 MiB or more as byte ranges over 6 connections (counted during the runs: 1
connection vs 6). 256 MB per run, runs of the two variants interleaved, medians of 5–6 runs.

| Direction, data | Whole files | **Parts** | Change |
|---|---|---|---|
| Mac → phone, 1 file × 256 MB | 14.4 MB/s | **22.4 MB/s** | +56% |
| Mac → phone, 4 files × 64 MB | 16.6 MB/s | **22.2 MB/s** | +34% |
| Phone → Mac, 1 file × 256 MB | 13.7 MB/s | **18.1 MB/s** | +32% |
| Phone → Mac, 4 files × 64 MB | 14.6 MB/s | 15.4 MB/s | within the spread |

Wi-Fi speed varies from run to run (single runs ranged from 10 to 27 MB/s), so only the
medians are compared. Two of the eleven Mac → phone runs with parts failed when a connection
to the phone dropped; parts are retried since then (see CHANGELOG).

### Tried and not adopted: AES-128-GCM before AES-256-GCM

Measured on 2026-12-04 on the MacBook (Apple silicon), 1 GiB over loopback, three runs each,
interleaved. With rustls' TLS 1.3 the sender's cipher order decides, so only the sender changed.

| Sender prefers | Time per GiB | Sender CPU | Receiver CPU |
|---|---|---|---|
| AES-256-GCM (rustls default, kept) | 0.74–1.01 s | 0.88–0.94 s | 1.02–1.30 s |
| AES-128-GCM | 0.72–1.47 s | 0.87–0.90 s | 1.08–1.12 s |

No difference beyond the run-to-run spread: both CPUs have AES instructions, and encryption is a
small share of the work. At ~1 GB/s the software is about 50 times faster than the Wi-Fi link
above, so speed on real networks is set by the link, not by the cipher.

### Tried and not adopted: more than 6 connections

Measured on 2026-12-04 between the MacBook and the Galaxy S24 Ultra on the same Wi-Fi with
`scripts/bench/connections_wifi.sh`: 268 MB as one file (1 × 256 MiB) or four (4 × 64 MiB),
5 rounds, each running every count in an order that rotates from round to round. Medians, MB/s (range):

| Connections | Phone → Mac, 1 file | Phone → Mac, 4 files | Mac → phone, 1 file | Mac → phone, 4 files |
|---|---|---|---|---|
| 6 (default, kept) | 19.1 (18.7–19.5) | 19.3 (18.9–19.4) | 24.6 (14.1–26.6) | 23.1 (20.3–27.4) |
| 8 | 19.1 (18.8–19.4) | 19.5 (19.1–19.5) | 26.0 (21.1–26.8) | 22.8 (17.0–26.0) |
| 12 | 19.3 (18.5–19.5) | 19.3 (18.3–19.5) | 22.9 (17.9–27.0) | 26.2 (22.8–27.4) |

Phone → Mac is flat at the link's limit. Mac → phone moves around by several MB/s from run to
run at every count, and no count wins in both columns. More connections add nothing that
the spread can show, so the default stays 6, which also stays under official LocalSend's limit
of 8 connections per device.

## 4. Fast Mode: MacBook ↔ Android tablet, without the router

Measured on 2026-12-04 with a Samsung SM-X730 tablet (Android 17). The tablet opens its own
5 GHz network (Fast Mode, `FAST_MODE.md`) and the Mac joins it; the same runs on the home
router are the baseline. One 256 MiB file per run, 6 connections, the two directions
interleaved, medians of 5 runs in MB/s (range). Mac → tablet sends from the Mac CLI to the
tablet app; tablet → Mac from the CLI on the tablet to the Mac CLI.

| Network | Mac → tablet | Tablet → Mac |
|---|---|---|
| Home router, Fast Mode off | 32.7 (30.1–33.0) | 23.2 (21.1–25.2) |
| **Fast Mode, on the home Wi-Fi's channel** (36, 80 MHz, 802.11ax) | **78.0 (76.5–81.0)** | **81.9 (75.6–90.9)** |
| Fast Mode, on another channel (48) | 71.8 (68.6–72.6) | 51.3 (49.4–53.0) |
| Home router while Fast Mode is on, same channel | 31.4 (20.2–33.5) | 15.5 (10.4–25.4) |
| Home router while Fast Mode is on, another channel | 5.1 (3.8–5.7) | 10.0 (5.5–12.3) |

Fast Mode on the home Wi-Fi's channel is 2.4× (Mac → tablet) and 3.5× (tablet → Mac) the router.
On another channel the tablet's one radio switches between two channels, which costs both
links; that is why the app now asks Android for the home Wi-Fi's channel first.

## 5. After 1.4.0: links that break, and small files twice at a time

Measured on 2026-12-25 on Linux, 4 vCPU, release builds of the CLI on both sides, over loopback
through a proxy like `scripts/bench/wifi_proxy.py` (3 ms each way, 40 MB/s unless noted). For the
broken links the proxy closed every connection at a fixed interval; "unnoticed" means that the
receiver's side stayed open, as when a phone's Wi-Fi goes away. One run each for the broken
links; small files are the median of 2 runs before and 8 after. Nothing here was measured on a phone or on real Wi-Fi.

| Data | 1.4.0 | After |
|---|---|---|
| 2000 files × 32 KiB | 3.05 s | **1.68 s** |
| 50 photos × 4 MiB | 5.26 s | 5.26 s |
| 50 photos × 4 MiB, breaks every 1.5 s | the send ended at the first break | **11.2 s**, complete |
| 50 photos × 4 MiB, breaks every 1.5 s, unnoticed | not measured | 10.1 s, complete |
| 64 MiB file, 10 MB/s, breaks every 3 s | the send ended after 17 s | **13.4 s**, complete |
| 64 MiB file, 20 MB/s, breaks every 1.5 s, unnoticed | the send ended after 7.8 s (HTTP 409) | **7.3 s**, complete |

The app started some of these ended sends again by itself; the CLI does not. Small files (under
1 MiB) now go 12 at a time to a GlideSend receiver instead of 6. Sends to LocalSend are unchanged.

## What the numbers mean

- **Many small files** (documents, code, chat exports, screenshots): GlideSend 0.4 is
  **5.7× faster than LocalSend** on the Wi-Fi link and 3× faster than GlideSend 0.3. LocalSend
  uploads one file at a time, so every file waits a full network round trip. GlideSend uploads
  up to 6 at once (a small file takes one slot, a large file takes three).
- **Photos**: 8% faster. GlideSend fills the link (40 MB/s); LocalSend reaches 37 MB/s.
- **One big video**: the same time for everyone, because the Wi-Fi link is the limit. No app can
  beat the link. GlideSend uses about 35% less CPU for it (0.81 s vs 1.24 s), which matters for
  phone battery and for slow phones whose CPU is the real limit.
- **When the CPU is the limit** (fast networks, slow devices), GlideSend 0.4 moves a big file
  **1.75× faster than LocalSend** and 32% faster than 0.3.
- The GlideSend receiver also speeds up LocalSend senders: a 1 GiB file from LocalSend arrives at
  972 MB/s instead of 615 MB/s.
- The official CLI waits ~2.6 s for discovery before it starts sending even when given an IP;
  that is a CLI behaviour, so it is excluded from the transfer times above.

## Reproduce

```bash
python3 scripts/bench/make_data.py            # ~1.5 GB of random test files in /dev/shm
cargo build --release -p glidesend-cli
# official CLI: git clone --branch v1.19.0 https://github.com/localsend/localsend && cargo build --release -p localsend-cli
python3 scripts/bench/bench.py target/release/glidesend-cli /path/to/localsend-cli local big,small ss-ss,ls-ls,ss-ls,ls-ss 3
sudo scripts/bench/setup_wifi_sim.sh 3 40
sudo NETNS=R TARGET_IP=10.0.0.2 python3 scripts/bench/bench.py target/release/glidesend-cli /path/to/localsend-cli wifi small,photos,mid ss-ss,ls-ls,ss-ls,ls-ss 2
```
