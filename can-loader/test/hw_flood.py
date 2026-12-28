#!/usr/bin/env python3
"""Hardware test: does a burst of traffic knock the loader's receive queue out of step?"""
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import canload as c

bus = c.CanBus("can0")
ld = c.Loader(bus)
bad = 0
for burst in (0, 10, 40, 300, 1000):
    for i in range(burst):
        bus.send(c.ID_CMD, bytes([c.HELLO]))
    time.sleep(0.3)
    while bus.recv(0.05):
        pass
    got = sum(ld.ask([c.HELLO], timeout=0.1, tries=1) is not None for _ in range(30))
    bad += got < 30
    print(f"after a burst of {burst:4}: answered {got}/30", flush=True)
bus.close()
sys.exit(bad > 0)
