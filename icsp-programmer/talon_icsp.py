#!/usr/bin/env python3
"""PC side of the ESP32-C3 ICSP programmer.

  talon_icsp.py PORT wiring            passive check, never drives the target
  talon_icsp.py PORT id                device ID, revision, protection state
  talon_icsp.py PORT clock             oscillator speeds, with clock_test.hex running
  talon_icsp.py PORT go                start signal for firmware that waits for one
  talon_icsp.py PORT dump OUT.hex      read all user flash
  talon_icsp.py PORT verify FILE.hex   compare flash with a hex file
  talon_icsp.py PORT erase             IRREVERSIBLE, needs the --write firmware
  talon_icsp.py PORT flash FILE.hex    write and verify an already erased part
"""
import argparse
import re
import sys
import time
import zlib

USER_END = 0x15800
CONFIG_START = 0x157EC
CONFIG_NAMES = {0x157F0: "FICD", 0x157F4: "FWDT", 0x157F6: "FOSC", 0x157F8: "FOSCSEL"}
BLANK = 0xFFFFFF


class IcspError(Exception):
    pass


class Programmer:
    def __init__(self, port):
        self.port = port

    def command(self, line, timeout=10, echo=False):
        """Send a line; return the reply lines before the final 'ok'."""
        self.port.write((line + "\n").encode())
        out, deadline = [], time.monotonic() + timeout
        while time.monotonic() < deadline:
            reply = self.port.readline().decode(errors="replace").strip()
            if not reply:
                continue
            deadline = time.monotonic() + timeout
            if echo:
                print(reply)
            if reply.startswith("err"):
                raise IcspError(reply)
            out.append(reply)
            if reply.startswith("ok"):
                return out
        raise IcspError(f"no reply to {line.split()[0]!r}")

    def dump(self, start=0, end=USER_END):
        """Return {address: 24-bit word}."""
        *lines, last = self.command(f"dump {start:x} {end:x}")
        lines = [l for l in lines if re.fullmatch(r"[0-9A-F]{6}:( [0-9A-F]{6}){4}", l)]
        crc = 0
        for l in lines:
            crc = zlib.crc32(l.encode(), crc)
        if len(lines) != (end - start) // 8 or last != f"ok crc32={crc:08X}":
            raise IcspError("dump was corrupted on the serial link, try again")
        words = {}
        for l in lines:
            addr, data = l.split(":")
            for i, w in enumerate(data.split()):
                words[int(addr, 16) + 2 * i] = int(w, 16)
        return words

    def dump_for(self, words):
        """Read back only the areas that `words` covers. Much faster than a full dump."""
        rows = sorted({a & ~0x7F for a in words})
        have, i = {}, 0
        while i < len(rows):
            j = i
            while j + 1 < len(rows) and rows[j + 1] == rows[j] + 0x80:
                j += 1
            have.update(self.dump(rows[i], rows[j] + 0x80))
            i = j + 1
        return have

    def write(self, words):
        pairs = sorted({a & ~3 for a, w in words.items() if w != BLANK})
        self.command("arm write")
        i = 0
        while i < len(pairs):
            run = [pairs[i]]
            while len(run) < 8 and i + len(run) < len(pairs) and pairs[i + len(run)] == run[-1] + 4:
                run.append(pairs[i + len(run)])
            data = [words.get(a + k, BLANK) for a in run for k in (0, 2)]
            self.command(f"w {run[0]:x} " + " ".join(f"{w:x}" for w in data))
            i += len(run)
            print(f"\rwriting {i}/{len(pairs)} pairs", end="", flush=True)
        print()
        self.command("done")


def load_hex(path):
    """Intel hex to {address: 24-bit word}. Hex byte address = 2 * PC address."""
    raw, base = {}, 0
    for n, line in enumerate(open(path), 1):
        line = line.strip()
        if not line:
            continue
        rec = bytes.fromhex(line[1:])
        if line[0] != ":" or sum(rec) & 0xFF or len(rec) != rec[0] + 5:
            raise IcspError(f"{path}:{n}: bad hex record")
        addr, kind, data = rec[1] << 8 | rec[2], rec[3], rec[4:-1]
        if kind == 4:
            base = int.from_bytes(data, "big") << 16
        elif kind == 0:
            for i, b in enumerate(data):
                raw[base + addr + i] = b
        elif kind == 1:
            break
        else:
            raise IcspError(f"{path}:{n}: unsupported record type {kind}")
    words = {}
    for byte_addr in {a & ~3 for a in raw}:
        words[byte_addr // 2] = sum(raw.get(byte_addr + i, 0xFF) << 8 * i for i in range(3))
    outside = [a for a in words if a >= USER_END]
    if outside:
        raise IcspError(f"{path}: address {min(outside):06X} is outside user flash")
    return words


def save_hex(path, words):
    def rec(addr, kind, data):
        body = bytes([len(data), addr >> 8, addr & 0xFF, kind]) + data
        return f":{(body + bytes([-sum(body) & 0xFF])).hex()}\n"

    with open(path, "x") as f:
        base = None
        for a in sorted(words)[::4]:
            if (a * 2) >> 16 != base:
                base = (a * 2) >> 16
                f.write(rec(0, 4, base.to_bytes(2, "big")))
            data = b"".join(words[a + k].to_bytes(4, "little") for k in (0, 2, 4, 6))
            f.write(rec((a * 2) & 0xFFFF, 0, data))
        f.write(rec(0, 1, b""))


def mismatches(want, have):
    # Only the low byte of a config word is implemented.
    def norm(a, w):
        return w | 0xFFFF00 if a >= CONFIG_START else w

    return [a for a in sorted(want) if norm(a, want[a]) != norm(a, have[a])]


def check(prog, words):
    bad = mismatches(words, prog.dump_for(words))
    if bad:
        raise IcspError(f"verify failed: {len(bad)} words differ, first at {bad[0]:06X}")
    print(f"ok {len(words)} words verified")


def flash(prog, words, allow_no_config=False):
    missing = [n for a, n in CONFIG_NAMES.items() if a not in words]
    if missing and not allow_no_config:
        raise IcspError(
            f"hex has no {', '.join(missing)}. After a bulk erase those default to all ones "
            "(watchdog on, FRC oscillator with divide-by-N). Add #pragma config lines, or pass "
            "--allow-no-config if that is what you want")
    have = prog.dump_for(words)
    # FICD bit 4 is reserved, must be 0 (DS70663D Table 2-3), and reads 0 even when erased.
    if 0x157F0 in have:
        have[0x157F0] |= 0x10
    used = {a & ~3 for a, w in words.items() if w != BLANK}
    dirty = [a for a in sorted(used) if have[a] != BLANK or have[a + 2] != BLANK]
    if dirty:
        raise IcspError(f"flash is not blank at {dirty[0]:06X}; nothing written, erase first")
    prog.write(words)
    check(prog, words)


def main():
    import serial

    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("port")
    ap.add_argument("action", choices=["wiring", "id", "clock", "go", "dump", "verify", "erase", "flash"])
    ap.add_argument("file", nargs="?")
    ap.add_argument("--allow-no-config", action="store_true")
    ap.add_argument("--half-ns", type=int, default=500, help="PGC half period, default 500")
    args = ap.parse_args()
    if (args.action in ("dump", "verify", "flash")) != bool(args.file):
        ap.error(f"{args.action}: wrong number of arguments")

    with serial.Serial(args.port, 115200, timeout=0.5) as port:
        time.sleep(0.3)
        port.reset_input_buffer()
        prog = Programmer(port)
        prog.command(f"speed {args.half_ns}")
        if args.action in ("wiring", "id", "clock", "go"):
            prog.command(args.action, echo=True)
        elif args.action == "dump":
            words = prog.dump()
            save_hex(args.file, words)
            kind = {(0,): "all zeros (code-protected)", (BLANK,): "blank"}.get(tuple(set(words.values())))
            print(f"ok wrote {args.file}: {kind or 'has data'}")
        elif args.action == "verify":
            check(prog, load_hex(args.file))
        elif args.action == "flash":
            flash(prog, load_hex(args.file), args.allow_no_config)
        elif args.action == "erase":
            prog.command("id", echo=True)
            print("\nThis permanently destroys the CTRE bootloader and application on this Talon.\n"
                  "There is no copy of the bootloader to restore. CTRE/CAN use of this unit ends here.")
            if input("Type ERASE to continue: ") != "ERASE":
                raise IcspError("cancelled, nothing erased")
            prog.command("arm erase")
            prog.command("erase", echo=True)


if __name__ == "__main__":
    try:
        main()
    except (IcspError, OSError) as e:
        sys.exit(f"error: {e}")
