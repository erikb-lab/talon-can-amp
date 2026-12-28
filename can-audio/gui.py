#!/usr/bin/env python3
"""Player window for the Talon amp: opens a page served only to this PC.

  gui.py             play through the Talon on can0. While it runs, this PC has an extra
                     sound output, "Talon Amp"; "This PC" plays what is sent there
  gui.py --demo      a simulated Talon: no hardware, no sound
"""
import argparse
import array
import collections
import http.server
import json
import math
import os
import shutil
import signal
import struct
import subprocess
import tempfile
import threading
import time
import urllib.parse
import webbrowser

import canplay
import canload  # canplay puts it on the path

HERE = os.path.dirname(os.path.abspath(__file__))
MIN_WATTS, START_WATTS, MAX_UPLOAD = 0.05, 0.1, 1 << 30
SIZES = {"small": 5, "medium": 20, "big": 60, "full": 60, "sub": 60}          # W; small until told otherwise


class DemoBus:
    """Behaves like the Talon with amp.c, in real time."""

    def __init__(self):
        self.state, self.fill, self.at, self.next = 0, 0.0, time.monotonic(), 0.0
        self.check = []

    def run(self):
        now = time.monotonic()
        if self.state == 1:
            self.fill = max(0.0, self.fill - (now - self.at) * canplay.RATE)
        self.at = now

    def send(self, arb, data, wait=True):
        self.run()
        if arb == canplay.ID_AUDIO:
            self.fill = min(1023.0 * canplay.SAMPLES, self.fill + canplay.SAMPLES)
        elif data[0] == 1:
            time.sleep(0.13)
            self.state, self.fill = 1, 0.0
        elif data[0] == 3:
            self.state, self.check = 0, []
        elif data[0] == 4:                              # readings of a 3.4 ohm speaker
            self.check = [131.3, *[140.9 - 0.6 * t for t in canplay.CHECK_MOMENTS],
                          *[142.9 - 0.6 * t for t in canplay.CHECK_MOMENTS], 0]
            self.count = 0

    def send_many(self, arb, frames):
        for f in frames:
            self.send(arb, f)

    def recv(self, timeout):
        now = time.monotonic()
        if self.next - now > timeout:
            time.sleep(timeout)
            return None
        time.sleep(max(0.0, self.next - now))
        self.next = max(self.next + 0.02, time.monotonic())
        self.run()
        if self.check:
            time.sleep(0.15)
            v, self.count = self.check.pop(0), self.count + 1
            return struct.pack("<BBHHBB", canplay.PROTOCOL << 4 | canplay.CHECKING, self.count - 1, int(v * 16), 12000, 0, 85)
        return struct.pack("<BBHHBB", canplay.PROTOCOL << 4 | self.state, 0, int(self.fill / canplay.SAMPLES), 12380, 0, 85)

    def close(self):
        pass


class Changed(Exception):
    """The user asked for something else."""


class Engine(threading.Thread):
    """The only thread that talks to the Talon."""

    def __init__(self, open_bus):
        super().__init__(daemon=True)
        self.open_bus, self.lock = open_bus, threading.RLock()
        self.job = None                     # (kind, what, start) to play next
        self.change = False                 # interrupt what is playing
        self.mode, self.kind, self.what = "idle", None, None
        self.pos, self.watts, self.now_watts = 0.0, START_WATTS, 0.0
        self.tracks, self.next_id = [], 1
        self.talon, self.seen, self.error, self.error_id = None, 0.0, "", 0
        self.levels, self.level = collections.deque(), 0.0
        self.sink, self.khz = None, canplay.KHZ
        self.size, self.ohms = "small", None            # None: not checked, 6 assumed
        self.found = True                               # False: the last check found no speaker

    # Called from the web server
    def play(self, kind, what=None, start=0.0):
        with self.lock:
            self.job, self.change = (kind, what, start), True

    def set_range(self, khz):
        with self.lock:
            self.khz = khz
            if self.mode == "playing" and self.kind != "tone":
                self.play(self.kind, self.what, self.pos if self.kind == "play" else 0.0)

    def set_size(self, size):
        with self.lock:
            deep = {"full", "sub"}
            swap = size != self.size and bool(deep & {size, self.size})
            other = "sub" in (size, self.size)          # probably another speaker
            self.size = size
            self.watts = min(self.watts, SIZES[size])
            if swap:                                    # other bass: start low again
                self.watts = START_WATTS
                if other:
                    self.ohms = None
                if self.mode in ("playing", "checking"):
                    if self.kind in ("play", "live"):
                        self.play(self.kind, self.what, self.pos if self.kind == "play" else 0.0)
                    else:
                        self.halt(False)

    def load(self):
        """Ohms to count with. Unchecked, assume the usual; for a sub 2, which errs on the quiet side."""
        return self.ohms or (2.0 if self.size == "sub" else canplay.OHMS)

    def check(self, player):
        def tick():
            with self.lock:
                if self.change:
                    player.stop()
                    raise Changed
        try:
            with self.lock:
                self.mode, self.kind, self.what, self.pos = "checking", None, None, 0.0
            r = player.check(tick)
            with self.lock:
                self.found = r is not None
                if r and r < (0.8 if self.size == "sub" else 1.5):
                    raise canload.LoaderError(f"about {r:.1f} ohm: too low for a speaker, check for a short")
                self.ohms = r
        except Changed:
            return
        except canload.LoaderError as e:
            self.fail(str(e))
        with self.lock:
            if self.mode == "checking":
                self.mode = "idle"

    def halt(self, pause):
        with self.lock:
            keep = pause and self.kind == "play" and self.mode in ("playing", "paused")
            self.job, self.change = None, True
            self.mode = "paused" if keep else "idle"
            if not keep:
                self.pos = 0.0

    def track(self, tid):
        return next((t for t in self.tracks if t["id"] == tid), None)

    def fail(self, text):
        with self.lock:
            self.error, self.error_id = text, self.error_id + 1

    def snapshot(self):
        with self.lock:
            now = time.monotonic()
            while self.levels and self.levels[0][0] <= now:
                self.level = self.levels.popleft()[1]
            t = self.talon if now - self.seen < 1 else None
            return {
                "mode": self.mode, "kind": self.kind, "what": self.what, "pos": round(self.pos, 2),
                "watts": self.watts, "khz": self.khz, "level": round(self.level, 3) if self.mode == "playing" else 0,
                "tracks": [{k: v for k, v in x.items() if k != "path"} for x in self.tracks],
                "error": self.error, "errorId": self.error_id,
                "talon": t and {"state": t.state, "volts": t.supply_mv / 1000, "gaps": t.underruns, "temp": t.temp,
                                "buffer": round(t.fill / canplay.RATE * 1000)},
                # 92 % of the supply is the most the amp puts out
                "clean": t and min(canplay.MAX_WATTS, (t.supply_mv / 1000 * 0.92) ** 2 / 2 / self.load()),
                "size": self.size, "ohms": self.ohms and round(self.ohms, 1), "found": self.found,
            }

    # The engine itself
    def run(self):
        while True:
            bus = None
            try:
                bus = self.open_bus()
                player = canplay.Player(bus)
                while True:
                    self.step(player)
            except Exception as e:          # adapter unplugged or down: keep trying
                self.fail(f"CAN adapter: {e}")
                with self.lock:
                    self.mode, self.job, self.talon = "idle", None, None
                if bus:
                    try:
                        bus.close()
                    except Exception:
                        pass
                time.sleep(2)

    def step(self, player):
        with self.lock:
            job, self.job, self.change = self.job, None, False
        if not job:
            s = player.status(0.05)
            if s:
                self.talon, self.seen = s, time.monotonic()
            return
        kind, what, start = job
        if kind == "check":
            return self.check(player)
        with self.lock:
            player.ohms, player.sub = self.load(), self.size == "sub"
        track = self.track(what) if kind == "play" else None
        if kind == "play" and not track:
            return
        close = lambda: None
        try:
            with self.lock:
                self.mode, self.kind, self.what, self.pos = "playing", kind, what, start
                self.now_watts = min(self.watts, START_WATTS)       # always come up gently
                self.levels.clear()
            read, close = canplay.open_source(kind, track["path"] if track else what, start=start, khz=self.khz, sub=player.sub, full=self.size == "full")
            sent = [0]

            def tap(n):
                data = read(n)
                if data:
                    sent[0] += len(data) / 2
                    a = array.array("h", data[: len(data) & ~1])
                    peak = max(map(abs, a), default=0) / 32768
                    fill = self.talon.fill if self.talon else 0
                    self.levels.append((time.monotonic() + fill / canplay.RATE, peak))
                return data

            def note(s):
                with self.lock:
                    if self.change:
                        raise Changed
                    self.talon, self.seen = s, time.monotonic()
                    self.pos = start + max(0.0, sent[0] - s.fill) / canplay.RATE
                    # Down at once, up gradually: a slip on the slider cannot blast.
                    new = min(self.watts, self.now_watts * 1.06 + 0.002)
                    if new == self.now_watts:
                        return
                    self.now_watts = new
                player.set_watts(new)

            player.play(tap, self.now_watts, note)
            with self.lock:
                if self.change:
                    return
                ids = [t["id"] for t in self.tracks]
                after = ids[ids.index(what) + 1 :] if kind == "play" and what in ids else []
                if after:
                    self.job = ("play", after[0], 0.0)
                else:
                    self.mode, self.pos = "idle", 0.0
        except Changed:
            pass
        except canload.LoaderError as e:
            self.fail(str(e))
            with self.lock:
                self.mode = "idle"
        finally:
            close()


def probe(path, name):
    r = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "a:0", "-show_entries",
                        "stream=codec_name:format=duration:format_tags=title,artist", "-of", "json", path],
                       capture_output=True, text=True, timeout=20)
    info = json.loads(r.stdout or "{}")
    if not info.get("streams"):
        raise ValueError(f"{name} has no sound in it")
    tags = {k.lower(): v for k, v in info.get("format", {}).get("tags", {}).items()}
    return {"title": tags.get("title") or os.path.splitext(name)[0], "artist": tags.get("artist", ""),
            "dur": float(info["format"].get("duration", 0))}


def handler(engine, folder, port, demo):
    hosts = {f"127.0.0.1:{port}", f"localhost:{port}"}

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *a):
            pass

        def answer(self, code, body=b"", kind="application/json"):
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.headers.get("Host") not in hosts:
                return self.answer(403)
            if self.path == "/":
                with open(os.path.join(HERE, "gui.html"), "rb") as f:
                    return self.answer(200, f.read(), "text/html; charset=utf-8")
            if self.path != "/events":
                return self.answer(404)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            try:
                while True:
                    data = json.dumps({**engine.snapshot(), "demo": demo, "max": SIZES[engine.size], "min": MIN_WATTS})
                    self.wfile.write(f"data: {data}\n\n".encode())
                    self.wfile.flush()
                    time.sleep(0.05)
            except OSError:
                self.close_connection = True

        def do_POST(self):
            # Other web pages cannot send this header here, so they cannot drive the amp.
            if self.headers.get("Host") not in hosts or self.headers.get("X-Talon") != "1":
                self.close_connection = True
                return self.answer(403)
            url = urllib.parse.urlsplit(self.path)
            q = dict(urllib.parse.parse_qsl(url.query))
            size = int(self.headers.get("Content-Length") or 0)
            try:
                self.act(url.path.removeprefix("/api/"), q, size)
                self.answer(200, b"{}")
            except (ValueError, KeyError, subprocess.SubprocessError) as e:
                self.close_connection = True
                self.answer(400, json.dumps({"error": str(e)}).encode())

        def act(self, what, q, size):
            if what == "add":
                if not 0 < size <= MAX_UPLOAD:
                    raise ValueError("file is empty or over 1 GB")
                with engine.lock:
                    tid, engine.next_id = engine.next_id, engine.next_id + 1
                path = os.path.join(folder, str(tid))
                with open(path, "wb") as f:
                    while size:
                        chunk = self.rfile.read(min(size, 1 << 20))
                        if not chunk:
                            raise ValueError("upload was cut short")
                        f.write(chunk)
                        size -= len(chunk)
                try:
                    info = probe(path, q["name"])
                except Exception:
                    os.remove(path)
                    raise
                with engine.lock:
                    engine.tracks.append({"id": tid, "path": path, **info})
            elif what == "play":
                engine.play("play", int(q["id"]), max(0.0, float(q.get("start", 0))))
            elif what == "live":
                if not engine.sink:
                    raise ValueError("there is no Talon Amp output on this PC, see the terminal")
                engine.play("live", engine.sink.monitor)
            elif what == "tone":
                hz = float(q["hz"])
                low, high = {"sub": (20, 120), "full": (20, 18000)}.get(engine.size, (40, 18000))
                if not low <= hz <= high:
                    raise ValueError(f"tone must be {low} to {high} Hz for this speaker")
                engine.play("tone", hz)
            elif what == "size":
                if q["size"] not in SIZES:
                    raise ValueError("size must be small, medium, big, full or sub")
                engine.set_size(q["size"])
            elif what == "check":
                engine.play("check")
            elif what == "range":
                khz = float(q["khz"])
                if not 1 <= khz <= canplay.MAX_KHZ:
                    raise ValueError(f"range must be 1 to {canplay.MAX_KHZ:g} kHz")
                engine.set_range(khz)
            elif what in ("pause", "stop"):
                engine.halt(what == "pause")
            elif what == "volume":
                w = float(q["watts"])
                if not math.isfinite(w):
                    raise ValueError("bad volume")
                with engine.lock:
                    engine.watts = min(max(w, MIN_WATTS), SIZES[engine.size])
            elif what == "remove":
                with engine.lock:
                    t = engine.track(int(q["id"]))
                    if t:
                        if engine.kind == "play" and engine.what == t["id"] and engine.mode != "idle":
                            engine.halt(False)
                        engine.tracks.remove(t)
                        os.remove(t["path"])
            else:
                raise ValueError("unknown command")

    return Handler


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--demo", action="store_true")
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--channel", default="can0")
    ap.add_argument("--no-browser", action="store_true")
    args = ap.parse_args()
    folder = tempfile.mkdtemp(prefix="talon-amp-")
    engine = Engine(DemoBus if args.demo else lambda: canload.CanBus(args.channel, reply_id=canplay.ID_STAT))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", args.port), handler(engine, folder, args.port, args.demo))
    server.daemon_threads = True
    try:
        engine.sink = canplay.Sink(*(("talon_amp_demo", "Talon Amp (demo)") if args.demo else ()), fresh=True)
    except canload.LoaderError as e:
        print(f"warning: {e}", flush=True)
    engine.start()
    signal.signal(signal.SIGTERM, signal.default_int_handler)   # tidy up when killed too
    url = f"http://127.0.0.1:{args.port}/"
    print(f"{url}  (Ctrl+C to quit){'  DEMO: no sound' if args.demo else ''}", flush=True)
    if not args.no_browser:
        webbrowser.open(url)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        engine.halt(False)
        time.sleep(0.5)
    finally:
        if engine.sink:
            engine.sink.close()
        shutil.rmtree(folder, ignore_errors=True)


if __name__ == "__main__":
    main()
