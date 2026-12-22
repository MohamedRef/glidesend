#!/usr/bin/env bash
# Checks that GlideSend and the official LocalSend CLI understand each other, both ways, on this
# machine: files (one empty, one with a non-Latin name, one of several MB) and a text message.
#
#   scripts/interop_test.sh [path/to/localsend-cli path/to/glidesend-cli]
#
# Without paths, both are built first (run it from the GlideSend repo root): LocalSend's CLI from
# its source at LOCALSEND_REF (crate localsend-cli; its rust-toolchain.toml picks its Rust, and
# RUSTUP_TOOLCHAIN=stable works too), GlideSend's from this checkout. CI runs it on every change
# (job localsend-interop). Linux; on macOS adapt `script -qfec cmd /dev/null` to BSD
# `script -q /dev/null cmd`. GlideSend
# listens on 53317 (LocalSend's standard port, which its `send --to <ip>` dials), LocalSend on
# 53318. LocalSend takes GlideSend's files without asking because GlideSend's certificate is
# paired with it beforehand, as a user would pair it once.
set -euo pipefail

if [ $# -eq 0 ]; then
  ref="${LOCALSEND_REF:-v1.19.1}"
  src="${TMPDIR:-/tmp}/localsend-$ref"
  [ -d "$src" ] || git clone --depth 1 --branch "$ref" https://github.com/localsend/localsend.git "$src"
  (cd "$src" && cargo build --release --package localsend-cli)
  cargo build --package glidesend-cli
  set -- "$src/target/release/localsend-cli" target/debug/glidesend-cli
fi
localsend="$(realpath "${1:?Usage: interop_test.sh [localsend-cli glidesend-cli]}")"
glidesend="$(realpath "${2:?Usage: interop_test.sh [localsend-cli glidesend-cli]}")"
work="$(mktemp -d)"
pids=()
cleanup() {
  exec 3>&- 2>/dev/null || true
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
  rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$work/files" "$work/gs-home" "$work/ls-home" "$work/gs-in" "$work/ls-in"
head -c 6000000 /dev/urandom > "$work/files/big.bin"
printf 'مرحبا ✓ hello\n' > "$work/files/تقرير ✓ report.txt"
: > "$work/files/empty.txt"

# Each send; one that hangs fails after 2 minutes.
gs_send() { env HOME="$work/gs-home" XDG_CONFIG_HOME="$work/gs-home" timeout 120 "$glidesend" send "$@"; }
ls_send() {
  env HOME="$work/ls-home" XDG_CONFIG_HOME="$work/ls-home" LOCALSEND_ALIAS="LocalSend CLI" \
    LOCALSEND_PORT=53318 LOCALSEND_DESTINATION="$work/ls-in" timeout 120 "$localsend" send "$@"
}

# The device's /info answer once it is up.
info() {
  local port="$1"
  for _ in $(seq 1 120); do
    if curl -skf --max-time 2 "https://127.0.0.1:$port/api/localsend/v2/info" 2>/dev/null; then
      return 0
    fi
    sleep 0.5
  done
  echo "Nothing answered on port $port" >&2
  return 1
}

# Waits until something listens on the port (LocalSend's server asks every client for a
# certificate, so curl gets no answer from it).
listening() {
  local port="$1"
  for _ in $(seq 1 120); do
    if (exec 9<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
      return 0
    fi
    sleep 0.5
  done
  echo "Nothing listens on port $port" >&2
  return 1
}

# Each file in files/ arrived whole in $1.
same_files() {
  local dir="$1" name
  for f in "$work"/files/*; do
    name="$(basename "$f")"
    if ! cmp -s "$f" "$dir/$name"; then
      echo "FAIL: $name did not arrive whole in $dir" >&2
      ls -la "$dir" >&2
      return 1
    fi
  done
}

echo "== LocalSend -> GlideSend"
env HOME="$work/gs-home" XDG_CONFIG_HOME="$work/gs-home" "$glidesend" receive -o "$work/gs-in" > "$work/gs.log" 2>&1 &
pids+=($!)
glidesend_info="$(info 53317)" || exit 1
echo "GlideSend answers: $glidesend_info"
glidesend_fp="$(printf '%s' "$glidesend_info" | python3 -c 'import json, sys; print(json.load(sys.stdin)["fingerprint"])')"

(cd "$work/files" && ls_send --to 127.0.0.1 big.bin empty.txt "تقرير ✓ report.txt") \
  > "$work/ls-send.log" 2>&1 || { cat "$work/ls-send.log" "$work/gs.log"; exit 1; }
same_files "$work/gs-in" || { cat "$work/ls-send.log" "$work/gs.log"; exit 1; }
echo "PASS: 3 files from LocalSend arrived whole"

ls_send --to 127.0.0.1 --text "Hello from LocalSend ✓" > "$work/ls-text.log" 2>&1 \
  || { cat "$work/ls-text.log" "$work/gs.log"; exit 1; }
for _ in $(seq 1 20); do grep -q "Hello from LocalSend ✓" "$work/gs.log" && break; sleep 0.5; done
grep -q "Hello from LocalSend ✓" "$work/gs.log" || { echo "FAIL: no text message from LocalSend"; cat "$work/gs.log"; exit 1; }
echo "PASS: a text message from LocalSend arrived"
kill "${pids[0]}"; wait "${pids[0]}" 2>/dev/null || true

echo "== GlideSend -> LocalSend"
mkdir -p "$work/ls-home/localsend-cli"
cat > "$work/ls-home/localsend-cli/paired-v2.json" <<EOF
{"version": 1, "devices": {"$glidesend_fp": {"alias": "GlideSend", "channels": []}}}
EOF
# Its interactive mode, the one that receives, wants a terminal: `script` gives it one, and a
# pipe held open here keeps it from reading the end of its input.
mkfifo "$work/keys"
env HOME="$work/ls-home" XDG_CONFIG_HOME="$work/ls-home" LOCALSEND_ALIAS="LocalSend CLI" \
  LOCALSEND_PORT=53318 LOCALSEND_DESTINATION="$work/ls-in" \
  script -qfec "$localsend" /dev/null < "$work/keys" > "$work/ls.log" 2>&1 &
pids+=($!)
exec 3> "$work/keys"
listening 53318
echo "LocalSend listens on 53318"
(cd "$work/files" && gs_send --peer-ip 127.0.0.1 --peer-port 53318 big.bin empty.txt "تقرير ✓ report.txt") \
  > "$work/gs-send.log" 2>&1 || { cat "$work/gs-send.log" "$work/ls.log"; exit 1; }
same_files "$work/ls-in" || { cat "$work/gs-send.log" "$work/ls.log"; exit 1; }
grep -q "GlideSend" "$work/ls.log" || { echo "FAIL: LocalSend did not log the sender"; cat "$work/ls.log"; exit 1; }
echo "PASS: 3 files from GlideSend arrived whole, taken by LocalSend as from a paired device"
echo "LocalSend interop: all passed"
