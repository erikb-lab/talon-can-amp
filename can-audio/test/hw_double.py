#!/usr/bin/env python3
"""Silent hardware test, see hw_double.c. Load hw_double.hex first."""
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../can-loader"))
import canload

RP = {"RB10": 42, "RB11": 43, "RB12": 44, "RB13": 45}
bus = canload.CanBus("can0", reply_id=0x5AA)


def capture(a, b, seed, swing):
    bus.send(0x5A8, bytes([RP[a], RP[b]]) + struct.pack("<HB", seed, swing))
    head = bus.recv(2)
    assert head and head[:2] == b"\xff\xff", "no answer: is hw_double.hex running?"
    n1, n2, lost = struct.unpack("<HHB", head[2:7])
    rows = [bus.recv(1) for _ in range(400)]
    assert all(rows) and not lost, "lost data"
    out = []
    for col, n in ((2, n1), (4, n2)):
        t, last, seq = 0, None, []
        for r in rows[:n]:
            v = r[col] | r[col + 1] << 8
            t += 0 if last is None else (v - last) & 0xFFFF
            if last is None: t = v
            last = v
            seq.append(t)
        out.append(seq)
    return out


def duties(seed, swing):
    x, out = seed, []
    for _ in range(256):
        x = (x * 25173 + 13849) & 0xFFFF
        span = swing * 11
        out.append(1500 - span + (x * (2 * span + 1) >> 16))
    return out


same = capture("RB10", "RB10", 1, 100)
offset = same[1][0] - same[0][0]
offset = (offset + 0x8000) % 0x10000 - 0x8000
assert all(b - a == offset for a, b in zip(*same)), "the two timers disagree"
print(f"ok both capture timers agree (offset {offset} x 16.7 ns)")

# RB13 is a low side: high time = period - (first half + second half) - dead time
for swing in (20, 100, 125):
    d = duties(7, swing)
    e = capture("RB12", "RB13", 7, swing)[0]
    widths = [b - a for a, b in zip(e, e[1:])]
    best = None
    for start in (0, 1):                        # which captures are high times
        w = [x * 2 for x in widths[start::2]]   # in PWM counts
        for shift in range(256):
            for name, f in (("twice per period", lambda i: d[(shift + 2 * i) % 256] + d[(shift + 2 * i + 1) % 256]),
                            ("once per period", lambda i: 2 * d[(shift + 2 * i) % 256])):
                err = [w[i] - f(i) for i in range(len(w))]
                mid = sorted(err)[len(err) // 2]
                worst = max(abs(x - mid) for x in err)
                if best is None or worst < best[0]:
                    best = (worst, name, mid)
    print(f"{'ok' if best[0] <= 6 and best[1][0] == 't' else 'FAIL'} swing {swing * 11}: updates {best[1]}, "
          f"width error at most {best[0]} counts, constant part {best[2]}")

for hi, lo in (("RB10", "RB11"), ("RB12", "RB13")):
    gaps, n = [], 0
    for seed in range(1, 9):
        a, b = capture(hi, lo, seed, 125)
        b = [x - offset for x in b]
        b = [x - 0x10000 * round((b[0] - a[0]) / 0x10000) for x in b]
        ev = sorted([(t, "a") for t in a] + [(t, "b") for t in b])
        # Edges alternate in pairs a a b b: gaps between different pins are the dead times
        gaps += [t2 - t1 for (t1, p1), (t2, p2) in zip(ev, ev[1:]) if p1 != p2]
        order = "".join(p for _, p in ev)
        n += sum(order[i] != order[i + 2] for i in range(4, len(order) - 8)) == len(order) - 12
    print(f"{'ok' if min(gaps) >= 28 and n == 8 else 'FAIL'} {hi}/{lo}: dead time {min(gaps) / 60:.3f} to {max(gaps) / 60:.3f} us "
          f"over {len(gaps)} transitions, never both on: {n}/8 runs in strict order")
bus.close()
