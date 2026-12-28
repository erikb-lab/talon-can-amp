#!/usr/bin/env python3
"""Play sound through the Talon over CAN.

  canplay.py play FILE            anything ffmpeg can read
  canplay.py live                 adds a "Talon Amp" output to the PC and plays what is sent there
  canplay.py tone HZ              a sine, 5 s
  canplay.py info                 supply voltage and state, no sound
  canplay.py check                rough speaker resistance, 3 s, almost silent

  --amps A     most the amp may draw from its supply, default 8, at most 30
  --sub        for a subwoofer: only 20 to 120 Hz
  --full       everything: do not cut the bass below 40 Hz
  --khz K      highest pitch to send, default and at most 18
  --ohms R     speaker resistance, default 6; see check
  --watts W    peak power into that, default 0.1. The Talon itself stops at 60.
"""
import argparse
import ctypes
import hashlib
import math
import os
import struct
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../can-loader"))
import canload

ID_CTRL, ID_STAT, ID_AUDIO, PROTOCOL = 0x5A8, 0x5A9, 0x5B1, 4
RATE, OHMS, MAX_WATTS = 40000, 6, 60
KHZ, MAX_KHZ = 18.0, 18.0
AMPS, MIN_AMPS, MAX_AMPS = 8.0, 1.0, 30.0
SUB_HZ = 20, 120                    # below 20 Hz a cone only wastes its travel
SAMPLES = 7                         # per CAN frame, see codec.h
TARGET = 900                        # frames to keep in the Talon's buffer of 1024
STATES = ["off", "playing", "SWITCHED OFF: too much current. Raise the limit, or check for a short", "supply voltage out of range",
          "checking the speaker", "TOO HOT: let it cool to 75 C",
          "BATTERY LOW: 9 V or less. Charge it"]
HOT = 70                            # degrees C where the amp starts turning itself down, see dsp.h
CHECKING = 4
CHECK_MOMENTS = [80 / 120, 120 / 120, 180 / 120, 240 / 120, 300 / 120]     # us before the pulse ends, see amp.c


class Status:
    def __init__(self, d):
        s, self.underruns, self.frames, self.supply_mv, self.rise, t = struct.unpack("<BBHHbB", d)
        self.amps = max(0.0, self.rise / 3.6)       # from the supply, +-15 %
        self.temp = t - 50                  # degrees C, rough
        if s >> 4 != PROTOCOL:
            raise canload.LoaderError("the Talon runs another version of amp.c: build it and load amp.hex again")
        self.state, self.fill = s & 15, self.frames * SAMPLES       # fill in samples


def peak_mv(watts, ohms=OHMS):
    return min(65535, round(math.sqrt(2 * watts * ohms) * 1000))


def speaker_ohms(readings, supply_mv):
    """readings: amp.c's 11 current readings. Returns ohms, or None if nothing is connected.

    Rough, 10-15 %. Scale from two speakers in series, 7.9 ohm by meter, on 12 V (PLAN_ohms.md).
    """
    x = [-t for t in CHECK_MOMENTS]
    mean = sum(x) / 5
    way = []
    for first in (1, 6):
        y = [readings[first + i] - readings[0] for i in range(5)]
        slope = sum((a - mean) * (b - sum(y) / 5) for a, b in zip(x, y)) / sum((a - mean) ** 2 for a in x)
        # The coil makes the current rise during the pulse: its average is at the middle.
        way.append(sum(y) / 5 + slope * (-500 / 120 - mean))
    supply = supply_mv / 12000
    current = sum(way) / 2 - 0.68 * supply              # 0.68: what it reads with nothing connected
    return 28.7 * supply / current if current > 0.8 * supply else None


class Encoder:
    """encoder.c, compiled on first use."""
    lib = None

    def __init__(self):
        if not Encoder.lib:
            src = [os.path.join(HERE, f) for f in ("encoder.c", "codec.h")]
            tag = hashlib.sha256(b"".join(open(f, "rb").read() for f in src)).hexdigest()[:16]
            folder = os.path.join(os.environ.get("XDG_CACHE_HOME") or os.path.expanduser("~/.cache"), "talon-amp")
            so = os.path.join(folder, f"encoder-{tag}.so")
            if not os.path.exists(so):
                os.makedirs(folder, exist_ok=True)
                fd, tmp = tempfile.mkstemp(dir=folder)
                os.close(fd)
                try:
                    subprocess.run(["gcc", "-shared", "-fPIC", "-O2", src[0], "-o", tmp], check=True, capture_output=True, text=True)
                except (OSError, subprocess.CalledProcessError) as e:
                    os.remove(tmp)
                    raise canload.LoaderError(f"could not compile encoder.c: {getattr(e, 'stderr', '') or e}") from e
                os.replace(tmp, so)
            Encoder.lib = ctypes.CDLL(so)
        self.state = (ctypes.c_int16 * 2)()

    def __call__(self, pcm):
        """Whole frames of 16-bit samples in, list of 8-byte CAN payloads out."""
        n = len(pcm) // (2 * SAMPLES)
        out = ctypes.create_string_buffer(n * 8)
        src = (ctypes.c_int16 * (n * SAMPLES)).from_buffer_copy(pcm)
        Encoder.lib.encode(self.state, src, out, n)
        return [out.raw[i : i + 8] for i in range(0, n * 8, 8)]


def frames_to_send(frames):
    """The Talon's clock sets the pace: top its buffer up each time it reports."""
    return max(0, TARGET - frames)


class Player:
    def __init__(self, bus, ohms=OHMS, amps=AMPS):
        self.bus, self.ohms, self.amps = bus, ohms, amps

    def status(self, timeout=0.5):
        d = self.bus.recv(timeout)
        return Status(d) if d else None

    def latest(self):
        s = self.status()
        while s and (newer := self.status(0)):
            s = newer
        return s

    def play(self, read, watts, note=lambda s: None):
        """read(n) returns up to n bytes of 16-bit mono samples, b"" at the end."""
        level, encode, unit = struct.pack("<H", peak_mv(watts, self.ohms)), Encoder(), 2 * SAMPLES
        if not self.latest():
            raise canload.LoaderError("no answer: is amp.hex running? (canload.py load build/amp.hex)")
        self.set_amps(self.amps)
        self.bus.send(ID_CTRL, b"\x01" + level)
        for _ in range(30):                 # older reports may still show the last run's state
            s = self.latest()
            if s and s.state == 1:
                break
        self.need_on(s)
        try:
            ended, rest = False, b""
            while not ended:
                s = self.latest()
                self.need_on(s)
                note(s)
                want = frames_to_send(s.frames) * unit - len(rest)
                if want <= 0:
                    continue
                data = read(want)
                if data is None:            # nothing captured yet: silence before the amp runs dry
                    if s.fill > 2000 or len(rest) % 2:
                        continue
                    data = bytes(min(want, 3200))
                ended = data == b""
                data = rest + data
                keep = 0 if ended else len(data) % unit     # only whole frames, except at the end
                rest = data[len(data) - keep :]
                data = data[: len(data) - keep]
                data += bytes(-len(data) % unit)
                self.bus.send_many(ID_AUDIO, encode(data))
            while (s := self.latest()) and s.state == 1 and s.fill:
                pass
            return s
        finally:
            self.stop()

    def set_amps(self, amps):
        self.amps = min(max(amps, MIN_AMPS), MAX_AMPS)
        self.bus.send(ID_CTRL, b"\x05" + struct.pack("<H", round(self.amps * 10)))

    def set_watts(self, watts):
        self.bus.send(ID_CTRL, b"\x02" + struct.pack("<H", peak_mv(watts, self.ohms)))

    def check(self, tick=lambda: None):
        """Rough speaker resistance in ohms, None if nothing is connected."""
        if not self.latest():
            raise canload.LoaderError("the Talon is not answering")
        self.bus.send(ID_CTRL, b"\x04")
        got, quiet = {}, 0
        while True:
            tick()
            s = self.status(0.1)
            quiet = 0 if s else quiet + 1
            if quiet > 25:
                raise canload.LoaderError("the Talon stopped answering during the check")
            if not s or s.state != CHECKING:
                continue
            if s.underruns >= 250:
                raise canload.LoaderError(["speaker check needs a 9 to 26 V supply, this is "
                                           f"{s.supply_mv / 1000:.1f} V", "speaker check stopped",
                                           "too much current: check for a short", "speaker check got no readings"]
                                          [min(s.underruns - 250, 3)])
            if s.underruns == 11:
                if len(got) != 11:
                    raise canload.LoaderError("speaker check lost some readings, try again")
                return speaker_ohms(got, s.supply_mv)
            got[s.underruns] = s.frames / 16

    def stop(self):
        """Fade out, and wait until the outputs are off so that a new start is not confused."""
        self.bus.send(ID_CTRL, b"\x03")
        for _ in range(30):
            s = self.latest()
            if not s or s.state != 1:
                break

    @staticmethod
    def need_on(s):
        if not s:
            raise canload.LoaderError("the Talon stopped answering")
        if s.state != 1:
            raise canload.LoaderError(f"Talon: {STATES[s.state]} ({s.supply_mv / 1000:.1f} V)")


class Sink:
    """A sound output that programs on this PC can play to. Nothing is heard from it by itself."""

    def __init__(self, name="talon_amp", label="Talon Amp", fresh=False):
        self.name, self.monitor = name, name + ".monitor"
        old = self.pactl("list", "short", "modules").splitlines()
        self.module = next((m.split("\t")[0] for m in old if f"sink_name={name} " in m + " "), None)
        if fresh and self.module:           # left by a crash, or by a window that is just closing
            self.unload()
            self.module = None
        self.created = self.module is None
        self.tag = f"talon.owner={os.getpid()}"
        if self.created:
            # channel-volumes: the output's own volume slider and the volume keys work too
            self.module = self.pactl(
                "load-module", "module-null-sink", f"sink_name={name}", "rate=48000", "channels=2",
                f"sink_properties=device.description='{label}' monitor.channel-volumes=true {self.tag}").strip()

    @staticmethod
    def pactl(*args):
        try:
            return subprocess.run(["pactl", *args], capture_output=True, text=True, check=True, timeout=5).stdout
        except (OSError, subprocess.SubprocessError) as e:
            raise canload.LoaderError(f"could not set up the Talon Amp output: {getattr(e, 'stderr', '') or e}") from e

    def close(self):
        """Module numbers are reused, so make sure this one is still ours."""
        mods = self.pactl("list", "short", "modules").splitlines()
        if any(m.startswith(self.module + "\t") and self.tag in m.split() for m in mods):
            self.unload()

    def unload(self):
        try:
            self.pactl("unload-module", self.module)
        except canload.LoaderError:
            pass                            # already gone


def open_source(kind, what=None, seconds=None, start=0.0, khz=KHZ, sub=False, full=False):
    """Returns (read, close) for Player.play. kind: play (a file), live (a sink's monitor) or tone."""
    if kind == "tone":
        hz, total = float(what), int((seconds or 5) * RATE)
        fade, at = RATE // 4, [0]

        def read(n):
            t0 = at[0]
            at[0] = min(total, t0 + n // 2)
            return struct.pack(f"<{at[0] - t0}h", *(
                round(32767 * min(1, t / fade, (total - t) / fade) * math.sin(2 * math.pi * hz * t / RATE))
                for t in range(t0, at[0])))
        return read, lambda: None

    src = (["-ss", str(start), "-i", what] if kind == "play"
           else ["-f", "pulse", "-fragment_size", "1024", "-i", what])
    limit = ["-t", str(seconds)] if seconds else []
    low, high = SUB_HZ
    band = f"highpass=f={low},lowpass=f={high},lowpass=f={high}" if sub else \
        "highpass=f=10" if full else "highpass=f=40"      # 10 Hz only removes what is not sound
    proc = subprocess.Popen(["ffmpeg", "-v", "error", "-nostdin", *src, *limit, "-vn", "-ac", "1", "-ar", str(RATE),
                             "-af", f"{band},aresample={RATE}:filter_size=128:cutoff={khz * 2000 / RATE}", "-f", "s16le", "-"], stdout=subprocess.PIPE)
    proc.stdout.peek(1)                     # wait for the first sound, so the amp does not run dry
    if kind == "live":
        os.set_blocking(proc.stdout.fileno(), False)

    def close():
        proc.kill()
        proc.wait()
        proc.stdout.close()
    return lambda n: proc.stdout.read(n) if n else b"", close


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("action", choices=["play", "live", "tone", "info", "check"])
    ap.add_argument("what", nargs="?")
    ap.add_argument("--watts", type=float, default=0.1)
    bass = ap.add_mutually_exclusive_group()
    bass.add_argument("--sub", action="store_true")
    bass.add_argument("--full", action="store_true")
    ap.add_argument("--amps", type=float, default=AMPS)
    ap.add_argument("--ohms", type=float, default=OHMS)
    ap.add_argument("--khz", type=float, default=KHZ)
    ap.add_argument("--channel", default="can0")
    ap.add_argument("--seconds", type=float, help="stop after this long")
    args = ap.parse_args()
    if (args.action in ("play", "tone")) != bool(args.what):
        ap.error(f"{args.action}: wrong number of arguments")
    if not 0 < args.watts <= MAX_WATTS:
        ap.error(f"--watts must be above 0 and at most {MAX_WATTS}")

    if not MIN_AMPS <= args.amps <= MAX_AMPS:
        ap.error(f"--amps must be {MIN_AMPS:g} to {MAX_AMPS:g}")
    if not 0.8 <= args.ohms <= 32:
        ap.error("--ohms must be 0.8 to 32")
    if not 1 <= args.khz <= MAX_KHZ:
        ap.error(f"--khz must be 1 to {MAX_KHZ:g}")

    bus = canload.CanBus(args.channel, reply_id=ID_STAT)
    player, close, sink = Player(bus, args.ohms, args.amps), lambda: None, None
    try:
        if args.action == "info":
            s = player.latest()
            if not s:
                raise canload.LoaderError("no answer: is amp.hex running?")
            print(f"{STATES[s.state]}, supply {s.supply_mv / 1000:.2f} V, about {s.temp} C")
            return
        if args.action == "check":
            r = player.check()
            print(f"about {r:.1f} ohm" if r else "no speaker found")
            return
        if args.action == "live":
            sink = Sink()
            args.what = sink.monitor
            print('choose "Talon Amp" as the output, Ctrl+C to stop')
        read, close = open_source(args.action, args.what, args.seconds, khz=args.khz, sub=args.sub, full=args.full)

        shown = [0.0]

        def note(s):
            if time.monotonic() - shown[0] > 0.5:
                shown[0] = time.monotonic()
                print(f"\r{args.watts:g} W peak  supply {s.supply_mv / 1000:.1f} V  buffer {s.fill * 1000 / RATE:.0f} ms  "
                      f"gaps {s.underruns}  {s.temp} C  {s.amps:.1f} A   ", end="", flush=True)

        s = player.play(read, args.watts, note)
        print(f"\nok finished, {s.underruns if s else '?'} gaps")
    except KeyboardInterrupt:
        print("\nstopped")
    finally:
        close()
        if sink and sink.created:           # otherwise it belongs to the app
            sink.close()
        bus.close()


if __name__ == "__main__":
    try:
        main()
    except (canload.LoaderError, OSError) as e:
        sys.exit(f"\nerror: {e}")
