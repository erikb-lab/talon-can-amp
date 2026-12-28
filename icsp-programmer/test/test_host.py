"""talon_icsp.py against a fake programmer: write/verify, guards, hex round trip."""
import os
import sys
import tempfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import talon_icsp as t


class Fake:
    def __init__(self, fill):
        self.mem = {a: fill for a in range(0, t.USER_END, 2)}
        self.out, self.corrupt, self.writes, self.readonly = [], False, 0, False

    def write(self, data):
        cmd, *args = data.decode().split()
        if cmd == "dump":
            crc = 0
            for a in range(int(args[0], 16), int(args[1], 16), 8):
                line = f"{a:06X}: " + " ".join(f"{self.mem[a + k]:06X}" for k in (0, 2, 4, 6))
                crc = zlib.crc32(line.encode(), crc)
                self.out.append(line)
            if self.corrupt:
                self.out.pop()
            self.out.append(f"ok crc32={crc:08X}")
        else:
            if cmd == "w":
                assert len(args) <= 17 and len(args) % 2 and len(data) < 256
                for i, w in enumerate(args[1:]):
                    self.mem[int(args[0], 16) + 2 * i] = int(w, 16)
                    self.writes += 1
            self.out.append("ok" if cmd in ("w", "arm", "done") and not self.readonly
                            else "err unknown command")

    def readline(self):
        return (self.out.pop(0) + "\r\n").encode()


def fails(text, fn, *args):
    try:
        fn(*args)
    except t.IcspError as e:
        assert text in str(e), e
    else:
        raise AssertionError(f"expected failure: {text}")


clock = t.load_hex(os.path.join(HERE, "../clock-test/clock_test.hex"))
words = {a: w for a, w in clock.items() if a < t.CONFIG_START}      # the same without config words
assert words[0] == 0x040200 and 0x200 in words

dev = Fake(t.BLANK)
prog = t.Programmer(dev)
fails("hex has no FICD", t.flash, prog, words)
assert dev.writes == 0
t.flash(prog, words, True)
assert all(dev.mem[a] == w for a, w in words.items())

fails("not blank", t.flash, prog, words, True)

real = Fake(t.BLANK)
real.mem[0x157F0] = 0xFFFFEF  # what a real erased part reads
t.flash(t.Programmer(real), clock)
real = Fake(t.BLANK)
real.mem[0x157F0] = 0xFFFFDF  # any other cleared bit is not blank
fails("not blank at 0157F0", t.flash, t.Programmer(real), clock)

dev.mem[0x200] ^= 1
fails("first at 000200", t.check, prog, words)
dev.corrupt = True
fails("corrupted", prog.dump)
dev.corrupt = False

ro = Fake(t.BLANK)
ro.readonly = True
fails("unknown command", t.flash, t.Programmer(ro), words, True)

with tempfile.TemporaryDirectory() as d:
    path = os.path.join(d, "x.hex")
    t.save_hex(path, prog.dump())
    assert t.load_hex(path) == dev.mem
print("ok PC tool: write, verify, guards, hex round trip")
