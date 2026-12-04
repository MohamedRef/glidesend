# Changelog

## 0.4.0 (2026-12-04)

Measured results are in [BENCHMARKS.md](BENCHMARKS.md).

### Faster
- **Read-ahead on the sender.** Files are read on a blocking thread in 1 MiB chunks with 4 chunks
  queued ahead, so disk reads overlap encryption and network writes. Android file descriptors use
  the same path with positional reads (`pread`), replacing 64 KiB reads that were re-chunked twice.
- **Write-behind on the receiver.** Network chunks are queued without copying and written by a
  blocking thread with vectored writes (`write_vectored`). This removes two memory copies per
  chunk (`BufWriter` and `tokio::fs::File`) and keeps the async runtime free of disk work.
- **Smarter parallel uploads.** Up to 6 uploads at once (was 2). A small file takes one slot and a
  file of 8 MiB or more takes three, so small files fill the link while at most two big files run
  together. 6 stays under official LocalSend's limit of 8 connections per device.
- **Parallel checksums.** With "verify integrity" on, files are hashed in parallel (one per CPU
  core) instead of one after another.
- Final name selection and rename now happen in one blocking step instead of several async ones.

### More reliable
- No more panics in the receive path: path resolution returns errors instead of `assert!`
  (release builds use `panic = "abort"`, so a panic would have closed the app).
- The server keeps running when `accept()` fails temporarily (too many open files, aborted
  connections). Before, one such error stopped receiving until restart.
- TLS clients must finish the handshake within 10 s, so idle sockets no longer pile up.
- The receiver refuses transfers that do not fit on disk (HTTP 507) before any byte is sent,
  and the sender shows "Receiver does not have enough free storage". Disk-full during a transfer
  still fails cleanly and the next transfer works.
- Windows reserved names (`CON`, `NUL`, `COM1`…) are renamed (`_CON`) instead of failing.

### More secure
- PIN brute-force protection: after 5 wrong PINs an IP gets HTTP 429 for 5 minutes (official
  LocalSend blocks after 3). Applies to receiving and to Web Share.
- Connection limits: 128 in total, 16 per IP (official LocalSend: 64 / 8).

### Easier to find devices
- **Network scan fallback.** Besides multicast, GlideSend now asks every address of the local
  /24 networks for `/api/localsend/v2/info` (64 at a time, HTTPS then HTTP). Devices behind
  hotspots or guest Wi-Fi that drop multicast now show up. It runs once at start, and the app has
  a "Scan network" button. Devices appear as soon as they answer.

### CLI
- Errors are printed as readable messages with exit code 1 (no more Rust debug dumps).
- After sending: `[COMPLETE] 51 file(s), 478.2 MB in 0.93 s (514.1 MB/s)`, timed from the
  first byte (the receiver's "accept?" wait is not counted).
- Per-file lines only for files of 8 MB or more, so sending thousands of files stays readable.

### Development
- `Cargo.lock` is committed.
- New tests: `crates/glidesend-core/tests/hardening.rs` (7 tests) and 2 more unit tests.
  All 23 tests pass; `clippy -D warnings` and `cargo fmt --check` are clean.
- Benchmark tools in `scripts/bench/` (data generator, harness, Wi-Fi link simulator).

## 0.3.0

mTLS client certificate, certificate pinning, HTTP/1.1 only, upload size checks, session
expiry, Web Share PIN fix, positional reads for Android file descriptors, persistent identity,
folder structure. (Fixes from the review plan.)
