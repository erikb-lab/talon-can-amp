# CAN loader

Loads programs over CAN so the case can stay closed.

    ./build.sh                          loader and test programs, into build/
    ./build.sh my_app.c                 one more program; start from apps/blink.c
    ./canload.py up                     adapter on, 1 Mbit/s (after plugging it in)
    ./canload.py status
    ./canload.py load build/blink.hex   replace the program and start it
    ./canload.py rescue build/blink.hex then power cycle: for a program that ignores CAN

Alternating LEDs mean the loader is active. Rules for programs are at the top of `app.h`.
The loader itself (`build/boot.hex`) can only be replaced over ICSP with the case open.

## Ways back in

1. A running program hands over by itself when `canload.py` calls.
2. The loader listens for 0.5 s after power-up, and `rescue` catches that.
3. Holding the button while powering up always stops in the loader.
4. A program that crashes or hangs three times in a row is stopped.

## How it works

| Program memory | Contents | Erased by an update |
|----------------|----------|---------------------|
| 0x00000-0x001FF | reset vector, interrupt vectors | never |
| 0x00200-0x02FFF | loader | never |
| 0x03000-0x03007 | program header: magic, length, CRC-32 | yes, written last |
| 0x03008-0x033FF | jump table, one GOTO per interrupt | yes |
| 0x03400-0x14FFF | program | yes |
| 0x15000-0x157FF | config words | never |

The interrupt vectors never change: they point into the jump table, which `canload.py`
builds from a normal hex file. CPU traps go to the loader and count as a crash.

An update erases the header first and writes it last, after the whole program passed its
CRC. A power cut in between leaves a program that is marked invalid, never a half-written
one that runs. Pages are sent, checked, written and read back one at a time.

## Tests

- `test/test_loader.py`: the real update code (`core.h`) on a simulated chip, with lost and
  corrupted frames and a power cut at every flash operation. No hardware.
- `test/test_canbus.py`: the adapter's own warnings are not taken for messages. No hardware.
- `test/hw_flood.py`: bursts of traffic. It found the receive queue bug described in `board.h`.
- `test/hw_abuse.py`: resets the chip in the middle of updates. Needs the ESP32-C3 attached.
- `test/hw_power.py`: you pull the power during updates.

Passed on the real controller: good, hanging, crashing and CAN-ignoring programs; button
rescue; power cycle rescue; 12 updates interrupted by a reset; 2 by real power cuts; 20
updates in a row; bursts.
