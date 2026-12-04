# Benchmarks: GlideSend 0.4 vs GlideSend 0.3 vs official LocalSend

Measured on 2026-12-04. "LocalSend" is the official `localsend-cli` 1.19.0 built in release mode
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
