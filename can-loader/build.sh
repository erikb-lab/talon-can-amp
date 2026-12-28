#!/bin/bash
# Builds build/boot.hex (load over ICSP) and build/<app>.hex (load with canload.py).
#   ./build.sh            loader and apps/*.c
#   ./build.sh FILE.c     one more app
set -euo pipefail
cd "$(dirname "$0")"
X=/opt/microchip/xc16/v2.10
mkdir -p build
python3 - "$X/support/dsPIC33E/gld/p33EP128MC504.gld" <<'PY'
import re, sys
src = open(sys.argv[1]).read()
def make(name, start, end):
    s = src
    def sub(pat, rep):
        nonlocal s
        s, n = re.subn(pat, rep, s)
        assert n == 1, (n, pat)
    sub(r"(program \(xr\)\s*: ORIGIN = )0x\w+(,\s*LENGTH = )0x\w+", rf"\g<1>{start:#x}\g<2>{end - start:#x}")
    sub(r"__CODE_BASE = 0x\w+;", f"__CODE_BASE = {start:#x};")
    sub(r"__CODE_LENGTH = 0x\w+;", f"__CODE_LENGTH = {end - start:#x};")
    # Keep the last 32 bytes of RAM for struct shared in layout.h.
    sub(r"(data  \(a!xr\)\s*: ORIGIN = 0x1000,\s*LENGTH = )0x4000", r"\g<1>0x3FE0")
    sub(r"__DATA_LENGTH = 0x4000;", "__DATA_LENGTH = 0x3FE0;")
    open(f"build/{name}.gld", "w").write(s)
make("boot", 0x200, 0x3000)
make("app", 0x3400, 0x15000)
PY
cc() {  # cc NAME SOURCE GLD
  $X/bin/xc16-gcc -mcpu=33EP128MC504 -O1 -Wall -Wno-unused-function "$2" -o "build/$1.elf" -Wl,--script="build/$3.gld" \
    2>&1 | { grep -vE '^$|Loading file' || true; }
  $X/bin/xc16-bin2hex "build/$1.elf" -a
}
if [[ $# -gt 0 ]]; then
  n=$(basename "$1" .c); cc "$n" "$1" app; echo "ok build/$n.hex"; exit
fi
cc boot_raw boot.c boot
# Point every interrupt except the 8 CPU traps at the app's jump table.
python3 - <<'PY'
import sys
sys.path.insert(0, "../icsp-programmer")
import talon_icsp as t
w = t.load_hex("build/boot_raw.hex")
assert not [a for a in w if 0x3000 <= a < t.CONFIG_START and w[a] != t.BLANK], "loader too big"
default = w[0x14]
for slot in range(8):
    assert 0x200 <= w[4 + 2 * slot] < 0x3000 and w[4 + 2 * slot] != default, f"trap {slot} not handled"
for slot in range(8, 254):
    w[4 + 2 * slot] = 0x3008 + 4 * slot
for a in list(w):                    # save_hex writes whole groups of 4 words
    for k in range(a & ~7, (a & ~7) + 8, 2):
        w.setdefault(k, t.BLANK)
import os
if os.path.exists("build/boot.hex"): os.remove("build/boot.hex")
t.save_hex("build/boot.hex", w)
assert t.load_hex("build/boot.hex") == w
top = max(a for a in w if a < 0x3000 and w[a] != t.BLANK)
print(f"ok build/boot.hex, loader ends at {top:#x} of 0x3000")
PY
for f in apps/*.c; do n=$(basename "$f" .c); cc "$n" "$f" app; done
echo "ok apps: $(ls apps | sed 's/\.c//' | tr '\n' ' ')"
