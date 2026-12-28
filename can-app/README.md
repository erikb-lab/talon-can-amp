# Talon Amp, the app

One program, written in Rust: window, sound decoding, compression, CAN and updating the Talon.
No web server and no Python.

```bash
cargo build --release && ./target/release/talon-amp --install
```

- **Files** plays mp3, flac, ogg, m4a and wav by itself. For opus, wma and files its decoder
  cannot read, it uses ffmpeg if that is installed.
- **This PC** plays whatever is sent to the extra sound output "Talon Amp" (needs PipeWire).
- **Update amp** appears when the Talon runs another version of the amp program. The right one is
  built in (`firmware/amp.hex`). It takes a second and goes through the CAN loader, which survives
  a power cut. After changing `can-audio/amp.c`: build it, copy `can-loader/build/amp.hex` to
  `firmware/`, and build the app again.
- **Tuning** has ten bands (+-12 dB) over the curve they make, a low cut (24 dB per octave, which
  spares the cone), a high cut and loudness, which makes the quiet parts louder. A limiter keeps the
  peaks, and with them the watts, where they were. Changes are heard within a fifth of a second. Each
  speaker size keeps its own tuning, also after a restart. Double click a band to zero it.
- **Check speaker** counts for every size until the next check, or until the app is closed.
- **Battery limit** is the most the amp may draw from its supply, 1 to 30 A, roughly (+-15 %).
  Above it the Talon turns itself down.
- **Low battery:** after about a minute at 9 V or less the Talon stops, whatever the app says, and
  stays off until it sees 10 V. That suits a 3S lithium pack. It does **not** protect packs with
  more cells: a 5S tool battery ("18 V") should not go below about 15 V.
- **Log:** `~/.local/state/talon-amp/log.txt` (`talon-amp --log` prints the path).
- `--demo` runs without a Talon and without sound.

More loudness and more bass also mean more heat in the speaker, at the same watts on the slider.

`cargo test` needs gcc, ffmpeg, python3 and PipeWire. It compares the compression with
`can-audio/encoder.c` and the update image with `can-loader/canload.py`, byte for byte.

The font is Ubuntu Sans, under its own licence (`assets/UbuntuSans-LICENCE.txt`).
