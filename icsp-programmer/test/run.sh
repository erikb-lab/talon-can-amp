#!/bin/bash
# Host tests: no hardware needed.
set -uo pipefail
cd "$(dirname "$0")" || exit 1
OUT=$(mktemp -d "${TMPDIR:-/tmp}/icsp-test.XXXX") || exit 1
trap 'rm -rf "$OUT"' EXIT
CXX="g++ -std=c++17 -Wall -Wextra -O1"

echo "== simulated target"
$CXX sim_test.cpp -o "$OUT/sim" && "$OUT/sim" || exit 1

echo "== mutations the simulator must reject"
mkdir -p "$OUT/m/test" && cp sim_test.cpp "$OUT/m/test/"
mutate() {
  sed "$2" ../icsp.h > "$OUT/m/icsp.h"
  cmp -s ../icsp.h "$OUT/m/icsp.h" && { echo "FAIL mutation did not apply: $1"; exit 1; }
  $CXX "$OUT/m/test/sim_test.cpp" -o "$OUT/m/sim" 2>/dev/null || { echo "FAIL no build: $1"; exit 1; }
  if timeout 60 "$OUT/m/sim" >"$OUT/m/log"; then echo "FAIL not caught: $1"; exit 1; fi
  echo "ok caught: $1 ($(tail -1 "$OUT/m/log" | grep -oE '[^ ]*(CHECK|[!A-Za-z(].*)$' | tail -1))"
}
mutate "DS70619 erase 0x400E" 's/0x2400DA/0x2400EA/'
mutate "DS70619 row write 0x4002" 's/0x24001A/0x24002A/'
mutate "DS70619 P7 of 25 ms" 's/P7_US = 60000/P7_US = 25000/'
mutate "wrong key" 's/0x4D434851/0x4D434850/'
mutate "4 NOPs after table read" 's/nop(5)/nop(4)/'
mutate "no 5 extra entry clocks" 's/i < 5; i++/i < 0; i++/'

echo "== PC tool"
python3 test_host.py || exit 1

echo "== opcodes against XC16"
AS=$(ls /opt/microchip/xc16/*/bin/xc16-as 2>/dev/null | tail -1)
if [[ -z "$AS" ]]; then echo "SKIPPED: XC16 not installed"; exit 0; fi
{
  # SFR addresses from p33EP128MC504.gld; VISI from DS70663D Table 4-1.
  printf '.equ TBLPAG,0x54\n.equ NVMCON,0x728\n.equ NVMADR,0x72A\n.equ NVMADRU,0x72C\n.equ NVMKEY,0x72E\n.equ VISI,0xF88\n.text\n'
  sed -n 's/.*; *\/\/ asm: \(.*\)/\1/p' ../icsp.h
} > "$OUT/ops.s"
"$AS" -processor=33EP128MC504 "$OUT/ops.s" -o "$OUT/ops.o" || exit 1
# GOTO is two words; drop its second one.
"${AS%as}objdump" -d "$OUT/ops.o" | awk '/^ *[0-9a-f]+:/' > "$OUT/dis"
sed -n 's/.*= 0x\([0-9A-F]*\);.*asm: \(.*\)/\1 \2/p' ../icsp.h > "$OUT/want"
python3 - "$OUT/dis" "$OUT/want" <<'PY'
import re, sys
words = [int("".join(reversed(m.group(1).split())), 16)
         for l in open(sys.argv[1]) if (m := re.match(r"\s*[0-9a-f]+:\s+((?:[0-9a-f]{2} ){3})", l))]
want = [(int(l.split()[0], 16), l.split(None, 1)[1].strip()) for l in open(sys.argv[2])]
got = iter(words)
bad = 0
for op, asm in want:
    w = next(got)
    if asm.startswith("goto"):  # the linker fills in the address
        next(got)
        w |= int(asm.split()[1], 16)
    if w != op: bad += 1; print(f"FAIL {asm}: icsp.h {op:06X}, XC16 {w:06X}")
assert not list(got), "leftover words"
print(f"ok {len(want) - bad}/{len(want)} opcodes match")
sys.exit(bad > 0)
PY
