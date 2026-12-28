# Talon CAN amp

Turns a CTRE Talon SRX motor controller into a class-D speaker amplifier that plays
music over CAN, with its own firmware and its own CAN bootloader.

First song played on it: Crab Rave.

> **This permanently erases the original firmware.** There is no way back: the original
> cannot be read out or restored. The controller will never drive a motor or work with
> robot software again. Use one you can give up.
>
> **Never use a modified controller in FRC or any other competition.** Altered motor
> controllers are not legal there, and this one has no motor safety features at all.

Not affiliated with, endorsed by or supported by Cross The Road Electronics. "Talon SRX"
is used only to say what hardware this runs on. No CTRE firmware or code is included.

## Status

Works on **one** Talon SRX, hardware rev 1.5. Other revisions may use other pins: check
[PINS.md](PINS.md) before powering anything. Clean tone and music at low volume are
confirmed by ear. Long sessions and high power are not tested. Nothing here has been
measured with audio equipment.

## Safety

- **Speaker:** the firmware allows up to 60 W into 6 ohm, chosen for a speaker rated 80 W.
  Set `MAX_PEAK_MV` in `can-audio/dsp.h` for yours *before* connecting it. A small speaker
  is destroyed in moments. A lower impedance gets more power at the same setting.
- **Shorts:** this board can deliver 60 A. Put a fuse in the supply (5 A is plenty) and keep
  the two output wires apart. The firmware's current limit is only a coarse backstop.
- **Output wires:** connect a speaker and nothing else. Neither wire is ground.
- **Supply:** stay at 24 V or below, and check the actual voltage and polarity with a meter before
  you connect it. Do not trust the label: the controller is rated for 28 V at most.
- **USB-C trigger boards make a poor supply.** With one at 20 V the sound dropped out, and the
  voltage sagged by about 1 V as soon as the amp switched on, even in silence. A 3S LiPo
  stayed steady. If the sound cuts out, suspect the supply first: the app and
  `canplay.py info` show its voltage.
- **While programming over ICSP:** never connect the motor supply while the ESP32 feeds the
  3.3 V pad.
- 0.1 W was already loud. Start there. The app also limits itself to 5 W until you pick a
  bigger speaker size.

## Parts

| Folder | What it is |
|--------|------------|
| [icsp-programmer](icsp-programmer/README.md) | An ESP32-C3 as programmer, used once with the case open |
| [can-loader](can-loader/README.md) | Bootloader: replaces programs over CAN, survives power cuts and broken programs |
| [can-audio](can-audio/README.md) | The amplifier, and a command line player |
| [can-app](can-app/README.md) | **Talon Amp**, the player: one Rust app for Linux and Android that also updates the amplifier |
| [PINS.md](PINS.md) | What each pin does, and how it was found |

## You need

- a Talon SRX and a way to solder to its five programming pads
- an ESP32-C3 board, and `arduino-cli` with the esp32 core
- a USB-CAN adapter that Linux shows as `can0`, 1 Mbit/s
- a fused supply, 7 to 24 V
- Linux, Microchip XC16 v2.10 in `/opt/microchip/xc16`, Python 3 with `python-can` and
  `pyserial`, `numpy` (tests only), `ffmpeg`, `gcc`, and `pactl` (PipeWire or PulseAudio) for the live output
- for the app: Rust, and the PipeWire and clang development files

## Steps

1. Build and test on the PC:
   `icsp-programmer/test/run.sh`, `can-loader/build.sh`, `can-loader/test/test_loader.py`
2. Open the case, wire up the ESP32-C3 and check it: see [icsp-programmer](icsp-programmer/README.md).
3. Erase, then `./talon_icsp.py PORT flash ../can-loader/build/boot.hex`. **This is the point of no return.**
4. Take the 3.3 V wire off the ESP32-C3. Connect CAN and the supply.
   `can-loader/canload.py up`, then `can-loader/canload.py status`.
5. Prove that you can recover before closing the case: load `build/deaf.hex`, a program that
   ignores CAN, and get back in both by power cycling (`rescue`) and with the button.
6. `can-loader/build.sh ../can-audio/amp.c`, then `can-loader/canload.py load can-loader/build/amp.hex`.
7. `can-audio/canplay.py info` makes no sound. Then `can-audio/canplay.py tone 200 --watts 0.1`.
8. In `can-app`: `cargo build --release && ./target/release/talon-amp --install`. Add `--demo` instead of
   `--install` to try it without any hardware.
   For a phone: [download the app](https://github.com/erikb-lab/talon-can-amp/releases/latest), or build it: see
   [can-app](can-app/README.md#android).

## Thanks

[Digilent's DMC60 source](https://github.com/Digilent/dmc-60) (MIT), for a related controller
with the same microcontroller, helped to understand this kind of board. Its pinout turned out
to be different. No code is copied from it.

## License

[MIT](LICENSE)
