#!/usr/bin/env bash
set -euo pipefail
W=/tmp/ss_interop; rm -rf "$W"; mkdir -p "$W"/{ss_in,ls_in,cfg_recv,cfg_send}

# 1) Build upstream LocalSend CLI v1.19.0
git clone --depth 1 --branch v1.19.0 https://github.com/localsend/localsend.git "$W/localsend"
# rust-toolchain.toml pins a version; if rustup cannot download it, prefix with RUSTUP_TOOLCHAIN=stable
(cd "$W/localsend" && cargo build -p localsend-cli)
LS="$W/localsend/target/debug/localsend-cli"

# 2) Build GlideSend CLI (run from the GlideSend repo root)
cargo build -p glidesend-cli
SS="$PWD/target/debug/glidesend-cli"

head -c 5000000 /dev/urandom > "$W/sample.bin"

# A) upstream LocalSend -> GlideSend
"$SS" --port 53317 receive --output-dir "$W/ss_in" > "$W/ss_recv.log" 2>&1 &
SS_PID=$!; sleep 2
XDG_CONFIG_HOME="$W/cfg_send" "$LS" --port 53318 --alias Upstream send --to 127.0.0.1 "$W/sample.bin"
cmp "$W/sample.bin" "$W/ss_in/sample.bin" && echo "A) upstream -> GlideSend: OK"
kill $SS_PID; sleep 1

# B) GlideSend -> upstream LocalSend (needs the P0-2 mTLS fix)
( sleep 7; printf 'y'; sleep 30 ) | XDG_CONFIG_HOME="$W/cfg_recv" TERM=xterm-256color \
  script -q -f -c "$LS --port 53317 --alias UpstreamRecv --destination $W/ls_in" "$W/tui.log" > /dev/null 2>&1 &
sleep 3
"$SS" --port 53319 send --peer-ip 127.0.0.1 --peer-port 53317 "$W/sample.bin"
sleep 1
cmp "$W/sample.bin" "$W/ls_in/sample.bin" && echo "B) GlideSend -> upstream: OK"
pkill -f localsend-cli || true
