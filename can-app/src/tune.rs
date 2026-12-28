//! Shapes the sound on its way to the Talon: low cut, high cut, ten bands, loudness, limiter.
use crate::can::RATE;
use std::collections::VecDeque;
use std::f64::consts::PI;

pub const BANDS: [f32; 10] = [31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const MOST_DB: f32 = 12.0;
pub const LOW: (f32, f32) = (10.0, 200.0);
pub const HIGH: (f32, f32) = (60.0, 18000.0); // at the top: no high cut

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tuning {
    pub low: f32,
    pub high: f32,
    pub bands: [f32; 10],
    /// dB into the limiter: the quiet parts get louder, the peaks do not.
    pub punch: f32,
}

impl Tuning {
    pub const fn new(low: f32, high: f32) -> Tuning {
        Tuning { low, high, bands: [0.0; 10], punch: 0.0 }
    }
    pub fn sane(mut self) -> Tuning {
        self.low = self.low.clamp(LOW.0, LOW.1);
        self.high = self.high.clamp(HIGH.0, HIGH.1);
        self.bands = self.bands.map(|b| b.clamp(-MOST_DB, MOST_DB));
        self.punch = self.punch.clamp(0.0, MOST_DB);
        self
    }
    fn filters(&self) -> [Coefs; 14] {
        // Two second order parts make a fourth order Butterworth: 24 dB per octave, -3 dB at the cut.
        let (a, b) = (0.5412, 1.3066);
        let mut f = [Coefs::NONE; 14];
        (f[0], f[1]) = (Coefs::cut(true, self.low, a), Coefs::cut(true, self.low, b));
        // Never taken out, which would click: towards the top it moves up to 19.5 kHz, where it does nothing.
        let high = self.high + (self.high - 15000.0).max(0.0) * 0.5;
        (f[2], f[3]) = (Coefs::cut(false, high, a), Coefs::cut(false, high, b));
        for (i, (hz, db)) in BANDS.iter().zip(self.bands).enumerate() {
            if db != 0.0 {
                f[4 + i] = Coefs::bell(*hz, db);
            }
        }
        f
    }
    /// The change in loudness at these pitches, without the limiter.
    pub fn curve(&self, hz: impl Iterator<Item = f32>) -> Vec<f32> {
        let f = self.filters();
        hz.map(|hz| f.iter().map(|c| c.db(hz)).sum()).collect()
    }
    /// A small step towards another tuning, so that a change does not click.
    fn towards(&mut self, goal: &Tuning) {
        let line = |v: &mut f32, to: f32| *v += (to - *v).clamp(-0.06, 0.06);
        let ratio = |v: &mut f32, to: f32| *v = if (to / *v).ln().abs() < 0.004 { to } else { *v * (to / *v).clamp(0.996, 1.004) };
        ratio(&mut self.low, goal.low);
        ratio(&mut self.high, goal.high);
        line(&mut self.punch, goal.punch);
        for (v, to) in self.bands.iter_mut().zip(goal.bands) {
            line(v, to);
        }
    }
}

#[derive(Clone, Copy)]
struct Coefs {
    b: [f64; 3],
    a: [f64; 2],
}

impl Coefs {
    const NONE: Coefs = Coefs { b: [1.0, 0.0, 0.0], a: [0.0; 2] };

    fn cut(low: bool, hz: f32, q: f64) -> Coefs {
        let w = 2.0 * PI * hz as f64 / RATE as f64;
        let (alpha, c) = (w.sin() / 2.0 / q, w.cos());
        let (a0, m) = (1.0 + alpha, if low { -(1.0 + c) } else { 1.0 - c });
        let side = m.abs() / 2.0 / a0;
        Coefs { b: [side, m / a0, side], a: [-2.0 * c / a0, (1.0 - alpha) / a0] }
    }
    fn bell(hz: f32, db: f32) -> Coefs {
        let w = 2.0 * PI * hz as f64 / RATE as f64;
        let (g, alpha, c) = (10f64.powf(db as f64 / 40.0), w.sin() / 2.0 / 1.2, w.cos());
        let a0 = 1.0 + alpha / g;
        Coefs { b: [(1.0 + alpha * g) / a0, -2.0 * c / a0, (1.0 - alpha * g) / a0], a: [-2.0 * c / a0, (1.0 - alpha / g) / a0] }
    }
    fn db(&self, hz: f32) -> f32 {
        let w = 2.0 * PI * hz as f64 / RATE as f64;
        let size = |k: [f64; 3]| {
            let (re, im) = (k[0] + k[1] * w.cos() + k[2] * (2.0 * w).cos(), k[1] * w.sin() + k[2] * (2.0 * w).sin());
            re * re + im * im
        };
        (10.0 * (size(self.b).max(1e-30) / size([1.0, self.a[0], self.a[1]])).log10()) as f32
    }
}

const AHEAD: usize = 80; // 2 ms

/// Keeps every peak within full scale, by turning down smoothly just before it comes.
struct Limiter {
    late: VecDeque<f64>,
    low: VecDeque<(u64, f64)>, // smallest gains wanted lately, rising
    env: f64,
    past: VecDeque<f64>,
    sum: f64,
    n: u64,
}

impl Limiter {
    fn new() -> Limiter {
        Limiter { late: vec![0.0; AHEAD - 1].into(), low: VecDeque::new(), env: 1.0, past: vec![1.0; AHEAD].into(), sum: AHEAD as f64, n: 0 }
    }
    fn run(&mut self, x: f64) -> f64 {
        let want = if x.abs() > 1.0 { 1.0 / x.abs() } else { 1.0 };
        while self.low.back().is_some_and(|l| l.1 >= want) {
            self.low.pop_back();
        }
        self.low.push_back((self.n, want));
        while self.low[0].0 + (AHEAD as u64) <= self.n {
            self.low.pop_front();
        }
        self.n += 1;
        // Down at once, back up in about 0.2 s; the average over 2 ms then makes "at once" a slope.
        let back = 1.0 - (1.0 - self.env) * (1.0 - 1.0 / (0.08 * RATE as f64));
        self.env = self.low[0].1.min(if back > 0.99999 { 1.0 } else { back });
        self.past.push_back(self.env);
        self.sum += self.env - self.past.pop_front().unwrap();
        if self.n % 40000 == 0 {
            self.sum = self.past.iter().sum(); // no slow build-up of rounding errors
        }
        self.late.push_back(x);
        self.late.pop_front().unwrap() * (self.sum / AHEAD as f64).min(1.0)
    }
}

fn gain(db: f32) -> f64 {
    10f64.powf(db as f64 / 20.0)
}

pub struct Tuner {
    now: Tuning,
    pub goal: Tuning,
    coefs: [Coefs; 14],
    /// The last two samples before each filter and after the last. Coefficients can change under
    /// these without a jump, which other filter forms do not allow.
    past: [[f64; 2]; 15],
    gain: f64,
    limiter: Limiter,
    count: usize,
}

impl Tuner {
    pub fn new(t: Tuning) -> Tuner {
        Tuner { now: t, goal: t, coefs: t.filters(), past: [[0.0; 2]; 15], gain: gain(t.punch), limiter: Limiter::new(), count: 0 }
    }
    /// As many samples out as in; they come out AHEAD - 1 later.
    pub fn run(&mut self, input: &[f32], out: &mut Vec<i16>) {
        let to = gain(self.goal.punch);
        for x in input {
            if self.count % 16 == 0 && self.now != self.goal {
                self.now.towards(&self.goal);
                self.coefs = self.now.filters();
            }
            self.count += 1;
            let mut v = *x as f64;
            for (i, c) in self.coefs.iter().enumerate() {
                let (x, y) = (self.past[i], self.past[i + 1]);
                let new = c.b[0] * v + c.b[1] * x[0] + c.b[2] * x[1] - c.a[0] * y[0] - c.a[1] * y[1];
                self.past[i] = [v, x[0]];
                v = new;
            }
            self.past[14] = [v, self.past[14][0]];
            self.gain += (to - self.gain).clamp(-0.0005, 0.0005) * (0.1 + self.gain);
            out.push((self.limiter.run(v * self.gain) * 32767.0).round().clamp(-32767.0, 32767.0) as i16);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, level: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| level * (2.0 * PI * hz as f64 * i as f64 / RATE as f64).sin() as f32).collect()
    }
    fn rms(v: &[i16]) -> f64 {
        (v.iter().map(|x| (*x as f64 / 32767.0).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    }

    /// What comes out is what the curve in the window shows.
    #[test]
    fn sound_follows_the_curve() {
        let mut t = Tuning::new(40.0, 8000.0);
        t.bands = [6.0, -4.0, 0.0, 3.0, 0.0, -12.0, 0.0, 5.0, 0.0, 0.0];
        for hz in [20.0, 31.25, 40.0, 62.5, 250.0, 1000.0, 1400.0, 4000.0, 8000.0, 12000.0] {
            let mut out = vec![];
            Tuner::new(t).run(&tone(hz, 0.2, 80000), &mut out);
            let got = 20.0 * (rms(&out[40000..]) * 2f64.sqrt() / 0.2).log10();
            let want = t.curve([hz].into_iter())[0] as f64;
            assert!((got - want).abs() < 0.1, "{hz} Hz: {got:.2} dB, curve says {want:.2}");
        }
        let c = Tuning::new(40.0, HIGH.1).curve([20.0, 40.0, 1000.0].into_iter());
        assert!((c[0] + 24.1).abs() < 0.3 && (c[1] + 3.0).abs() < 0.1 && c[2].abs() < 0.01, "{c:?}");
        let c = Tuning::new(10.0, HIGH.1).curve([17900.0].into_iter());
        assert!(c[0].abs() < 0.1, "off is off: {c:?}");
    }

    #[test]
    fn peaks_never_pass_and_quiet_gets_louder() {
        let mut t = Tuning::new(10.0, HIGH.1);
        (t.bands[1], t.punch) = (12.0, 12.0);
        let mut sound = tone(62.5, 0.02, 40000);
        sound.extend(tone(62.5, 1.0, 40000));
        sound.extend(tone(3000.0, 1.0, 4000));
        let mut out = vec![];
        let mut tuner = Tuner::new(t);
        tuner.run(&sound, &mut out);
        assert_eq!(out.len(), sound.len());
        let quiet = 20.0 * (rms(&out[20000..39000]) * 2f64.sqrt() / 0.02).log10();
        assert!((quiet - 24.0).abs() < 0.2, "{quiet}");
        // The limiter works by gain, so a loud tone stays a tone: near full scale, without flat tops.
        let loud = &out[60000..79000];
        let peak = loud.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!(peak <= 32767 && peak > 30000, "{peak}");
        assert!(loud.windows(6).all(|w| w.iter().any(|v| v.unsigned_abs() < 32760)), "flat tops");
        assert!((rms(loud) * 2f64.sqrt()) > 0.9);
    }

    #[test]
    fn untouched_sound_stays_exact() {
        let sound = tone(1000.0, 0.99, 20000);
        let (mut l, mut worst) = (Limiter::new(), 0f64);
        let out: Vec<f64> = sound.iter().map(|x| l.run(*x as f64)).collect();
        for (a, b) in sound.iter().zip(&out[AHEAD - 1..]) {
            worst = worst.max((*a as f64 - b).abs());
        }
        assert!(worst < 1e-9, "{worst}");
    }

    /// Turning every knob from one end to the other while a tone plays: no jumps.
    #[test]
    fn changes_do_not_click() {
        let steps = |goal: Option<Tuning>| {
            let mut t = Tuner::new(Tuning::new(10.0, HIGH.1));
            let (mut out, sound) = (vec![], tone(400.0, 0.2, 80000));
            t.run(&sound[..40000], &mut out);
            t.goal = goal.unwrap_or(t.goal);
            t.run(&sound[40000..], &mut out);
            out[30000..].windows(3).map(|w| (w[0] as i32 - 2 * w[1] as i32 + w[2] as i32).abs()).max().unwrap()
        };
        let calm = steps(None);
        let mut far = Tuning::new(200.0, 1000.0);
        (far.bands, far.punch) = ([6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0], 3.0);
        let flat = Tuning::new(10.0, HIGH.1);
        let mut all = vec![("everything", far), ("low", Tuning { low: 200.0, ..flat }), ("high", Tuning { high: 1000.0, ..flat }), ("punch", Tuning { punch: 12.0, ..flat })];
        for i in 0..10 {
            let mut t = flat;
            t.bands[i] = 12.0;
            all.push(("band", t));
        }
        let mut worst = 0;
        for (name, t) in all {
            let moved = steps(Some(t));
            println!("{name}: {moved} against {calm}");
            worst = worst.max(moved);
        }
        assert!(worst < calm * 6, "clicks: {worst} against {calm}");
        let t = std::time::Instant::now();
        let mut out = vec![];
        Tuner::new(far).run(&tone(100.0, 0.5, 400_000), &mut out);
        println!("10 s of sound in {:?}", t.elapsed());
    }

    #[test]
    fn nonsense_is_put_in_range() {
        let t = Tuning { low: 0.0, high: 1e9, bands: [99.0; 10], punch: -5.0 }.sane();
        assert_eq!(t, Tuning { low: 10.0, high: 18000.0, bands: [12.0; 10], punch: 0.0 });
    }
}
