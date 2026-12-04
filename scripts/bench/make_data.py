#!/usr/bin/env python3
"""Creates the benchmark data set in $BENCH_DIR/src (default /dev/shm/glidesend-bench/src):
big.bin 1 GiB, mid.bin 256 MiB, photos/ 50 x 4 MiB, small/ 2000 x 32 KiB (all random bytes)."""
import os
base = os.path.join(os.environ.get("BENCH_DIR", "/dev/shm/glidesend-bench"), "src")
os.makedirs(os.path.join(base, "small"), exist_ok=True)
os.makedirs(os.path.join(base, "photos"), exist_ok=True)

def write_random(path, size, block=1 << 20):
    with open(path, "wb") as f:
        left = size
        while left:
            n = min(block, left)
            f.write(os.urandom(n))
            left -= n

write_random(os.path.join(base, "big.bin"), 1 << 30)
write_random(os.path.join(base, "mid.bin"), 256 << 20)
for i in range(50):
    write_random(os.path.join(base, "photos", f"IMG_{i:04d}.jpg"), 4 << 20)
for i in range(2000):
    write_random(os.path.join(base, "small", f"f{i:04d}.bin"), 32768)
print("data ready in", base)
