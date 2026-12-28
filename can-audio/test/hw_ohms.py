#!/usr/bin/env python3
"""Experiment, see hw_ohms.c: hw_ohms.py SAVE.json [MILLIVOLTS...]. Load hw_ohms.hex first."""
import json
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../can-loader"))
import canload

BEFORE = [40, 80, 120, 180, 240, 300, 360, 420, -45, -1500]
bus = canload.CanBus("can0", reply_id=0x5AA)


def measure(mv, hold=0):
    bus.send(0x5A8, struct.pack("<HB", mv, hold))
    cur, volt, signs = {}, {}, {}
    while True:
        d = bus.recv(hold + 4)
        if d is None:
            sys.exit("no answer: is hw_ohms.hex running?")
        kind, seg, idx, v, extra = struct.unpack("<BBBIb", d)
        if kind == 2: cur[seg, idx] = v / 1024; signs[seg] = extra
        if kind == 3: volt[seg] = v / 1024 * 29 / 4000
        if kind == 5: print(f"holding {extra * mv / 1000:+.1f} V for {idx} s", flush=True)
        if kind == 9:
            if idx:
                sys.exit(["", "supply out of range", "stopped: too much current", "stopped: no current readings"][idx])
            return v, signs, volt, cur


if __name__ == "__main__":
    if sys.argv[1] == "hold":                   # hw_ohms.py hold MILLIVOLTS SECONDS
        duty, _, volt, _ = measure(int(sys.argv[2]), int(sys.argv[3]))
        print(f"duty {duty / 30:.2f} % of {volt[0]:.2f} V = {duty / 3000 * volt[0]:.3f} V expected")
        bus.close()
        sys.exit()
    print("us before the pulse ends: " + " ".join(f"{m / 120:6.2f}" for m in BEFORE))
    saved = []
    for mv in map(int, sys.argv[2:] or ["2000"]):
        duty, signs, volt, cur = measure(mv)
        zero = [s for s in signs if signs[s] == 0]
        for s in signs:
            if signs[s]:
                volts = duty / 3000 * volt[s]
                row = [cur[s, p] - sum(cur[z, p] for z in zero) / len(zero) for p in range(10)]
                saved.append({"mv": mv, "duty": duty, "sign": signs[s], "volts": volts, "supply": volt[s], "row": row})
                print(f"{signs[s] * volts:+.3f} V, supply {volt[s]:5.2f}    " + " ".join(f"{x:6.2f}" for x in row))
    bus.close()
    json.dump({"before": BEFORE, "runs": saved}, open(sys.argv[1], "w"))
