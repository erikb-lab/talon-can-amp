#!/bin/bash
# Build and flash the ICSP programmer onto the ESP32-C3.
#
#   ./flash.sh PORT            read-only firmware (wiring, id, dump)
#   ./flash.sh PORT --write    also includes erase and write
#
# Replaces whatever firmware is on the C3. Refuses any other chip. Safe to rerun.
set -uo pipefail
PORT="${1:-}"
MODE="${2:-}"
if [[ ! -e "$PORT" || ( -n "$MODE" && "$MODE" != "--write" ) ]]; then
  echo "usage: $0 PORT [--write]"
  echo "ports now: $(ls /dev/ttyACM* /dev/ttyUSB* 2>/dev/null | tr '\n' ' ')"
  exit 1
fi
cd "$(dirname "$0")" || exit 1
ALLOW=0; [[ "$MODE" == "--write" ]] && ALLOW=1
BUILD="${XDG_CACHE_HOME:-$HOME/.cache}/icsp-build-$ALLOW"
FQBN=esp32:esp32:esp32c3:CDCOnBoot=cdc

echo "== 1/3 checking that $PORT is an ESP32-C3"
# The esptool that ships with the Arduino core; the one on PATH may be broken.
ESPTOOL=$(ls -d "$HOME"/.arduino15/packages/esp32/tools/esptool_py/*/esptool 2>/dev/null | tail -1)
[[ -x "$ESPTOOL" ]] || { echo "error: Arduino esp32 core's esptool not found"; exit 2; }
CHIP=$("$ESPTOOL" --port "$PORT" chip-id 2>&1)
if ! grep -q "ESP32-C3" <<<"$CHIP"; then
  echo "$CHIP" | tail -5
  echo "error: not an ESP32-C3, or the port is busy. Nothing flashed."
  exit 2
fi

echo "== 2/3 building (erase/write compiled in: $ALLOW)"
arduino-cli compile --fqbn "$FQBN" --build-path "$BUILD" \
  --build-property "compiler.cpp.extra_flags=-DICSP_ALLOW_WRITE=$ALLOW" . || exit 3

echo "== 3/3 flashing"
arduino-cli upload --fqbn "$FQBN" --port "$PORT" --input-dir "$BUILD" . || exit 4

echo
echo "Done. Next, with the Talon wired: ./talon_icsp.py $PORT wiring"
