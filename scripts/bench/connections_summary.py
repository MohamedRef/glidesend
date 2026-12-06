#!/usr/bin/env python3
"""Medians of a connections_wifi.sh log: one row per direction, data set and connection count."""
import re
import statistics
import sys
from collections import defaultdict

RUN = re.compile(r"^(m2p|p2m) c(\d+) (\S+) \[COMPLETE\].*\(([\d.]+) MB/s\)")
runs = defaultdict(list)
failed = defaultdict(int)
with open(sys.argv[1], encoding="utf-8") as log:
    for line in log:
        if "open connections" in line:
            print(line.strip())
        elif m := RUN.match(line):
            runs[(m[1], m[3], int(m[2]))].append(float(m[4]))
        elif re.match(r"^(m2p|p2m) c\d+ ", line):
            parts = line.split()
            failed[(parts[0], parts[2], int(parts[1][1:]))] += 1

print(f"{'direction':9} {'data':5} {'conns':>5} {'median MB/s':>11} {'min':>6} {'max':>6} {'runs':>4} {'failed':>6}")
for key in sorted(set(runs) | set(failed)):
    speeds = runs.get(key, [])
    med = f"{statistics.median(speeds):.1f}" if speeds else "-"
    lo = f"{min(speeds):.1f}" if speeds else "-"
    hi = f"{max(speeds):.1f}" if speeds else "-"
    print(f"{key[0]:9} {key[1]:5} {key[2]:5d} {med:>11} {lo:>6} {hi:>6} {len(speeds):4d} {failed.get(key, 0):6d}")
