"""The amp's real sample code (dsp.h, codec.h) and the real player, on the PC."""
import ctypes
import math
import os
import random
import struct
import subprocess
import sys
import tempfile

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import canplay as p

so = os.path.join(tempfile.mkdtemp(), "dsp.so")
subprocess.run(["gcc", "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-fsanitize=undefined",
                "-fno-sanitize-recover", os.path.join(HERE, "shim.c"), "-o", so], check=True)
L = ctypes.CDLL(so)
HALF, MAX_D, DEAD, RATE = 3000, 2760, 60, p.RATE


def wave(x):
    x = np.clip(np.round(x), -32768, 32767).astype("<i2")
    return np.pad(x, (0, -len(x) % 7))


def volts(d, supply):                       # what the speaker sees: dead time eats 60 counts
    d = np.asarray(d, float)
    return np.sign(d) * np.maximum(np.abs(d) - DEAD, 0) / HALF * supply


def run(samples, supply, mv, extra=0):
    L.t_reset(); L.t_target(L.t_gain(round(mv), round(supply * 1000)))
    frames, out, buf = p.Encoder()(wave(samples).tobytes()), [], (ctypes.c_int16 * 700)()
    while frames or L.t_fill():
        k = max(0, 900 - L.t_fill())
        for f in frames[:k]: L.t_push(f)
        frames = frames[k:]
        n = 700 if frames or L.t_fill() > 100 else 7
        L.t_steps(n, buf); out += buf[:n]
        if L.t_fill() and not frames and L.t_dry(): break       # shorter than the start level
    L.t_steps(extra, None)
    return np.array(out)


t = np.arange(RATE) / RATE

# Speaker check: the readings really taken on 2026-12-28 must give the speakers' ohms.
def recorded(name):
    import json
    runs = [r for r in json.load(open(os.path.join(HERE, f"ohms_{name}.json")))["runs"] if r["mv"] == 2000]
    rows = [np.mean([r["row"][1:6] for r in runs if r["sign"] == s], 0) for s in (1, -1)]
    return p.speaker_ohms([131.3, *(131.3 + rows[0]), *(131.3 + rows[1])], 12000)


for name, low, high in (("4ohm", 3.1, 4.0), ("35", 3.5, 4.5), ("series74", 7.4, 8.6), ("series11", 7.4, 8.6)):
    r = recorded(name)
    assert low < r < high, (name, r)
    print(f"ok speaker check, {name}: {r:.1f} ohm")
assert recorded("open") is None

# 24 V: a sixth of the supply again, so signal and switching noise double. The noise could also
# grow differently; from none to twice the expected amount must still give a usable answer.
def recorded_24(name, noise):
    import json
    get = lambda n, s: np.mean([r["row"][1:6] for r in json.load(open(os.path.join(HERE, f"ohms_{n}.json")))["runs"]
                                if r["mv"] == 2000 and r["sign"] == s], 0)
    rows = [2 * (get(name, s) - get("open", s)) + 2 * noise * get("open", s) for s in (1, -1)]
    return p.speaker_ohms([131.3, *(131.3 + rows[0]), *(131.3 + rows[1])], 24000)


for name in ("4ohm", "35", "series74"):
    low, mid, high = recorded_24(name, 2), recorded_24(name, 1), recorded_24(name, 0)
    assert abs(mid / recorded(name) - 1) < 0.01 and 0.8 < low / mid and high / mid < 1.25, (name, low, mid, high)
    print(f"ok speaker check at 24 V, {name}: {mid:.1f} ohm, {low:.1f} to {high:.1f} if the noise is off by 100 %")
assert p.peak_mv(1, 6) == 3464 and p.peak_mv(1, 3) == 2449
print("ok speaker check, nothing connected: says so")

# Volume limit: whatever is asked, on any supply, never above 60 W into 6 ohm.
worst = 0
loud = np.concatenate([np.tile([32767, -32768], 4000), np.full(6000, 32767), np.full(6000, -32768)])
for supply in (6, 9, 12.6, 20, 24, 28):
    for watts in (0.1, 1, 10, 25, 60, 300):
        out = run(loud, supply, min(65535, p.peak_mv(watts)))
        peak = np.abs(volts(out, supply)).max()
        worst = max(worst, peak * peak / 12)
        want = min(math.sqrt(12 * min(watts, 60)), supply * MAX_D / HALF)
        assert abs(peak - want) < 0.03 * want + 0.05, (supply, watts, peak, want)
        assert np.abs(out).max() <= MAX_D
assert worst < 61, worst
print(f"ok volume: right level on every supply, never above {worst:.1f} W")
assert L.t_gain(26833, 4000) == 0 and L.t_gain(65535, 6000) == MAX_D * 16

# Heat: less and less, never more, and never a jump.
g = [L.t_heat(44160, t + 50) for t in range(-50, 200)]
assert g[: 121] == [44160] * 121 and g[-1] == 11040 and all(0 <= a - b <= 2300 for a, b in zip(g, g[1:])), g[115:140]
print(f"ok heat: full to 70 C, {g[127] * 100 // 44160} % of the voltage at 77 C, {g[135] * 100 // 44160} % from 85 C")

# Current limit, closed loop: supply current goes with the square of the volume, the sensor lags 4 ms.
def draw(full, limit, ms, seen=0.0):
    peak = []
    for _ in range(ms):
        duck = L.t_ducked(4096) / 4096
        seen += (full * duck * duck - seen) / 4
        L.t_limit(round(seen), limit)
        peak.append(full * duck * duck)
    return peak, seen


L.t_reset()
assert L.t_ducked(4096) == 4096
calm, _ = draw(20, 29, 1000)
assert min(calm) == 20                                      # below the limit nothing changes
heavy, seen = draw(120, 29, 3000)                           # four times too much
assert max(heavy[40:]) < 29 * 1.25 and sum(heavy[500:]) / 2500 > 29 * 0.6, (max(heavy[40:]), sum(heavy[500:]) / 2500)
back, _ = draw(10, 29, 3000, seen)
assert back[-1] == 10 and max(back) <= 10
L.t_reset(); draw(3000, 29, 200); assert L.t_ducked(4096) >= 128
print(f"ok current limit: 4 x overload is down to {max(heavy[40:]) / 29:.2f} x the limit after 40 ms, holds {sum(heavy[500:]) / 2500 / 29:.2f} x")
L.t_reset()


def trips(full, ms=200, limit=29):          # full: what the load draws at full volume, in counts
    L.t_reset(); L.t_over(0, limit); seen = 0.0
    for k in range(ms):
        duck = L.t_ducked(4096) / 4096
        seen += (full * duck * duck - seen) / 4
        L.t_limit(round(seen), limit)
        if L.t_over(round(seen), limit): return k + 1
    return 0


assert trips(29) == trips(60) == trips(72) == 0             # loud music is turned down, not cut
assert 0 < trips(400) <= 3                                  # a short: 110 A
L.t_reset(); L.t_over(0, 29)
assert [L.t_over(45, 29) for _ in range(40)].index(1) == 39  # over the limit and it does not help
print(f"ok over-current: bass at 2.5 x the limit plays on, a short is cut in {trips(400)} ms")
L.t_reset()

# Battery: off after a minute at 9 V or less, and it stays off until 10 V.
def after(volts, seconds):                  # volts: a function of time; returns when it says stop
    for k in range(int(seconds * 50)):
        if L.t_battery(round(volts(k / 50) * 1000)): return k / 50
    return None


assert after(lambda t: 12, 5) is None
cut = after(lambda t: 8.9, 100)
assert 58 < cut < 67, cut
assert L.t_battery(9500) == 1 and after(lambda t: 9.9, 100) == 0.0          # rebound does not restart it
for _ in range(1000): L.t_battery(12000)
assert L.t_battery(12000) == 0
assert after(lambda t: 8.5 if t % 60 < 30 else 11, 600) is None             # half the time low: goes on
for _ in range(9000): L.t_battery(12000)
beat = after(lambda t: 7.5 if t % 0.5 < 0.1 else 9.8, 300)                  # bass sags on a fair battery
assert beat is None, beat
for _ in range(9000): L.t_battery(12000)
beat = after(lambda t: 7.5 if t % 0.5 < 0.2 else 9.2, 300)                  # the same on an empty one
assert beat and beat < 70, beat
print(f"ok battery: off after {cut:.0f} s at 8.9 V, stays off until 10 V, bass hits do not fool it")

# Compression on its own: error relative to the sound, and what is left below 15 kHz.
rng = np.random.default_rng(1)
pink = np.fft.irfft(np.fft.rfft(rng.standard_normal(RATE * 2)) / np.sqrt(np.maximum(np.arange(RATE + 1), 40)) * (np.arange(RATE + 1) < 30000))
pink *= 8000 / pink.std()
bass = 26000 * np.sin(2 * np.pi * 50 * t)
clips = {"loud bass": bass, "bass + 12 kHz": 0.7 * bass + 5000 * np.sin(2 * np.pi * 12000 * t), "music-like noise": pink,
         "quiet": pink / 200, "12 kHz": 20000 * np.sin(2 * np.pi * 12000 * t), "clicks": np.where(np.arange(RATE) % 4001 < 3, 32767, 0)}
for name, x in clips.items():
    x = wave(x)
    frames = p.Encoder()(x.tobytes())
    out, st = np.zeros(len(x), "<i2"), (ctypes.c_int16 * 2)()
    L.t_decode(st, b"".join(frames), out.ctypes.data_as(ctypes.c_void_p), len(frames))
    e = out.astype(float) - x
    snr = 20 * math.log10(x.astype(float).std() / max(e.std(), 1e-9)) if e.any() else 999
    assert snr > 40 or name == "clicks" and snr > 25, (name, snr)
    print(f"ok compression, {name}: noise {snr:.0f} dB below the sound" if e.any() else f"ok compression, {name}: exact")

# A lost frame must fade out, not stay.
x = wave(pink); frames = p.Encoder()(x.tobytes())
good, bad = np.zeros(len(x), "<i2"), np.zeros(len(x) - 7, "<i2")
for fr, arr in ((frames, good), (frames[:1000] + frames[1001:], bad)):
    L.t_decode((ctypes.c_int16 * 2)(), b"".join(fr), arr.ctypes.data_as(ctypes.c_void_p), len(fr))
diff = np.abs(good[7007:].astype(int) - bad[7000:])
heal = int(np.nonzero(diff > 30)[0].max(initial=0)) / RATE * 1000
assert heal < 20, heal
print(f"ok a lost frame heals within {heal:.1f} ms")

# Whole chain, from samples to voltage.
for hz, watts in ((200, 0.01), (200, 1), (14000, 0.1)):
    x = 32767 * np.sin(2 * np.pi * hz * np.arange(RATE) / RATE)
    out = volts(run(x, 12.6, p.peak_mv(watts)), 12.6)[16000:36000]
    spec = np.fft.rfft(out) / len(out) * 2
    k = hz * len(out) // RATE
    a, spec[k - 1 : k + 2] = abs(spec[k]), 0
    rest = math.sqrt((np.abs(spec[1:]) ** 2).sum() / 2)
    want = p.peak_mv(watts) / 1000
    assert abs(a - want) < 0.05 * want, (hz, watts, a, want)
    print(f"ok {hz} Hz at {watts} W: {a:.3f} V of {want:.3f} V, everything else {rest * 1000:.1f} mV")

# Data stops: no jump, silence, and the off timer runs.
out = run(np.full(10000, 30000), 12.6, 3464)
L.t_reset(); L.t_target(L.t_gain(3464, 12600))
for f in p.Encoder()(wave(np.full(10500, 30000)).tobytes())[:1000]: L.t_push(f)
buf = (ctypes.c_int16 * 20000)(); L.t_steps(20000, buf); out = np.array(buf[:])
steps = np.abs(np.diff(out[6900:]))[np.abs(out[6900:-1]) > 100]
assert steps.max() < 25 and abs(out[-1]) <= 1 and L.t_dry() > 12000 and L.t_underruns() == 1, (steps.max(), out[-1], L.t_dry())
print("ok data stopping glides to silence, then the outputs switch off")

# What the player's filter lets through.
wav = os.path.join(tempfile.mkdtemp(), "n.wav")
subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anoisesrc=r=48000:d=4:a=0.3:seed=1", "-ac", "2", wav], check=True)
for khz in (10, 15, 18):
    read, close = p.open_source("play", wav, khz=khz)
    x = np.frombuffer(read(RATE * 6), "<i2").astype(float); close()
    n = 4000
    power = (np.abs(np.fft.rfft(x[: len(x) // n * n].reshape(-1, n) * np.hanning(n))) ** 2).mean(0)
    db = 10 * np.log10(power / power[50:500].mean())        # 10 Hz steps
    top = np.nonzero(np.convolve(db, np.ones(20) / 20, "same") > -3)[0].max() / 100
    assert abs(top - khz) < 0.7 and db[int(khz * 100 + 1500) :].max(initial=-99) < -45, (khz, top)
    print(f"ok {khz} kHz setting: flat to {top:.1f} kHz")

read, close = p.open_source("play", wav, sub=True)
x = np.frombuffer(read(RATE * 6), "<i2").astype(float); close()
n = 8000
power = (np.abs(np.fft.rfft(x[: len(x) // n * n].reshape(-1, n) * np.hanning(n))) ** 2).mean(0)
db = 10 * np.log10(power / power[8:16].mean())             # 5 Hz steps, relative to 40-80 Hz
assert -4 < db[5:8].mean() and -9 < db[22:27].mean() < -3 and db[80:400].max() < -30, (db[5:8].mean(), db[22:27].mean(), db[80:400].max())
print(f"ok sub: 25-40 Hz {db[5:8].mean():+.0f} dB, 120 Hz {db[22:27].mean():+.0f} dB, above 400 Hz below {db[80:400].max():+.0f} dB")

low = {}
for full in (False, True):
    read, close = p.open_source("play", wav, full=full)
    x = np.frombuffer(read(RATE * 6), "<i2").astype(float); close()
    power = (np.abs(np.fft.rfft(x[: len(x) // n * n].reshape(-1, n) * np.hanning(n))) ** 2).mean(0)
    db = 10 * np.log10(power / power[100:1000].mean())
    low[full] = db[4:6].mean()                              # 20-25 Hz
    assert abs(db[2000:3500].mean()) < 1                    # 10-17.5 kHz
assert low[True] > -3 and low[False] < -7, low
print(f"ok full range: 20-25 Hz {low[True]:+.0f} dB, against {low[False]:+.0f} dB normally")


class Talon:
    """Bus with a simulated Talon: its clock, its buffer, its status frames."""
    def __init__(self, supply=12600, late=0.0):
        self.t = 0.0; self.ticks = 0; self.state = 0; self.supply = supply
        self.rng = random.Random(3); self.late = late; self.q = []; self.sent = 0; self.top = 0
        L.t_reset()

    def advance(self, dt):
        self.t += dt
        while (left := int(self.t * RATE) - self.ticks) > 0:
            n = min(left, 800 - self.ticks % 800)
            if self.state == 1: L.t_steps(n, None)
            self.ticks += n
            if self.ticks % 800 == 0:
                self.q.append(struct.pack("<BBHHBB", p.PROTOCOL << 4 | self.state, L.t_underruns() & 255, L.t_fill(), self.supply, 0, 78))

    def send(self, arb, d, wait=True):
        self.advance(130e-6)
        if d[0] == 1: self.advance(0.13); self.state = 1; L.t_reset()
        if d[0] == 3: self.state = 0

    def send_many(self, arb, frames):
        assert arb == p.ID_AUDIO
        for f in frames:
            self.advance(125e-6); L.t_push(f); self.sent += 1
            self.top = max(self.top, L.t_fill())

    def recv(self, timeout):
        if self.rng.random() < self.late: self.advance(self.rng.uniform(0, 0.08))   # busy PC
        end = self.t + timeout
        while not self.q and self.t < end: self.advance(0.001)
        return self.q.pop(0) if self.q else None


# late: chance per wait of the PC freezing for up to 80 ms.
for late in (0, 0.01):
    tal = Talon(late=late); left = [RATE * 60 * 2]
    def read(n):
        k = min(n, left[0]); left[0] -= k; return bytes(k)
    p.Player(tal).play(read, 1)
    gaps = L.t_underruns()                              # one at the very end is normal
    assert tal.sent == math.ceil(RATE * 60 / 7) and tal.top < 1023 and gaps <= 1, (tal.sent, tal.top, gaps)
    print(f"ok one minute, freeze chance {late}: no gaps, buffer peak {tal.top} of 1023")

st = p.Status(struct.pack("<BBHHbB", p.PROTOCOL << 4 | 1, 2, 100, 12000, -3, 78))
assert (st.state, st.underruns, st.fill, st.supply_mv, st.rise, st.temp) == (1, 2, 700, 12000, -3, 28)
old = struct.pack("<BBHHBB", 0, 0, 0, 12000, 33, 33)
try:
    p.Status(old); raise AssertionError("old amp accepted")
except p.canload.LoaderError as e:
    print("ok notices an amp program of another version")
