#!/usr/bin/env bash
# Builds a "sender -> Wi-Fi link -> receiver" setup with Linux network namespaces (needs root).
#   root namespace (sender, 10.0.0.1) --veth-- P (proxy, 10.0.0.2 / 10.0.1.1) --veth-- R (receiver, 10.0.1.2)
# The sender can only reach the receiver through wifi_proxy.py, which adds a one-way delay and a
# bandwidth cap. Multicast is off on the links, so discovery has to go through the proxy too.
# Usage: sudo ./setup_wifi_sim.sh [one_way_ms=3] [MB_per_s=40]
# Then:  NETNS=R TARGET_IP=10.0.0.2 python3 bench.py <glidesend-cli> <localsend-cli> wifi small,photos,mid
set -euo pipefail
DELAY="${1:-3}"; RATE="${2:-40}"
HERE="$(cd "$(dirname "$0")" && pwd)"
ip netns del P 2>/dev/null || true; ip netns del R 2>/dev/null || true; ip link del v0 2>/dev/null || true
ip netns add P; ip netns add R
ip link add v0 type veth peer name v1; ip link set v1 netns P
ip link add w0 type veth peer name w1; ip link set w0 netns P; ip link set w1 netns R
ip addr add 10.0.0.1/24 dev v0; ip link set v0 up; ip link set v0 multicast off
ip netns exec P sh -c 'ip addr add 10.0.0.2/24 dev v1; ip link set v1 up; ip link set v1 multicast off;
  ip addr add 10.0.1.1/24 dev w0; ip link set w0 up; ip link set w0 multicast off; ip link set lo up'
ip netns exec R sh -c 'ip addr add 10.0.1.2/24 dev w1; ip link set w1 up; ip link set w1 multicast off; ip link set lo up'
pkill -f wifi_proxy.py 2>/dev/null || true
ip netns exec P nohup python3 "$HERE/wifi_proxy.py" 10.0.0.2 53317 10.0.1.2 53317 "$DELAY" "$RATE" >/tmp/wifi_proxy.log 2>&1 &
echo "Wi-Fi simulation ready: one-way delay ${DELAY} ms, ${RATE} MB/s per direction. Target IP: 10.0.0.2"
