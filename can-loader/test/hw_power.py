#!/usr/bin/env python3
"""Hardware test with a person: keeps loading a full-size app while you pull the power.
   hw_power.py [CUTS]        needs only can0; run it with the C3 disconnected"""
import os
import random
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import canload as c

cuts = int(sys.argv[1]) if len(sys.argv) > 1 else 3
rng = random.Random(2)
words = c.load_hex(os.path.join(HERE, "../build/blink.hex"))
small = c.make_image(words)
top = max(a for a, w in words.items() if c.CODE <= a < c.END and w != c.BLANK) + 2
for a in range(top, c.END, 2):
    words[a] = rng.randrange(1 << 24)
big = c.make_image(words)
bus = c.CanBus("can0")
ld = c.Loader(bus)


def find(seconds):
    r = ld.hello(timeout=0.05, tries=int(seconds / 0.05))
    if not r:
        sys.exit("FAILED: no answer from the Talon")
    while bus.recv(0.15):
        pass
    return ld.hello() or r


find(300)
print("connected; loading over and over, pull the power whenever you like", flush=True)
n = loads = 0
while n < cuts:
    page = [0]
    try:
        ld.load(*big, lambda k, m: page.__setitem__(0, k))
        loads += 1
        if loads > 100:
            sys.exit("gave up waiting for a power cut")
        continue
    except c.LoaderError:
        n += 1
        print(f"cut {n}: power lost after page {page[0]} of 36", flush=True)
    r = find(300)
    print(f"   back: {c.describe(r)}", flush=True)
ld.load(*small)
c.Loader.check(ld.ask([c.RUN]), "run")
print(f"ok survived {cuts} power cuts ({loads} complete loads between them), good app running", flush=True)
bus.close()
