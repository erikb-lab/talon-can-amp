//! Where the sound comes from, and its way to 40 kHz mono: files, this PC's Talon Amp output, tones.
use crate::can::RATE;
use pipewire as pw;
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo, TrackType, probe::Hint};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::StandardTag;
use symphonia::core::units::Time;

/// Turns any rate into 40 kHz with a windowed sinc, flat up to `khz`.
struct Resampler {
    up: usize,
    down: usize,
    taps: usize,
    table: Vec<f32>, // up * taps
    past: Vec<f32>,
    phase: usize,
}

fn bessel(x: f64) -> f64 {
    let (mut sum, mut t, mut k) = (1.0, 1.0, 1.0);
    while t > sum * 1e-12 {
        t *= (x / 2.0 / k) * (x / 2.0 / k);
        sum += t;
        k += 1.0;
    }
    sum
}

impl Resampler {
    fn new(rate: u32, khz: f32) -> Resampler {
        let gcd = |mut a: usize, mut b: usize| {
            while b > 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let (rate, out) = (rate.max(1000) as usize, RATE as usize);
        let g = gcd(rate, out);
        let (up, down) = (out / g, rate / g);
        // The slope is about 2 kHz wide and ends below 20 kHz, half the output rate.
        let taps = (rate * 128 / 48000).max(32) / 2 * 2;
        let edge = (khz as f64 * 1000.0 + 950.0).min(rate as f64 * 0.48) / rate as f64;
        let mut table = vec![0f32; up * taps];
        for p in 0..up {
            let row = &mut table[p * taps..(p + 1) * taps];
            let mut sum = 0.0;
            let mut line = vec![0f64; taps];
            for (i, v) in line.iter_mut().enumerate() {
                let t = i as f64 - (taps / 2 - 1) as f64 - p as f64 / up as f64;
                let w = 1.0 - (t / (taps / 2) as f64).powi(2);
                let sinc = if t.abs() < 1e-9 { 2.0 * edge } else { (2.0 * PI * edge * t).sin() / (PI * t) };
                *v = if w > 0.0 { sinc * bessel(8.0 * w.sqrt()) } else { 0.0 };
                sum += *v;
            }
            for (r, v) in row.iter_mut().zip(line) {
                *r = (v / sum) as f32;
            }
        }
        Resampler { up, down, taps, table, past: vec![0.0; taps / 2 - 1], phase: 0 }
    }

    fn run(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.past.extend_from_slice(input);
        let mut at = 0;
        while at + self.taps <= self.past.len() {
            let row = &self.table[self.phase * self.taps..][..self.taps];
            out.push(row.iter().zip(&self.past[at..at + self.taps]).map(|(a, b)| a * b).sum());
            self.phase += self.down;
            at += self.phase / self.up;
            self.phase %= self.up;
        }
        // `at` may lie past the end when going down a lot: keep the remainder as a skip.
        let keep = at.min(self.past.len());
        self.past.drain(..keep);
        self.skip(at - keep);
    }

    fn skip(&mut self, n: usize) {
        debug_assert_eq!(n, 0, "taps cover every step");
    }
}

/// Second order Butterworth.
#[derive(Clone)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn new(high: bool, hz: f64) -> Biquad {
        let w = 2.0 * PI * hz / RATE as f64;
        let (alpha, c) = (w.sin() / 2f64.sqrt(), w.cos());
        let a0 = 1.0 + alpha;
        let m = if high { -(1.0 + c) } else { 1.0 - c };
        let side = m.abs() / 2.0 / a0;
        Biquad { b: [side, m / a0, side], a: [-2.0 * c / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
    }
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Band {
    Normal, // from 40 Hz
    Full,   // from 10 Hz, which only removes what is not sound
    Sub,    // 20 to 120 Hz
}

pub struct Shaper {
    resampler: Resampler,
    filters: Vec<Biquad>,
    mid: Vec<f32>,
}

impl Shaper {
    pub fn new(rate: u32, khz: f32, band: Band) -> Shaper {
        let filters = match band {
            Band::Normal => vec![Biquad::new(true, 40.0)],
            Band::Full => vec![Biquad::new(true, 10.0)],
            Band::Sub => vec![Biquad::new(true, 20.0), Biquad::new(false, 120.0), Biquad::new(false, 120.0)],
        };
        Shaper { resampler: Resampler::new(rate, khz), filters, mid: vec![] }
    }
    pub fn run(&mut self, mono: &[f32], out: &mut Vec<i16>) {
        self.mid.clear();
        self.resampler.run(mono, &mut self.mid);
        out.extend(self.mid.iter().map(|x| {
            let y = self.filters.iter_mut().fold(*x as f64, |x, f| f.run(x));
            (y * 32767.0).round().clamp(-32768.0, 32767.0) as i16
        }));
    }
}

pub enum Got {
    Some,
    NotYet,
    End,
}

pub trait Source {
    /// Appends up to `want` samples.
    fn read(&mut self, want: usize, out: &mut Vec<i16>) -> Got;
}

pub struct Tone {
    hz: f64,
    at: usize,
    total: usize,
}
impl Tone {
    pub fn new(hz: f64, seconds: f64) -> Tone {
        Tone { hz, at: 0, total: (seconds * RATE as f64) as usize }
    }
}
impl Source for Tone {
    fn read(&mut self, want: usize, out: &mut Vec<i16>) -> Got {
        let (fade, to) = (RATE as f64 / 4.0, self.total.min(self.at + want));
        out.extend((self.at..to).map(|t| {
            let g = (t as f64 / fade).min((self.total - t) as f64 / fade).min(1.0);
            (32767.0 * g * (2.0 * PI * self.hz * t as f64 / RATE as f64).sin()).round() as i16
        }));
        if self.at == self.total {
            return Got::End;
        }
        self.at = to;
        Got::Some
    }
}

pub struct Info {
    pub title: String,
    pub artist: String,
    pub dur: f64,
}

struct Opened {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    dur: f64,
}

fn open(path: &Path) -> Option<Opened> {
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let stream = MediaSourceStream::new(Box::new(File::open(path).ok()?), Default::default());
    let format = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default()).ok()?;
    let t = format.default_track(TrackType::Audio)?;
    let params = t.codec_params.as_ref()?.audio()?;
    let decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).ok()?;
    let rate = params.sample_rate.unwrap_or(0) as f64;
    let dur = match (t.num_frames, rate > 0.0) {
        (Some(n), true) => n as f64 / rate,
        _ => 0.0,
    };
    let track = t.id;
    Some(Opened { format, decoder, track, dur })
}

/// Title, artist and length. What the built-in decoders cannot read, ffprobe may.
pub fn probe(path: &Path) -> Result<Info, String> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut own = None;
    if let Some(mut o) = open(path).filter(|o| o.dur > 0.0) {
        let (mut title, mut artist) = (None, None);
        if let Some(m) = o.format.metadata().skip_to_latest() {
            for t in m.media.tags.iter().chain(m.per_track.iter().flat_map(|t| &t.metadata.tags)) {
                match &t.std {
                    Some(StandardTag::TrackTitle(t)) => title = title.or(Some(t.to_string())),
                    Some(StandardTag::Artist(a)) => artist = artist.or(Some(a.to_string())),
                    _ => {}
                }
            }
        }
        if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
            return Ok(Info { title, artist: artist.unwrap_or_default(), dur: o.dur });
        }
        own = Some(o.dur);
    }
    let args = ["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_name:stream_tags=title,artist:format=duration:format_tags=title,artist", "-of", "json"];
    let out = Command::new("ffprobe").args(args).arg(path).output();
    let v: serde_json::Value = out.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
    if own.is_none() && v["streams"].as_array().is_none_or(|s| s.is_empty()) {
        return Err(format!("{} has no sound this can play", path.file_name().unwrap_or_default().to_string_lossy()));
    }
    let tag = |want: &str| {
        [&v["format"]["tags"], &v["streams"][0]["tags"]].into_iter().filter_map(|t| t.as_object()).find_map(|tags| {
            let t = tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(want))?;
            t.1.as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned)
        })
    };
    let dur = own.or_else(|| v["format"]["duration"].as_str()?.parse().ok()).unwrap_or(0.0);
    Ok(Info { title: tag("title").unwrap_or(name), artist: tag("artist").unwrap_or_default(), dur })
}

fn mix(all: &[f32], channels: usize, mono: &mut Vec<f32>) {
    mono.clear();
    mono.extend(all.chunks_exact(channels.max(1)).map(|f| f.iter().sum::<f32>() / channels.max(1) as f32));
}

/// Decodes in its own thread, a second or so ahead.
pub struct Song {
    from: Receiver<Vec<i16>>,
    ready: VecDeque<i16>,
}

impl Song {
    pub fn new(path: PathBuf, start: f64, khz: f32, band: Band) -> Song {
        let (to, from) = sync_channel(24);
        std::thread::spawn(move || {
            // If the built-in decoder fails, even halfway or by a crash, ffmpeg goes on from there.
            let sent = AtomicUsize::new(0);
            let own = || decode(&path, start, khz, band, &to, &sent);
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(own)).ok().flatten().is_none() {
                decode_ffmpeg(&path, start + sent.load(Relaxed) as f64 / RATE as f64, khz, band, &to);
            }
        });
        // Have something in hand before the amp switches on.
        let first = from.recv_timeout(Duration::from_secs(10)).unwrap_or_default();
        Song { from, ready: first.into() }
    }
}

impl Source for Song {
    fn read(&mut self, want: usize, out: &mut Vec<i16>) -> Got {
        while self.ready.len() < want {
            match self.from.try_recv() {
                Ok(v) => self.ready.extend(v),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) if self.ready.is_empty() => return Got::End,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let n = want.min(self.ready.len());
        out.extend(self.ready.drain(..n));
        if n > 0 { Got::Some } else { Got::NotYet }
    }
}

/// None: failed after `done` samples, and another decoder should go on.
fn decode(path: &Path, start: f64, khz: f32, band: Band, to: &SyncSender<Vec<i16>>, done: &AtomicUsize) -> Option<()> {
    let mut o = open(path)?;
    let mut skip = 0f64; // seconds still to drop, because a seek lands on a packet before the wanted moment
    if start > 0.0 {
        let time = Time::try_from_secs_f64(start)?;
        let s = o.format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(o.track) }).ok()?;
        let base = o.format.tracks().iter().find(|t| t.id == o.track)?.time_base?;
        skip = (base.calc_time_saturating(s.required_ts).as_secs_f64() - base.calc_time_saturating(s.actual_ts).as_secs_f64()).max(0.0);
        o.decoder.reset();
    }
    let (mut shaper, mut rate, mut bad) = (None, 0, 0);
    let (mut all, mut mono) = (Vec::<f32>::new(), Vec::new());
    loop {
        let packet = match o.format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // Many files are cut off at the end, and some readers call that an error.
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return None,
        };
        if packet.track_id != o.track {
            continue;
        }
        let buf = match o.decoder.decode(&packet) {
            Ok(b) => b,
            // One bad packet is a click, and after a seek a few are normal.
            Err(SymError::DecodeError(_) | SymError::IoError(_)) if bad < 10 => {
                bad += 1;
                continue;
            }
            Err(_) => return None,
        };
        bad = 0;
        let (r, channels) = (buf.spec().rate(), buf.spec().channels().count());
        buf.copy_to_vec_interleaved(&mut all);
        mix(&all, channels, &mut mono);
        let drop = ((skip * r as f64) as usize).min(mono.len());
        skip = if drop < mono.len() { 0.0 } else { skip - drop as f64 / r as f64 };
        if drop == mono.len() {
            continue;
        }
        if r != rate {
            (shaper, rate) = (Some(Shaper::new(r, khz, band)), r);
        }
        let mut out = Vec::new();
        shaper.as_mut()?.run(&mono[drop..], &mut out);
        done.fetch_add(out.len(), Relaxed);
        if to.send(out).is_err() {
            return Some(()); // nobody listens any more
        }
    }
    (done.load(Relaxed) > 0).then_some(())
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn decode_ffmpeg(path: &Path, start: f64, khz: f32, band: Band, to: &SyncSender<Vec<i16>>) -> Option<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-ss", &start.to_string(), "-i"]).arg(path);
    cmd.args(["-vn", "-ac", "2", "-ar", "48000", "-f", "f32le", "-"]).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = Kill(cmd.spawn().ok()?);
    let mut pipe = child.0.stdout.take()?;
    let mut shaper = Shaper::new(48000, khz, band);
    let (mut raw, mut have, mut mono) = (vec![0u8; 16384], 0, vec![]);
    loop {
        let n = pipe.read(&mut raw[have..]).ok()?;
        have += n;
        let whole = have / 8 * 8;
        let all: Vec<f32> = raw[..whole].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        raw.copy_within(whole..have, 0);
        have -= whole;
        mix(&all, 2, &mut mono);
        let mut out = Vec::new();
        shaper.run(&mono, &mut out);
        if n == 0 || to.send(out).is_err() {
            return Some(());
        }
    }
}

/// What other programs play to "Talon Amp". One writer, the sound server's thread; one reader.
struct Ring {
    buf: Vec<AtomicU32>,
    head: AtomicUsize,
    tail: AtomicUsize,
}
const LIVE_RATE: u32 = 48000;
const RING: usize = 1 << 15;

impl Ring {
    fn push(&self, v: f32) {
        let h = self.head.load(Relaxed);
        if h.wrapping_sub(self.tail.load(Acquire)) < RING {
            self.buf[h % RING].store(v.to_bits(), Relaxed);
            self.head.store(h.wrapping_add(1), Release);
        }
    }
    fn take(&self, n: usize, out: &mut Vec<f32>) {
        let (t, h) = (self.tail.load(Relaxed), self.head.load(Acquire));
        let n = n.min(h.wrapping_sub(t));
        out.extend((0..n).map(|i| f32::from_bits(self.buf[t.wrapping_add(i) % RING].load(Relaxed))));
        self.tail.store(t.wrapping_add(n), Release);
    }
    fn len(&self) -> usize {
        self.head.load(Acquire).wrapping_sub(self.tail.load(Relaxed))
    }
}

/// This PC's extra sound output. It exists as long as this does.
pub struct Output {
    ring: Arc<Ring>,
    quit: pw::channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Output {
    pub fn new(name: &'static str, label: &'static str) -> Result<Output, String> {
        let ring = Arc::new(Ring { buf: (0..RING).map(|_| AtomicU32::new(0)).collect(), head: AtomicUsize::new(0), tail: AtomicUsize::new(0) });
        let (quit, asked) = pw::channel::channel::<()>();
        let failed = Arc::new(OnceLock::new());
        let (r, f) = (ring.clone(), failed.clone());
        let (up, ready) = sync_channel::<()>(1);
        let thread = std::thread::spawn(move || {
            if let Err(e) = serve(name, label, r, asked, up) {
                let _ = f.set(e.to_string());
            }
        });
        if ready.recv_timeout(Duration::from_secs(3)).is_err() {
            let _ = quit.send(());
            let why = failed.get().cloned().unwrap_or("no answer from PipeWire".into());
            return Err(format!("No Talon Amp output on this PC: {why}"));
        }
        Ok(Output { ring, quit, thread: Some(thread) })
    }
    pub fn listen(&self, khz: f32, band: Band) -> Live {
        let all = self.ring.len();
        self.ring.take(all, &mut Vec::new());
        Live { ring: self.ring.clone(), shaper: Shaper::new(LIVE_RATE, khz, band), mono: vec![] }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.quit.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn serve(name: &str, label: &str, ring: Arc<Ring>, asked: pw::channel::Receiver<()>, up: SyncSender<()>) -> Result<(), pw::Error> {
    use pw::spa::{param::ParamType, param::audio::*, pod::*, utils::*};
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main, None)?;
    let core = context.connect_rc(None)?;
    let _asked = asked.attach(main.loop_(), {
        let main = main.clone();
        move |_| main.quit()
    });
    let props = pw::properties::properties! {
        *pw::keys::MEDIA_CLASS => "Audio/Sink",
        *pw::keys::NODE_NAME => name,
        *pw::keys::NODE_DESCRIPTION => label,
        // Not "node.virtual": KDE's volume menu leaves virtual outputs out.
        *pw::keys::NODE_LATENCY => "512/48000",
        // Never this PC's main output by itself: only when the user chooses it.
        "priority.session" => "0",
        "device.icon_name" => "audio-speakers",
    };
    let stream = pw::stream::StreamBox::new(&core, name, props)?;
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed(move |_, _, _, new| {
            if matches!(new, pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming) {
                let _ = up.try_send(());
            }
        })
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let Some(d) = buffer.datas_mut().first_mut() else { return };
            let (from, size) = (d.chunk().offset() as usize, d.chunk().size() as usize);
            let Some(bytes) = d.data().and_then(|b| b.get(from..from + size)) else { return };
            for f in bytes.chunks_exact(8) {
                let v = |i: usize| f32::from_le_bytes([f[i], f[i + 1], f[i + 2], f[i + 3]]);
                ring.push((v(0) + v(4)) / 2.0);
            }
        })
        .register()?;
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(LIVE_RATE);
    info.set_channels(2);
    let mut position = [0; MAX_CHANNELS];
    (position[0], position[1]) = (pw::spa::sys::SPA_AUDIO_CHANNEL_FL, pw::spa::sys::SPA_AUDIO_CHANNEL_FR);
    info.set_position(position);
    let object = Object { type_: SpaTypes::ObjectParamFormat.as_raw(), id: ParamType::EnumFormat.as_raw(), properties: info.into() };
    let raw = serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object)).expect("fixed format").0.into_inner();
    let mut params = [Pod::from_bytes(&raw).expect("fixed format")];
    stream.connect(Direction::Input, None, pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS, &mut params)?;
    main.run();
    let _ = stream.disconnect();
    Ok(())
}

pub struct Live {
    ring: Arc<Ring>,
    shaper: Shaper,
    mono: Vec<f32>,
}

impl Source for Live {
    fn read(&mut self, want: usize, out: &mut Vec<i16>) -> Got {
        self.mono.clear();
        // This PC's clock and the Talon's differ a little: drop what has piled up.
        let behind = self.ring.len();
        if behind > LIVE_RATE as usize / 5 {
            self.ring.take(behind - LIVE_RATE as usize / 50, &mut self.mono);
            self.mono.clear();
        }
        self.ring.take(want * 6 / 5, &mut self.mono);
        let before = out.len();
        self.shaper.run(&self.mono, out);
        if out.len() > before { Got::Some } else { Got::NotYet }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loudness of a tone after the way to 40 kHz, in dB, and whether other tones appeared.
    fn through(rate: u32, hz: f64, khz: f32, band: Band) -> (f64, f64) {
        let mono: Vec<f32> = (0..rate * 2).map(|i| (0.5 * (2.0 * PI * hz * i as f64 / rate as f64).sin()) as f32).collect();
        let (mut s, mut out) = (Shaper::new(rate, khz, band), vec![]);
        for part in mono.chunks(777) {
            s.run(part, &mut out);
        }
        assert!((out.len() as i64 - 80000).abs() < 100, "{} samples", out.len());
        let y: Vec<f64> = out[20000..60000].iter().map(|v| *v as f64 / 32767.0 / 0.5).collect();
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in y.iter().enumerate() {
            let a = 2.0 * PI * hz * i as f64 / RATE as f64;
            re += v * a.cos();
            im += v * a.sin();
        }
        let n = y.len() as f64;
        let tone = 2.0 * (re * re + im * im) / n / n;
        let all = y.iter().map(|v| v * v).sum::<f64>() / n;
        (10.0 * (2.0 * tone).max(1e-12).log10(), 10.0 * ((all - tone).max(1e-12) / 0.5).log10())
    }

    #[test]
    fn flat_and_clean() {
        for rate in [44100, 48000, 96000, 22050] {
            for hz in [200.0, 1000.0, 10000.0, 17900.0] {
                if hz > rate as f64 * 0.44 {
                    continue;
                }
                let (tone, rest) = through(rate, hz, 18.0, Band::Normal);
                assert!(tone.abs() < 0.3 && rest < -70.0, "{rate} {hz}: {tone:.2} dB, rest {rest:.0} dB");
            }
        }
        for (hz, khz) in [(21500.0, 18.0), (12500.0, 10.0), (17500.0, 15.0)] {
            let (_, rest) = through(48000, hz, khz, Band::Normal);
            let (tone, _) = through(48000, hz, khz, Band::Normal);
            assert!(rest < -60.0 && (tone < -60.0 || hz > 20000.0), "{hz} at {khz}: {tone:.0} {rest:.0}");
        }
    }

    #[test]
    fn bands() {
        let db = |hz, band| through(48000, hz, 18.0, band).0;
        assert!((db(40.0, Band::Normal) + 3.0).abs() < 0.3 && db(15.0, Band::Normal) < -16.0);
        assert!(db(25.0, Band::Full) > -0.3);
        assert!(db(60.0, Band::Sub) > -1.0 && db(500.0, Band::Sub) < -45.0 && db(10.0, Band::Sub) < -11.0);
    }

    #[test]
    fn songs() {
        let dir = std::env::temp_dir().join(format!("talon-song-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The tone rises by 100 Hz every second, so a wrong seek is heard.
        for (ext, own) in [("wav", true), ("mp3", true), ("flac", true), ("m4a", true), ("ogg", true), ("opus", false), ("wma", false)] {
            let path = dir.join(format!("x y.{ext}"));
            let ok = Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "aevalsrc='0.5*sin(2*PI*(400+100*floor(t))*t)|0.5*sin(2*PI*(400+100*floor(t))*t)':s=44100:d=6"])
                .args(["-metadata", "title=Höh & <b>", "-metadata", "artist=Me", "-strict", "-2"]).arg(&path).status().unwrap();
            if !ok.success() {
                println!("{ext}: no encoder here, skipped");
                continue;
            }
            assert_eq!(open(&path).is_some(), own, "{ext}");
            let i = probe(&path).unwrap();
            assert!((i.dur - 6.0).abs() < 0.15, "{ext} {}", i.dur);
            assert_eq!((i.title.as_str(), i.artist.as_str()), ("Höh & <b>", "Me"), "{ext}");
            for (start, want) in [(0.0, 400.0), (3.0, 700.0)] {
                let mut s = Song::new(path.clone(), start, 18.0, Band::Normal);
                let mut out = vec![];
                loop {
                    match s.read(5000, &mut out) {
                        Got::End => break,
                        Got::NotYet => std::thread::sleep(Duration::from_millis(1)),
                        Got::Some => {}
                    }
                }
                let secs = out.len() as f64 / RATE as f64;
                assert!((secs - (6.0 - start)).abs() < 0.15, "{ext} from {start}: {secs}");
                let part = &out[12000..32000]; // 0.3 to 0.8 s: inside one step
                let ups = part.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64 * 2.0;
                assert!((ups - want).abs() <= 4.0, "{ext} from {start}: {ups} Hz");
            }
            println!("{ext} ok");
        }
        std::fs::write(dir.join("no.mp3"), b"hello").unwrap();
        assert!(probe(&dir.join("no.mp3")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn output_carries_sound() {
        let out = Output::new("talon_amp_test", "Talon Amp (test)").unwrap();
        // KDE's volume menu shows only outputs that count as hardware.
        let list = Command::new("pactl").args(["list", "sinks"]).output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout).into_owned();
        let ours = list.split("Sink #").find(|s| s.contains("Name: talon_amp_test")).unwrap();
        assert!(ours.lines().any(|l| l.trim().starts_with("Flags:") && l.contains("HARDWARE")), "{ours}");
        let mut play = Command::new("ffmpeg").args(["-v", "error", "-re", "-f", "lavfi", "-i", "sine=440:d=2,volume=8", "-f", "pulse", "-device", "talon_amp_test", "x"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(900));
        let mut live = out.listen(18.0, Band::Normal);
        let mut got = vec![];
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(10));
            live.read(6000, &mut got);
        }
        play.wait().unwrap();
        assert!(got.len() > 18000 && got.len() < 28000, "{}", got.len());
        let part = &got[got.len() - 16000..];
        let ups = part.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64 / 0.4;
        assert!((ups - 440.0).abs() < 8.0, "{ups} Hz");
        drop(out);
        let list = Command::new("pactl").args(["list", "short", "sinks"]).output().unwrap();
        assert!(!String::from_utf8_lossy(&list.stdout).lines().any(|l| l.contains("talon_amp_test\t")), "left behind");
    }
}
