#!/usr/bin/env python3
"""Load and control Talon apps over CAN.

  canload.py status              ask the loader (or a running app) what is going on
  canload.py load APP.hex        replace the app and start it
  canload.py rescue APP.hex      the same for a broken app: start this, then power cycle
  canload.py run                 leave the loader and start the app
  canload.py up                  bring the CAN adapter up at 1 Mbit/s (uses sudo)
"""
import argparse
import collections
import errno
import os
import socket
import struct
import subprocess
import sys
import time
import zlib

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../icsp-programmer"))
from talon_icsp import BLANK, CONFIG_START, IcspError, load_hex

# Must match layout.h
FIRST_PAGE, LAST_PAGE, STEP = 6, 41, 0x800
BASE, END, CODE = FIRST_PAGE * STEP, (LAST_PAGE + 1) * STEP, FIRST_PAGE * STEP + 0x400
ID_CMD, ID_DATA, ID_REPLY = 0x5A0, 0x5A1, 0x5A2
HELLO, BEGIN, PAGE, COMMIT, FINISH, RUN = range(1, 7)
STATUS = ["ok", "out of order", "address out of range", "wrong amount of data", "checksum mismatch",
          "flash write failed", "no valid app", "unknown command"]
WHY = ["power-up window", "button held", "no valid app", "app asked for it",
       "app crashed 3 times", "told to stay"]


class LoaderError(Exception):
    pass


def goto(addr):
    return 0x040000 | addr & 0xFFFE, addr >> 16 & 0x7F


def make_image(words):
    """Turn a hex file built with app.gld into (words from BASE, length in words, CRC)."""
    if words.get(0, 0) >> 16 != 0x04 or 2 not in words:
        raise LoaderError("hex file has no reset vector")
    entry = words[0] & 0xFFFE | (words[2] & 0x7F) << 16
    bad = [a for a, w in words.items() if w != BLANK and 0x200 <= a < CONFIG_START and not CODE <= a < END]
    if bad or not CODE <= entry < END:
        raise LoaderError(f"not built for the CAN loader (code at {min(bad or [entry]):#x}); use build.sh")
    if any(a >= CONFIG_START and w & 0xFF != 0xFF for a, w in words.items()):
        raise LoaderError("app sets #pragma config; those words belong to the loader, remove them")
    used = max(a for a, w in words.items() if CODE <= a < END and w != BLANK)
    n = (used - BASE) // 2 + 1
    n += n % 2
    img = [words.get(BASE + 2 * i, BLANK) for i in range(n)]
    vectors = [words[a] for a in range(4, 0x200, 2) if words.get(a, BLANK) != BLANK]
    default = collections.Counter(vectors).most_common(1)[0][0]
    for slot in range(254):
        v = words.get(4 + 2 * slot, BLANK)
        target = entry if slot == 0 else default if v == BLANK else v
        img[4 + 2 * slot : 6 + 2 * slot] = goto(target)
    img[:4] = [BLANK] * 4
    crc = zlib.crc32(b"".join(w.to_bytes(3, "little") for w in img[4:]))
    return img, n, crc


class Loader:
    def __init__(self, bus):
        self.bus = bus                      # needs send(id, data, wait) and recv(timeout) -> data or None

    def ask(self, data, timeout=0.3, tries=4, match=None):
        cmd = data[0]
        for _ in range(tries):
            # A Talon that is off acknowledges nothing, so hellos must not pile up.
            self.bus.send(ID_CMD, bytes(data), wait=cmd != HELLO)
            end = time.monotonic() + timeout
            while (left := end - time.monotonic()) > 0:
                r = self.bus.recv(left)
                if r and r[0] == cmd | 0x80 and (match is None or r[2] == match):
                    return r
        return None

    def hello(self, **kw):
        return self.ask([HELLO], **kw)

    def load(self, img, n, crc, progress=lambda done, total: None):
        r = self.ask([BEGIN, *b"LOAD"], timeout=0.5)
        self.check(r, "start")
        pages = range(FIRST_PAGE, FIRST_PAGE + (n + 1023) // 1024)
        for k, page in enumerate(pages):
            chunk = img[k * 1024 : (k + 1) * 1024]
            chunk += [BLANK] * (1024 - len(chunk))
            data = b"".join(w.to_bytes(3, "little") for w in chunk)
            commit = [COMMIT, page, *zlib.crc32(data).to_bytes(4, "little")]
            for attempt in range(8):
                self.bus.send(ID_CMD, bytes([PAGE, page]))
                for i in range(0, len(data), 8):
                    self.bus.send(ID_DATA, data[i : i + 8])
                r = self.ask(commit, timeout=1.0, tries=1, match=page)
                if r and r[1] == 0:
                    break
            else:
                self.check(r, f"page {page}")
            progress(k + 1, len(pages))
        r = self.ask([FINISH, n & 0xFF, n >> 8, *crc.to_bytes(4, "little")], timeout=1.5)
        self.check(r, "final check")

    @staticmethod
    def check(r, what):
        if r is None:
            raise LoaderError(f"{what}: no answer from the Talon")
        if r[1]:
            raise LoaderError(f"{what}: {STATUS[r[1]] if r[1] < len(STATUS) else r[1]}")


class CanBus:
    """SocketCAN through python-can, standard IDs."""

    def __init__(self, channel, reply_id=ID_REPLY):
        import can
        self.can = can
        self.bus = can.Bus(interface="socketcan", channel=channel,
                           can_filters=[{"can_id": reply_id, "can_mask": 0x1FFFFFFF, "extended": False}])
        # Keep few frames in flight: whatever is queued while the Talon is off gets
        # delivered when it comes back, and old commands could then start an update.
        self.bus.socket.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 8192)

    def send(self, arb, data, wait=True):
        m = self.can.Message(arbitration_id=arb, data=data, is_extended_id=False)
        for _ in range(2000):
            try:
                return self.bus.send(m)
            except self.can.CanOperationError as e:
                if e.error_code not in (None, errno.ENOBUFS):      # None: "Transmit buffer full"
                    raise
                if not wait:
                    return
                time.sleep(0.0005)          # transmit queue is full
        raise LoaderError("CAN adapter is stuck: check wiring, power and termination")

    def send_many(self, arb, frames):
        """Like send for each frame, but fast enough for sound."""
        sock, wait = self.bus.socket, 0
        for data in frames:
            raw = struct.pack("=IB3x8s", arb, len(data), data)
            while True:
                try:
                    sock.send(raw, socket.MSG_DONTWAIT)
                    wait = 0
                    break
                except OSError as e:
                    if e.errno not in (errno.EAGAIN, errno.ENOBUFS):
                        raise
                wait += 1
                if wait > 2000:
                    raise LoaderError("CAN adapter is stuck: check wiring, power and termination")
                time.sleep(0.0005)

    def recv(self, timeout):
        end = time.monotonic() + timeout
        while True:
            m = self.bus.recv(max(0, end - time.monotonic()))
            if not m:
                return None
            # The adapter reports its own warnings as "error frames": not from the Talon.
            if len(m.data) == 8 and not m.is_error_frame:
                return bytes(m.data)

    def close(self):
        self.bus.shutdown()


def describe(r):
    return (f"loader v{r[2]}, app {'valid' if r[3] else 'NOT valid'}, in loader because: "
            f"{WHY[r[4]] if r[4] < len(WHY) else r[4]}, crashes {r[5]}, last crash cause {r[6] | r[7] << 8:04X}")


def bring_up(channel):
    for args in (["down"], ["up", "type", "can", "bitrate", "1000000"], ["txqueuelen", "1000"]):
        subprocess.run(["sudo", "-n", "ip", "link", "set", channel, *args], check=True)
    print(f"ok {channel} up at 1 Mbit/s")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("action", choices=["status", "load", "rescue", "run", "up"])
    ap.add_argument("file", nargs="?")
    ap.add_argument("--channel", default="can0")
    ap.add_argument("--wait", type=float, default=60, help="seconds to wait in rescue, default 60")
    args = ap.parse_args()
    if (args.action in ("load", "rescue")) != bool(args.file):
        ap.error(f"{args.action}: wrong number of arguments")
    if args.action == "up":
        return bring_up(args.channel)
    image = make_image(load_hex(args.file)) if args.file else None

    bus = CanBus(args.channel)
    try:
        ld = Loader(bus)
        if args.action == "rescue":
            print(f"waiting up to {args.wait:.0f} s: power cycle the Talon now", flush=True)
            r = ld.hello(timeout=0.03, tries=int(args.wait / 0.03))
        else:
            # A running app needs a moment to restart into the loader.
            r = ld.hello(timeout=0.1, tries=20)
        if r is None:
            raise LoaderError("no answer from the Talon")
        # Hellos queued while the Talon was off arrive in a burst; let them pass first.
        end = time.monotonic() + 2
        while time.monotonic() < end and bus.recv(0.1):
            pass
        r = ld.hello() or r
        print(describe(r))
        if image:
            img, n, crc = image
            t = time.monotonic()
            ld.load(img, n, crc, lambda k, m: print(f"\rpage {k}/{m}", end="", flush=True))
            print(f"\nok {n} words loaded and checked in {time.monotonic() - t:.1f} s")
        if args.action in ("load", "rescue", "run"):
            Loader.check(ld.ask([RUN]), "start app")
            print("ok app started")
    finally:
        bus.close()


if __name__ == "__main__":
    try:
        main()
    except (LoaderError, IcspError, OSError, subprocess.CalledProcessError) as e:
        sys.exit(f"error: {e}")
