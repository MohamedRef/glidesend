#!/bin/zsh
# Compares parallel connection counts on real Wi-Fi between a Mac and an Android phone.
#
#   Mac -> phone: the Mac CLI sends to the GlideSend app on the phone (Quick Save on).
#   Phone -> Mac: the Android CLI, run over adb, sends to the Mac CLI.
#
# A first run per count (labelled "-check") counts the open connections; the summary leaves
# it out. Each round then runs every count once, in an order that rotates from round to
# round, so a slow minute of Wi-Fi does not land on one count only. Lines go to $OUT;
# summarize them with `python3 scripts/bench/connections_summary.py $OUT`.
#
# Needs: PHONE_IP, MAC_IP, ADB_PORT, MAC_CLI (path), PHONE_CLI (path on the phone),
# DATA (Mac folder with big1/ and big4/), PHONE_DATA (the same on the phone), RECV (an empty
# Mac folder). Optional: COUNTS (default "6 8 12"), ROUNDS (default 5), DIRECTION
# (m2p | p2m | both), OUT.
set -u
setopt null_glob
COUNTS=(${=COUNTS:-6 8 12})
ROUNDS=${ROUNDS:-5}
DIRECTION=${DIRECTION:-both}
OUT=${OUT:-connections-$(date +%H%M%S).txt}
MAC_PORT=53350
a() { "$HOME/Library/Android/sdk/platform-tools/adb" -P "$ADB_PORT" "$@"; }

# Only the test files are removed, never anything else in the phone's GlideSend folder.
clean_phone() { a shell 'cd /sdcard/Download/GlideSend 2>/dev/null && rm -f video_256M*.bin clip_*_64M*.bin'; }
clean_mac() { rm -f "$RECV"/video_256M*.bin "$RECV"/clip_*_64M*.bin; }
# Connections open to "$1" four seconds into a run.
count_conns() { sleep 4; netstat -an -p tcp | grep -E "$1" | grep -c ESTABLISHED; }
rotated() { local r=$1 n=${#COUNTS} i; for i in $(seq 0 $((n - 1))); do echo -n "${COUNTS[$(((i + r) % n + 1))]} "; done; }

m2p_run() { # count dataset [label]
  a shell input keyevent KEYCODE_WAKEUP
  a shell am start -n dev.glidesend.app/dev.dioxus.main.MainActivity >/dev/null 2>&1
  sleep 1
  local line
  line=$("$MAC_CLI" --port 53361 send --connections "$1" --peer-ip "$PHONE_IP" "$DATA/$2"/* 2>&1 | grep -E "COMPLETE|rror" | tail -1)
  echo "${3:-m2p} c$1 $2 $line" | tee -a "$OUT"
  clean_phone
  sleep 2
}

p2m_run() { # count dataset [label]
  local line
  line=$(a shell "HOME=/data/local/tmp XDG_CONFIG_HOME=/data/local/tmp/sscfg $PHONE_CLI --port 53362 send --connections $1 --peer-ip $MAC_IP --peer-port $MAC_PORT $PHONE_DATA/$2/*" 2>&1 | grep -E "COMPLETE|rror" | tail -1)
  echo "${3:-p2m} c$1 $2 $line" | tee -a "$OUT"
  clean_mac
  sleep 2
}

echo "# connections $(date) counts=${COUNTS[*]} rounds=$ROUNDS" | tee "$OUT"

if [[ $DIRECTION == m2p || $DIRECTION == both ]]; then
  clean_phone
  for c in "${COUNTS[@]}"; do
    n=$( { count_conns "${PHONE_IP//./\\.}\\.53317" & m2p_run "$c" big1 m2p-check >/dev/null; wait; } | tail -1)
    echo "m2p c$c open connections: $n" | tee -a "$OUT"
  done
  for ((r = 1; r <= ROUNDS; r++)); do
    for ds in big1 big4; do
      for c in $(rotated "$r"); do m2p_run "$c" "$ds"; done
    done
  done
fi

if [[ $DIRECTION == p2m || $DIRECTION == both ]]; then
  clean_mac
  "$MAC_CLI" --port "$MAC_PORT" receive -o "$RECV" >/dev/null 2>&1 &
  RECV_PID=$!
  sleep 2
  for c in "${COUNTS[@]}"; do
    n=$( { count_conns "${MAC_IP//./\\.}\\.$MAC_PORT" & p2m_run "$c" big1 p2m-check >/dev/null; wait; } | tail -1)
    echo "p2m c$c open connections: $n" | tee -a "$OUT"
  done
  for ((r = 1; r <= ROUNDS; r++)); do
    for ds in big1 big4; do
      for c in $(rotated "$r"); do p2m_run "$c" "$ds"; done
    done
  done
  kill $RECV_PID 2>/dev/null
  clean_mac
fi

echo "# done $(date)" | tee -a "$OUT"
