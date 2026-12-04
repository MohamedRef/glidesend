#!/usr/bin/env python3
"""TCP proxy that behaves like a Wi-Fi link: fixed one-way delay + bandwidth cap per direction.

usage: wifi_proxy.py LISTEN_HOST LISTEN_PORT TARGET_HOST TARGET_PORT ONE_WAY_MS MBYTES_PER_S
"""
import asyncio, sys, time, collections

LH, LP, TH, TP = sys.argv[1], int(sys.argv[2]), sys.argv[3], int(sys.argv[4])
DELAY = float(sys.argv[5]) / 1000.0
RATE = float(sys.argv[6]) * 1e6  # bytes per second, per direction (shared by all connections)


class Link:
    """One direction of the shared medium: serialisation at RATE, then propagation DELAY."""
    def __init__(self):
        self.free_at = 0.0

    def schedule(self, nbytes):
        now = time.monotonic()
        start = max(now, self.free_at)
        self.free_at = start + nbytes / RATE
        return self.free_at + DELAY


UP, DOWN = Link(), Link()


async def pump(reader, writer, link):
    q = collections.deque()
    ev = asyncio.Event()
    done = False

    async def rx():
        nonlocal done
        try:
            while True:
                data = await reader.read(65536)
                if not data:
                    break
                q.append((link.schedule(len(data)), data))
                ev.set()
        except Exception:
            pass
        done = True
        ev.set()

    t = asyncio.create_task(rx())
    try:
        while True:
            while not q:
                if done:
                    return
                ev.clear()
                await ev.wait()
            due, data = q.popleft()
            wait = due - time.monotonic()
            if wait > 0:
                await asyncio.sleep(wait)
            writer.write(data)
            await writer.drain()
    except Exception:
        pass
    finally:
        t.cancel()
        try:
            writer.close()
        except Exception:
            pass


async def handle(cr, cw):
    try:
        sr, sw = await asyncio.open_connection(TH, TP)
    except Exception:
        cw.close()
        return
    await asyncio.gather(pump(cr, sw, UP), pump(sr, cw, DOWN))


async def main():
    srv = await asyncio.start_server(handle, LH, LP)
    async with srv:
        await srv.serve_forever()

asyncio.run(main())
