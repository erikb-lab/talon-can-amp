# Music over CAN

`amp.c` runs on the controller (loaded with [../can-loader](../can-loader/README.md)) and
plays 40 kHz mono sound from the bus. `canplay.py` and `gui.py` send them.

    ../can-loader/build.sh ../can-audio/amp.c
    ../can-loader/canload.py load ../can-loader/build/amp.hex
    ./canplay.py info                   supply voltage and state, no sound
    ./canplay.py tone 200
    ./canplay.py play song.mp3
    ./canplay.py live                   plays what is sent to the "Talon Amp" output
    ./gui.py                            the same in a window; --demo needs no hardware

While `gui.py` or `live` runs, the PC has an extra sound output called "Talon Amp".
In the window, Space plays and pauses, Esc stops.

- `--watts` is peak sine power into 6 ohm, default 0.1.
- The controller limits it to 60 W itself (`MAX_PEAK_MV` in `dsp.h`), using the supply
  voltage it measures. **Set this for your speaker.** 60 W here is 90 W into 4 ohm.
- The supply limits it first: about 11 W on a full 3S LiPo and 40 W at 24 V, undistorted.
- Dropouts with no gaps counted point to the supply, not the bus. A USB-C trigger board at
  20 V caused them; a 3S LiPo did not.
- If data stops, the sound glides to silence and the outputs switch off after 0.3 s.
- Heat: above 70 C the amp turns itself down, to a quarter of the voltage at 85 C, and it switches
  off at 90 C until it is back under 75 C. The sensor (RC1) sits on the board and its scale is an
  educated guess: 28 C cold, about 41 C when the case felt warm. The MOSFETs are hotter than that.
  Written and tested on the PC, never yet reached on the real board.
- The current trip is a coarse backstop (about 8 A, 15 A for a sub). It does not replace a fuse.
- Audio uses most of a 1 Mbit/s bus. Give it a bus of its own.
- The window is served only to this PC, on 127.0.0.1.

`test/test_audio.py` runs the real sample code and player on the PC. `test/test_gui.py`
drives the window's server with a simulated controller.

## How hard to push a speaker

- In the window, pick a size: small 5 W (the default), medium 20 W, big 60 W. That is the most
  the slider gives. Go by the speaker's own rating, and lower if it sounds strained.
- "Check speaker" (`canplay.py check`) measures its resistance in about 3 s, almost silently, so
  that the watts are roughly right for that speaker. It notices when nothing is connected. It
  cannot know how much power a speaker survives.
- The three sizes cut the bass below 40 Hz. **Full range** (`--full`) keeps everything down to
  20 Hz, for speakers that can take it; it starts at 0.1 W. Deep bass moves the cone far: back
  off if it knocks or clacks.
- **Sub** plays only 20 to 120 Hz and starts at 0.1 W. The current trip goes from about 8 A to
  about 15 A (+-15 %), meant to stay below a battery pack that cuts off at 20 A. Until you run
  the check it assumes 2 ohm. A 3S LiPo gives about 33 W into 2 ohm. On the command line: `--sub`.
  Not tried with a real subwoofer yet, and nobody has checked how hot the board gets.
- Never use Sub on a small speaker: the deep bass can tear it, even at low power.
- Rough: 10-15 %, calibrated on one controller with three speaker setups at 12 V. It runs on 9
  to 26 V, but above 12 V it has only been simulated. See [PLAN_ohms.md](PLAN_ohms.md). Without a check, 6 ohm is assumed; on the
  command line pass `--ohms`.

## Sound path

- The PWM switches at 20 kHz but takes a new duty for each half of the pulse, so the sample
  rate is 40 kHz. `test/hw_double.py` checks this on the chip, and the dead time with it,
  without waking the gate driver. Chips older than revision A8 may not support it (erratum 24).
- `codec.h` packs 7 samples into each CAN frame: 5,714 frames/s, about two thirds of a
  1 Mbit/s bus. Its noise is about 50 dB below the sound or better, and quiet parts are exact.
  `canplay.py` compiles `encoder.c` with gcc on first use.
- `--khz` (or the buttons in the window) sets the highest pitch, 18 by default. Lower it if the top
  end bothers you.
