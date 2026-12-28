//! The PC side of codec.h: 7 samples in one 8-byte CAN frame. Gives the same bytes as encoder.c.

pub const SAMPLES: usize = 7;
const K: [(i32, i32); 4] = [(0, 0), (60, 0), (122, -60), (115, -52)];
const SHIFTS: u32 = 10;

#[derive(Clone, Copy, Default)]
pub struct Codec {
    p1: i32,
    p2: i32,
    last: (usize, u32),
}

impl Codec {
    fn predict(&self, p: usize) -> i32 {
        (self.p1 * K[p].0 + self.p2 * K[p].1) >> 6
    }

    #[cfg(test)]
    fn step(&mut self, p: usize, shift: u32, r: i32) -> i32 {
        let v = (self.predict(p) + (r << shift)).clamp(-32768, 32767);
        self.p2 = self.p1;
        self.p1 = v;
        v
    }

    /// The error of one variant, or None as soon as it is `limit` or more.
    fn attempt(&self, input: &[i16; SAMPLES], p: usize, s: u32, limit: i64) -> Option<(i64, Codec, [u8; 8])> {
        let (mut c, mut f, mut e) = (*self, [0u8; 8], 0i64);
        f[0] = p as u8 * 16 + s as u8;
        let round = if s > 0 { 1 << (s - 1) } else { 0 };
        for (i, &x) in input.iter().enumerate() {
            let guess = c.predict(p);
            let r = ((x as i32 - guess + round) >> s).clamp(-128, 127);
            f[i + 1] = r as i8 as u8;
            let v = (guess + (r << s)).clamp(-32768, 32767);
            (c.p2, c.p1) = (c.p1, v);
            let d = (x as i32 - v) as i64;
            e += d * d;
            if e >= limit {
                return None;
            }
        }
        Some((e, c, f))
    }

    /// Tries every predictor and step size, and keeps the one closest to the sound. Sound changes
    /// slowly, so the last winner sets a limit that most others exceed at once.
    pub fn encode(&mut self, input: &[i16; SAMPLES]) -> [u8; 8] {
        let (p, s) = self.last;
        let mut best = self.attempt(input, p, s, i64::MAX).unwrap();
        best.0 += 1; // so that of equals the first in line still wins, as in encoder.c
        for p in 0..K.len() {
            for s in 0..SHIFTS {
                if let Some(b) = self.attempt(input, p, s, best.0) {
                    best = b;
                }
            }
        }
        *self = best.1;
        self.last = ((best.2[0] >> 4) as usize, (best.2[0] & 15) as u32);
        best.2
    }

    #[cfg(test)]
    pub fn decode(&mut self, f: &[u8; 8]) -> [i16; SAMPLES] {
        std::array::from_fn(|i| self.step((f[0] >> 4 & 3) as usize, (f[0] & 15) as u32, f[i + 1] as i8 as i32) as i16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn noise(n: usize) -> Vec<i16> {
        let mut seed = 12345u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let t = i as f64 / 40000.0;
                let loud = if (i / 7000) % 3 == 0 { 32767.0 } else { 3000.0 };
                let v = (t * 440.0 * 6.283).sin() * 0.7 + (t * 9000.0 * 6.283).sin() * 0.4;
                (v * loud + (seed >> 16) as f64 / 65536.0 * 900.0 - 450.0).clamp(-32768.0, 32767.0) as i16
            })
            .collect()
    }

    #[test]
    fn same_bytes_as_the_c_encoder() {
        let dir = std::env::temp_dir().join(format!("talon-codec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (main, exe) = (dir.join("m.c"), dir.join("m"));
        let audio = concat!(env!("CARGO_MANIFEST_DIR"), "/../can-audio");
        std::fs::write(&main, format!("#include <stdio.h>\n#include \"{audio}/encoder.c\"\nint main(void) {{ int16_t s[2] = {{0}}, in[7]; uint8_t out[8]; while (fread(in, 2, 7, stdin) == 7) {{ encode(s, in, out, 1); fwrite(out, 1, 8, stdout); }} }}")).unwrap();
        assert!(Command::new("gcc").args(["-O2", "-o"]).arg(&exe).arg(&main).status().unwrap().success());
        let sound = noise(70_000);
        let mut child = Command::new(&exe).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let raw: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        let feed = std::thread::spawn(move || pipe.write_all(&raw).unwrap());
        let theirs = child.wait_with_output().unwrap().stdout;
        feed.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut c = Codec::default();
        let ours: Vec<u8> = sound.chunks_exact(7).flat_map(|f| c.encode(f.try_into().unwrap())).collect();
        assert_eq!(ours.len(), 80_000);
        assert!(ours == theirs, "bytes differ");
    }

    #[test]
    fn decoder_follows() {
        let (mut enc, mut dec) = (Codec::default(), Codec::default());
        let t = std::time::Instant::now();
        let sound = noise(280_000);
        let (mut e, mut p) = (0f64, 0f64);
        for f in sound.chunks_exact(7) {
            let back = dec.decode(&enc.encode(f.try_into().unwrap()));
            for (a, b) in f.iter().zip(back) {
                e += (*a as f64 - b as f64).powi(2);
                p += (*a as f64).powi(2);
            }
        }
        println!("7 s of sound in {:?}, {:.0} dB", t.elapsed(), 10.0 * (p / e).log10());
        assert!(p / e > 1000.0);
    }
}
