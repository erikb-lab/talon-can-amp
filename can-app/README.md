# Talon Amp, the app

One program, written in Rust: window, sound decoding, compression, CAN and updating the Talon.
No web server and no Python. The same app runs on Linux and on Android: plug the CAN adapter into
whichever you like, neither needs the other.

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

## Android

Android 10 or later, a phone with USB host (OTG), and a gs_usb adapter (canable, candleLight).

**[Download talon-amp.apk](https://github.com/erikb-lab/talon-can-amp/releases/latest/download/talon-amp.apk)**
for 64-bit ARM phones and open it on the phone; Android asks whether that source may install apps.
The Talon needs the loader from this project first.

Or build it:

```bash
rustup target add aarch64-linux-android
./android/build.sh --install
```

- The app drives the adapter itself (`src/usb.rs`); Android asks once whether it may.
- **This phone** plays what other apps play, after Android asks. The phone still plays it too, so turn
  its own volume down. Apps can forbid it, and Spotify does.
- Music goes on with the screen off; the notification has a Stop button. Swiping the app away stops it.
- Sliders follow the finger's movement instead of jumping to it, so a stray touch does not turn it up.
- Android's own decoders read what the built-in ones cannot, such as opus.

What differs between systems is in `src/platform`, `src/usb.rs` and `android/`; all else is shared.

## Tests

`cargo test` needs gcc, ffmpeg, python3 and PipeWire. It compares the compression with
`can-audio/encoder.c` and the update image with `can-loader/canload.py`, byte for byte.

The font is Ubuntu Sans, under its own licence (`assets/UbuntuSans-LICENCE.txt`).
