# Talon SRX ICSP programmer (ESP32-C3)

Bit-bangs low-level ICSP to the Talon's dsPIC33EP128MC504, following Microchip
DS70663D ("Devices with Volatile Configuration Bits"). DS70619 is the wrong
document for this chip.

Status: works on a real Talon SRX rev 1.5 (id, dump, erase, write, verify, clock).

## Wiring

| ESP32-C3 | Talon pad |
|----------|-----------|
| GND      | GND       |
| GPIO6    | PGD       |
| GPIO7    | PGC       |
| GPIO5    | MCLR      |
| 3V3      | 3.3V      |

- Never connect the Talon's motor supply while the C3 feeds its 3.3 V rail.
  That would tie two regulators together. The motor output must be disconnected.
- The pads are GND, PGD, PGC, MCLR, 3.3V. Go by the silkscreen, not by counting pads.
- Keep the wires short (under about 15 cm).

## Use

1. `./flash.sh PORT` puts the read-only firmware on the C3.
2. `./talon_icsp.py PORT wiring` only listens. MCLR should be steadily high.
3. `./talon_icsp.py PORT id` should print `DEVID=0x1E44`. Works even if code-protected.
4. `./talon_icsp.py PORT dump old.hex` reads flash. All zeros means code-protected.

If `id` fails intermittently, add `--half-ns 2000` to slow the clock.

## Erase and write

Needs `./flash.sh PORT --write`. Erase is permanent: it destroys the CTRE
bootloader and application, and there is no bootloader image to restore.
Executive memory and User IDs are left alone.

- `./talon_icsp.py PORT erase` asks you to type ERASE.
- `./talon_icsp.py PORT flash FILE.hex` needs an erased part, then writes and verifies.

- `./talon_icsp.py PORT clock` times the crystal while `clock-test/clock_test.hex`
  is running. Measured: 10 MHz.

`flash` refuses a hex file without config words. A bulk erase sets them all to
ones: watchdog on, FRC oscillator with divide-by-N.

## Tests

`test/run.sh` runs the protocol code against a strict simulated dsPIC, checks
that known-bad variants are rejected, tests the PC tool, and compares every
opcode with XC16's assembler.
