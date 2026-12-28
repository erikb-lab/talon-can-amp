#!/usr/bin/env python3
"""Hardware test: interrupts real updates with resets through the C3's MCLR wire.
   hw_abuse.py [ROUNDS]      needs can0 up and the C3 on /dev/ttyACM0"""
import os
import random
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import canload as c

ICSP = [os.path.join(HERE, "../../icsp-programmer/talon_icsp.py"), "/dev/ttyACM0", "id"]
rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 20
rng = random.Random(1)
words = c.load_hex(os.path.join(HERE, "../build/blink.hex"))
top = max(a for a, w in words.items() if c.CODE <= a < c.END and w != c.BLANK) + 2
for a in range(top, c.END, 2):
    words[a] = rng.randrange(1 << 24)           # fill the whole app area
big, small = c.make_image(words), c.make_image(c.load_hex(os.path.join(HERE, "../build/blink.hex")))

bus = c.CanBus("can0")
ld = c.Loader(bus)


def find(timeout=8):
    r = ld.hello(timeout=0.03, tries=int(timeout / 0.03))
    assert r, "the loader is gone"
    while bus.recv(0.1):                        # replies to hellos queued during the reset
        pass
    return ld.hello() or r


find()
t = time.monotonic(); ld.load(*big)
print(f"ok full-size app ({big[1]} words) in {time.monotonic() - t:.1f} s", flush=True)
span = time.monotonic() - t
seen = {0: 0, 1: 0}
for i in range(rounds):
    find()
    p = threading.Timer(rng.uniform(0, span), lambda: subprocess.run(ICSP, capture_output=True))
    p.start()
    try:
        ld.load(*big)
        pass
    except c.LoaderError:
        pass
    p.join()
    r = find()
    seen[r[3]] += 1
print(f"ok {rounds} updates cut by a reset: loader always came back (app valid {seen[1]}x, refused {seen[0]}x)", flush=True)
for i in range(20):
    find(); ld.load(*small)
c.Loader.check(ld.ask([c.RUN]), "run")
print("ok 20 updates in a row")
bus.close()
