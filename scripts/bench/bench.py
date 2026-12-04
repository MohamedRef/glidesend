#!/usr/bin/env python3
"""Throughput benchmark: GlideSend vs upstream LocalSend CLI on localhost (HTTPS).

Usage: bench.py <ss_bin> <ls_bin> <label> [scenarios] [pairs] [repeats]
  scenarios: comma list of big,small,mid,photos,tiny (default big,small)
  Test data: run make_data.py first. Env: BENCH_DIR (data + receive folders, default
  /dev/shm/glidesend-bench), WORK_DIR (configs + results), NETNS + TARGET_IP (Wi-Fi simulation,
  see setup_wifi_sim.sh).
  pairs: comma list of ls-ls,ss-ss,ls-ss,ss-ls (sender-receiver; default all)

Transfer time = first file appears in the receiver's folder -> all bytes present
(polled every 5 ms), so discovery/handshake/accept prompts are excluded.
End-to-end time = sender process wall time. CPU = sender + receiver CPU seconds.
"""
import os, sys, time, shutil, subprocess, signal, json, resource

SS, LS, LABEL = sys.argv[1], sys.argv[2], sys.argv[3]
SCEN = (sys.argv[4] if len(sys.argv) > 4 else "big,small").split(",")
PAIRS = (sys.argv[5] if len(sys.argv) > 5 else "ls-ls,ss-ss,ls-ss,ss-ls").split(",")
REPEATS = int(sys.argv[6]) if len(sys.argv) > 6 else 3
B = os.environ.get("BENCH_DIR", "/dev/shm/glidesend-bench")
NETNS = os.environ.get("NETNS")
TARGET = os.environ.get("TARGET_IP", "127.0.0.1")
NS = ["ip", "netns", "exec", NETNS] if NETNS else []
W = os.path.join(os.environ.get("WORK_DIR", "/tmp/glidesend-bench-work"), LABEL)
SRC = {
    "big": ([f"{B}/src/big.bin"], 1, 1 << 30),
    "small": ([f"{B}/src/small"], 2000, 2000 * 32768),
    "tiny": ([f"{B}/src/tiny.txt"], 1, 5),
    "mid": ([f"{B}/src/mid.bin"], 1, 256 << 20),
    "photos": ([f"{B}/src/photos"], 50, 50 * (4 << 20)),
}
os.makedirs(W, exist_ok=True)
with open(f"{B}/src/tiny.txt", "w") as f:
    f.write("hello")
TICK = os.sysconf("SC_CLK_TCK")


def proc_cpu(pid):
    try:
        total = 0.0
        pids = [pid] + child_pids(pid)
        for p in pids:
            with open(f"/proc/{p}/stat") as f:
                parts = f.read().rsplit(")", 1)[1].split()
            total += (int(parts[11]) + int(parts[12])) / TICK
        return total
    except FileNotFoundError:
        return 0.0


def child_pids(pid):
    out = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True).stdout.split()
    res = []
    for c in out:
        res.append(int(c))
        res += child_pids(int(c))
    return res


def scan(out):
    n, total, temp = 0, 0, 0
    for root, _, files in os.walk(out):
        for fn in files:
            if fn.endswith(".part") or fn.startswith("."):
                temp += 1
                continue
            try:
                total += os.path.getsize(os.path.join(root, fn))
                n += 1
            except FileNotFoundError:
                pass
    return n, total, temp


def clear(out):
    if os.path.isdir(out):
        for e in os.listdir(out):
            p = os.path.join(out, e)
            shutil.rmtree(p) if os.path.isdir(p) else os.remove(p)
    else:
        os.makedirs(out)


class Receiver:
    def __init__(self, kind):
        self.kind = kind
        self.out = f"{B}/out_{LABEL}_{kind}"
        clear(self.out)
        env = dict(os.environ)
        if kind == "ss":
            env["XDG_CONFIG_HOME"] = f"{W}/cfg_ss_recv"
            self.p = subprocess.Popen(
                NS + [SS, "--port", "53317", "receive", "-o", self.out],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env,
                preexec_fn=os.setsid)
            self.pid = self.p.pid
        else:
            env["XDG_CONFIG_HOME"] = f"{W}/cfg_ls_recv"
            env["TERM"] = "xterm-256color"
            fifo = f"{W}/ls_fifo"
            if os.path.exists(fifo):
                os.remove(fifo)
            os.mkfifo(fifo)
            cmd = f"{LS} --port 53317 --alias LSRecv --destination {self.out}"
            pre = " ".join(NS)
            self.p = subprocess.Popen(
                f"{pre} script -q -f -c '{cmd}' /dev/null < {fifo}", shell=True,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env,
                preexec_fn=os.setsid)
            self.fifo = open(fifo, "w")
            self.pid = None
        time.sleep(3)
        if kind == "ls":
            out = subprocess.run(["pgrep", "-f", f"alias LSRecv --destination {self.out}"],
                                 capture_output=True, text=True).stdout.split()
            cands = [int(x) for x in out]
            # the real binary is the one whose cmdline starts with the binary path
            for c in cands:
                if not os.path.exists(f"/proc/{c}/cmdline"):
                    continue
                with open(f"/proc/{c}/cmdline", "rb") as f:
                    if f.read().split(b"\0")[0].endswith(b"localsend-cli"):
                        self.pid = c

    def key(self, ch):
        self.fifo.write(ch)
        self.fifo.flush()

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
        except ProcessLookupError:
            pass
        if self.kind == "ls":
            self.fifo.close()
        time.sleep(1)
        shutil.rmtree(self.out, ignore_errors=True)


def sender_cmd(kind, paths):
    env = dict(os.environ)
    if kind == "ss":
        env["XDG_CONFIG_HOME"] = f"{W}/cfg_ss_send"
        return [SS, "--port", "53319", "send", "--peer-ip", TARGET,
                "--peer-port", "53317", *paths], env
    env["XDG_CONFIG_HOME"] = f"{W}/cfg_ls_send"
    return [LS, "--port", "53318", "--alias", "LSSend", "send", "--to", TARGET, *paths], env


def run_once(recv, skind, scen, press=None):
    paths, n_exp, bytes_exp = SRC[scen]
    clear(recv.out)
    cmd, env = sender_cmd(skind, paths)
    cpu_r0 = proc_cpu(recv.pid)
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    first, done, pressed, exit_seen, waited = None, None, False, None, None
    while True:
        now = time.perf_counter()
        if press and not pressed and now - t0 > 4:
            recv.key(press)
            pressed = True
        n, total, temp = scan(recv.out)
        if first is None and (n or temp):
            first = now
        if n >= n_exp and total >= bytes_exp and temp == 0:
            done = now
            break
        if waited is None:
            r = os.wait4(p.pid, os.WNOHANG)
            if r[0] != 0:
                waited = r
                exit_seen = now
        elif now - exit_seen > 2:
            # sender exited; the receiver had 2 s to finish renames
            break
        if now - t0 > 300:
            break
        time.sleep(0.005)
    if waited is None:
        waited = os.wait4(p.pid, 0)
        exit_seen = time.perf_counter()
    _, status, ru = waited
    p.returncode = 0
    t_end = exit_seen
    cpu_s = ru.ru_utime + ru.ru_stime
    cpu_r = proc_cpu(recv.pid) - cpu_r0
    ok = done is not None and os.waitstatus_to_exitcode(status) == 0
    xfer = (done - first) if ok and first else None
    return dict(ok=ok, xfer=xfer, e2e=t_end - t0, cpu_s=cpu_s, cpu_r=cpu_r,
                mbps=(bytes_exp / xfer / 1e6) if xfer else None)


results = []
for pair in PAIRS:
    skind, rkind = pair.split("-")
    recv = Receiver(rkind)
    if rkind == "ls":
        # warm-up: pair the sender with the receiver so later runs auto-accept
        w = run_once(recv, skind, "tiny", press="p")
        print(f"[{LABEL}] warm-up {pair}: ok={w['ok']}", flush=True)
    for scen in SCEN:
        for i in range(REPEATS):
            r = run_once(recv, skind, scen)
            r.update(pair=pair, scen=scen, i=i)
            results.append(r)
            print(f"[{LABEL}] {pair:6} {scen:5} #{i}: ok={r['ok']} xfer="
                  f"{r['xfer'] and round(r['xfer'],3)}s ({r['mbps'] and round(r['mbps'])} MB/s) "
                  f"e2e={r['e2e']:.2f}s cpu_s={r['cpu_s']:.2f} cpu_r={r['cpu_r']:.2f}", flush=True)
    recv.stop()

with open(os.path.join(W, f"results_{LABEL}.json"), "w") as f:
    json.dump(results, f, indent=1)
