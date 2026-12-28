"""Runs canload.py against the Talon's real update code, with lost frames and power cuts."""
import ctypes
import os
import random
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import canload as c

tmp = tempfile.mkdtemp()
so = os.path.join(tmp, "shim.so")
subprocess.run(["gcc", "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Wno-unused-function",
                os.path.join(HERE, "shim.c"), "-o", so], check=True)
L = ctypes.CDLL(so)
L.t_ops.restype = ctypes.c_long
L.t_cut.argtypes = L.t_flaky.argtypes = [ctypes.c_long]
L.t_word.restype = ctypes.c_uint32
c.time = type("T", (), {"now": 0.0, "monotonic": staticmethod(lambda: c.time.now), "sleep": staticmethod(lambda s: None)})


class Bus:
    def __init__(self, loss=0.0, seed=0, corrupt=0.0):
        self.loss, self.corrupt, self.rng = loss, corrupt, random.Random(seed)

    def send(self, arb, data, wait=True):
        if self.rng.random() < self.loss:
            return
        if self.rng.random() < self.corrupt:
            data = bytes([data[0], *data[1:-1], data[-1] ^ 4]) if len(data) == 8 else data
        L.t_frame(arb, bytes(data), len(data))

    def recv(self, timeout):
        d = ctypes.create_string_buffer(8)
        while L.t_pop(d):
            if self.rng.random() >= self.loss:
                return d.raw
        c.time.now += timeout + 1e-6
        return None


def app(seed, n_code):
    rng = random.Random(seed)
    w = {0: 0x040000 | c.CODE, 2: 0}
    w.update({a: c.CODE + 0x20 for a in range(4, 0x140, 2)})
    w[0x1A] = c.CODE + 0x40
    w.update({c.CODE + 2 * i: rng.randrange(1 << 24) for i in range(n_code)})
    return c.make_image(w)


def installed(img, n):
    return L.t_valid() and all(L.t_word(c.BASE + 2 * i) == img[i] for i in range(4, n))


def guard():
    assert L.t_bad() == 0, f"touched flash it must not touch, or wrote twice: {L.t_bad()}"
    assert all(L.t_word(a) == 0xABCDEF for a in (0, 0x200, 0x2FFE, 0x15000, 0x157F0))


A, B, BIG = app(1, 700), app(2, 3000), app(3, 36352)
assert BIG[1] == 36 * 1024
L.t_wipe()
for a in (0, 0x200, 0x2FFE, 0x15000, 0x157F0):
    L.t_set(a, 0xABCDEF)

# Jump table
img = A[0]
assert img[4:6] == list(c.goto(c.CODE)) and img[4 + 2 * 11 : 6 + 2 * 11] == list(c.goto(c.CODE + 0x40))
assert img[4 + 2 * 253 : 6 + 2 * 253] == list(c.goto(c.CODE + 0x20))

for what in (A, B, BIG, A):
    L.t_boot()
    c.Loader(Bus()).load(*what)
    assert installed(*what[:2]); guard()
    L.t_boot()
    assert L.t_valid()
print("ok load small, medium and full-size apps")

for seed in range(40):
    L.t_boot()
    c.Loader(Bus(loss=0.0004, seed=seed, corrupt=0.0002)).load(*B)
    assert installed(*B[:2]); guard()
print("ok 40 loads with lost and corrupted frames")

L.t_boot(); L.t_flaky(701)
c.Loader(Bus()).load(*B)
L.t_flaky(0)
assert installed(*B[:2]); guard()
print("ok bad flash writes are caught and retried")

# Cut the power after every possible flash operation. Afterwards: a valid app, or none.
L.t_boot(); c.Loader(Bus()).load(*A)
total = L.t_ops()
old = new = none = 0
for cut in range(total + 1):
    L.t_boot(); c.Loader(Bus()).load(*B)
    L.t_boot(); L.t_cut(cut)
    try:
        c.Loader(Bus()).load(*A)
    except c.LoaderError:
        pass
    L.t_boot(); guard()
    if L.t_valid():
        if installed(*A[:2]): new += 1
        else:
            assert installed(*B[:2]); old += 1
    else:
        none += 1
    c.Loader(Bus()).load(*A)
    assert installed(*A[:2])
assert new == 1 and none == total - old, (total, old, new, none)
print(f"ok power cut at each of {total} flash operations: always recoverable, never a half-written app")

# Refusals
L.t_boot(); c.Loader(Bus()).load(*A)
b = Bus(); ld = c.Loader(b)
L.t_boot()
assert ld.ask([c.COMMIT, 6, 0, 0, 0, 0])[1] == 1 and ld.ask([c.FINISH, 0, 9, 0, 0, 0, 0])[1] == 1
assert L.t_valid()
assert ld.ask([c.BEGIN, *b"LOAF"], tries=1) is None and L.t_valid()
assert ld.ask([c.RUN])[1] == 0 and L.t_ran()
ld.ask([c.BEGIN, *b"LOAD"])
assert not L.t_valid() and ld.ask([c.RUN])[1] == 6
for page in (0, 5, 42, 255):
    b.send(c.ID_CMD, bytes([c.PAGE, page]))
    for _ in range(384): b.send(c.ID_DATA, bytes(8))
    assert ld.ask([c.COMMIT, page, 0, 0, 0, 0])[1] == 2
img, n, crc = A
try:
    ld.load(img, n, crc ^ 1); raise AssertionError("bad checksum accepted")
except c.LoaderError as e:
    assert "checksum" in str(e)
assert not L.t_valid(); guard()
for words, text in (({0: 0x040200, 2: 0, 0x200: 1}, "not built for"), ({0x3400: 1}, "no reset vector"),
                    ({0: 0x043400, 2: 0, 4: 0x3400, 0x3400: 1, 0x157F4: 0xFFFF7F}, "pragma config")):
    try:
        c.make_image(words); raise AssertionError(text)
    except c.LoaderError as e:
        assert text in str(e), e
print("ok refuses wrong order, protected pages, bad checksums and unsuitable hex files")

for f in ("blink", "hang", "deaf", "crash"):
    p = os.path.join(HERE, "../build", f + ".hex")
    c.make_image(c.load_hex(p))
print("ok every built app converts")
