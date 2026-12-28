//! The player without a face. One thread talks to the Talon; the window only sets wishes and reads.
use crate::can::*;
use crate::codec::{Codec, SAMPLES};
use crate::flash::{self, Image};
use crate::log;
use crate::sound::{self, Got, Output, Song, Source, Tone};
use crate::tune::{HIGH, Tuner, Tuning};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const MIN_WATTS: f32 = 0.05;
pub const START_WATTS: f32 = 0.1;
pub const AMPS: (f32, f32) = (1.0, 30.0);
pub const TOP_KHZ: f32 = 18.0;
const OHMS: f32 = 6.0; // assumed until checked
const TARGET: usize = 900; // frames to keep in the Talon's buffer of 1024
const FLOOR: usize = START_FILL + 60; // with silence if need be: below START_FILL it would wait for more, and give up

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    Small,
    Medium,
    Big,
    Full,
    Sub,
}
impl Size {
    pub const ALL: [Size; 5] = [Size::Small, Size::Medium, Size::Big, Size::Full, Size::Sub];
    pub fn watts(self) -> f32 {
        match self {
            Size::Small => 5.0,
            Size::Medium => 20.0,
            _ => 60.0,
        }
    }
    /// Before the user changes anything.
    pub fn tuning(self) -> Tuning {
        match self {
            Size::Full => Tuning::new(10.0, HIGH.1), // 10 Hz only removes what is not sound
            Size::Sub => Tuning::new(20.0, 120.0),
            _ => Tuning::new(40.0, HIGH.1),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Song(u32),
    Live,
    Tone(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Idle,
    Playing,
    Paused,
    Checking,
    /// Share done; None while waiting for the Talon.
    Updating(Option<f32>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Job {
    Play(What, f64),
    Check,
    Update,
}

#[derive(Clone)]
pub struct Track {
    pub id: u32,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub dur: f64,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Speaker {
    Unknown,
    None,
    Ohms(f32),
}

/// Everything the window shows, and the wishes it sets through Engine's methods.
#[derive(Clone)]
pub struct Shared {
    job: Option<Job>,
    change: bool, // interrupt what is going on
    pub mode: Mode,
    pub what: Option<What>,
    pub pos: f64,
    pub watts: f32,
    now_watts: f32,
    pub khz: f32,
    pub amps: f32,
    pub size: Size,
    pub speaker: Speaker,
    tunings: [Tuning; 5], // for each Size its own
    pub tracks: Vec<Track>,
    next_id: u32,
    status: Option<(Status, Instant)>,
    old: Option<Instant>, // when it last answered with another version
    levels: VecDeque<(Instant, f32)>,
    level: f32,
    pub error: Option<(String, Instant)>,
    settings: Option<PathBuf>,
    logged: String, // what the log last said about the Talon
}

impl Shared {
    pub fn talon(&self) -> Option<Status> {
        self.status.filter(|(_, t)| t.elapsed() < Duration::from_secs(1)).map(|(s, _)| s)
    }
    pub fn outdated(&self) -> bool {
        self.old.is_some_and(|t| t.elapsed() < Duration::from_secs(1))
    }
    pub fn track(&self) -> Option<&Track> {
        match self.what {
            Some(What::Song(id)) if matches!(self.mode, Mode::Playing | Mode::Paused) => self.tracks.iter().find(|t| t.id == id),
            _ => None,
        }
    }
    /// How loud it is right now, 0 to 1: what was sent some time ago is what plays now.
    pub fn level(&mut self) -> f32 {
        while self.levels.front().is_some_and(|l| l.0 <= Instant::now()) {
            self.level = self.levels.pop_front().unwrap().1;
        }
        if self.mode == Mode::Playing { self.level } else { 0.0 }
    }
    /// Ohms to count with. For an unchecked sub 2, which errs on the quiet side.
    fn load(&self) -> f32 {
        match self.speaker {
            Speaker::Ohms(r) => r,
            _ if self.size == Size::Sub => 2.0,
            _ => OHMS,
        }
    }
    /// The most this supply can do cleanly: the amp puts out up to 92 % of its voltage.
    pub fn clean(&self) -> Option<f32> {
        let v = self.talon()?.volts() * 0.92;
        Some((v * v / 2.0 / self.load()).min(60.0))
    }
    fn fail(&mut self, text: String) {
        log::write(&format!("problem: {text}"));
        self.error = Some((text, Instant::now()));
    }
    fn play(&mut self, what: What, from: f64) {
        (self.job, self.change) = (Some(Job::Play(what, from.max(0.0))), true);
    }
    /// The same again, with other settings.
    fn restart(&mut self) {
        if let (Mode::Playing, Some(w @ (What::Song(_) | What::Live))) = (self.mode, self.what) {
            self.play(w, if w == What::Live { 0.0 } else { self.pos });
        }
    }
    fn halt(&mut self, pause: bool) {
        if matches!(self.mode, Mode::Updating(Some(_))) {
            return;
        }
        let keep = pause && matches!(self.what, Some(What::Song(_))) && matches!(self.mode, Mode::Playing | Mode::Paused);
        (self.job, self.change) = (None, true);
        self.mode = if keep { Mode::Paused } else { Mode::Idle };
        if !keep {
            self.pos = 0.0;
        }
    }
    pub fn tuning(&self) -> Tuning {
        self.tunings[self.size as usize]
    }
    fn save(&self) {
        let Some(path) = &self.settings else { return };
        let tunings: serde_json::Map<_, _> = Size::ALL
            .iter()
            .map(|z| (z, self.tunings[*z as usize]))
            .filter(|(z, t)| *t != z.tuning())
            .map(|(z, t)| (format!("{z:?}"), serde_json::json!({"low": t.low, "high": t.high, "bands": t.bands, "punch": t.punch})))
            .collect();
        let text = serde_json::json!({"khz": self.khz, "amps": self.amps, "tuning": tunings}).to_string();
        let new = path.with_extension("new");
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, path));
    }
}

pub fn settings_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("talon-amp/settings.json"))
}

type Open = Box<dyn FnMut() -> Res<Box<dyn Bus>> + Send>;

#[derive(Clone)]
pub struct Engine {
    shared: Arc<Mutex<Shared>>,
    output: Arc<Option<Output>>,
}

impl Engine {
    /// settings: None for a demo or a test, which must not touch the user's.
    pub fn start(open: Open, output: Option<Output>, settings: Option<PathBuf>) -> Engine {
        let saved: serde_json::Value = settings.as_ref().and_then(|p| serde_json::from_slice(&std::fs::read(p).ok()?).ok()).unwrap_or_default();
        let number = |key: &str, low: f32, high: f32| saved[key].as_f64().map(|v| v as f32).filter(|v| (low..=high).contains(v));
        let shared = Shared {
            job: None,
            change: false,
            mode: Mode::Idle,
            what: None,
            pos: 0.0,
            watts: START_WATTS,
            now_watts: 0.0,
            khz: number("khz", 1.0, TOP_KHZ).unwrap_or(TOP_KHZ),
            amps: number("amps", AMPS.0, AMPS.1).unwrap_or(8.0),
            size: Size::Small, // the speaker may be another one than last time: always start small
            speaker: Speaker::Unknown,
            tunings: Size::ALL.map(|z| {
                let (t, v) = (z.tuning(), &saved["tuning"][format!("{z:?}")]);
                let read = |v: &serde_json::Value, or: f32| v.as_f64().map_or(or, |v| v as f32);
                Tuning { low: read(&v["low"], t.low), high: read(&v["high"], t.high), bands: std::array::from_fn(|i| read(&v["bands"][i], 0.0)), punch: read(&v["punch"], 0.0) }.sane()
            }),
            tracks: vec![],
            next_id: 1,
            status: None,
            old: None,
            levels: VecDeque::new(),
            level: 0.0,
            error: None,
            settings,
            logged: String::new(),
        };
        let e = Engine { shared: Arc::new(Mutex::new(shared)), output: Arc::new(output) };
        let me = e.clone();
        std::thread::Builder::new().name("engine".into()).spawn(move || me.run(open)).expect("a thread");
        e
    }

    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn has_output(&self) -> bool {
        self.output.is_some()
    }

    // For the window
    pub fn play(&self, what: What, from: f64) {
        let mut s = self.lock();
        if !matches!(s.mode, Mode::Updating(_)) {
            s.play(what, from);
        }
    }
    pub fn pause(&self) {
        self.lock().halt(true);
    }
    pub fn stop(&self) {
        self.lock().halt(false);
    }
    pub fn check(&self) {
        let mut s = self.lock();
        if s.mode != Mode::Playing && !matches!(s.mode, Mode::Updating(_)) {
            (s.job, s.change) = (Some(Job::Check), true);
        }
    }
    pub fn update(&self) {
        let mut s = self.lock();
        if !matches!(s.mode, Mode::Updating(_)) {
            (s.job, s.change) = (Some(Job::Update), true);
        }
    }
    pub fn set_watts(&self, w: f32) {
        let mut s = self.lock();
        s.watts = w.clamp(MIN_WATTS, s.size.watts());
    }
    pub fn set_amps(&self, a: f32) {
        let mut s = self.lock();
        s.amps = (a.clamp(AMPS.0, AMPS.1) * 10.0).round() / 10.0;
    }
    /// For the current speaker size; heard at once.
    pub fn set_tuning(&self, t: Tuning) {
        let mut s = self.lock();
        let size = s.size as usize;
        s.tunings[size] = t.sane();
    }
    /// Not on every step of a slider: when it is let go.
    pub fn save(&self) {
        self.lock().save();
    }
    pub fn set_khz(&self, khz: f32) {
        let mut s = self.lock();
        if s.khz != khz {
            s.khz = khz.clamp(1.0, TOP_KHZ);
            s.save();
            s.restart();
        }
    }
    pub fn set_size(&self, size: Size) {
        let mut s = self.lock();
        let deep = |z| matches!(z, Size::Full | Size::Sub);
        let old = s.size;
        s.size = size;
        s.watts = s.watts.min(size.watts());
        if size == old || !(deep(size) || deep(old)) {
            return;
        }
        s.watts = START_WATTS; // other bass: start low again
        // The last speaker check stays valid until the next one.
        match (s.mode, s.what) {
            (Mode::Playing, Some(What::Tone(_))) => s.halt(false),
            _ => s.restart(),
        }
    }
    pub fn add(&self, path: &Path, name: Option<&str>) -> Result<(), String> {
        let i = sound::probe(path, name)?;
        let mut s = self.lock();
        let id = s.next_id;
        s.next_id += 1;
        s.tracks.push(Track { id, path: path.to_owned(), title: i.title, artist: i.artist, dur: i.dur });
        Ok(())
    }
    pub fn remove(&self, id: u32) {
        let mut s = self.lock();
        if s.what == Some(What::Song(id)) && matches!(s.mode, Mode::Playing | Mode::Paused) {
            s.halt(false);
        }
        s.tracks.retain(|t| t.id != id);
    }
    pub fn complain(&self, text: String) {
        self.lock().fail(text);
    }

    // The thread
    fn run(&self, mut open: Open) {
        // Phones hurry other threads along. Refused is fine too.
        #[cfg(target_os = "android")]
        unsafe {
            libc::setpriority(libc::PRIO_PROCESS, 0, -16);
        }
        let mut trouble = String::new();
        loop {
            let e = match open() {
                Ok(mut bus) => {
                    trouble.clear();
                    log::write("CAN adapter ready");
                    loop {
                        if let Err(e) = self.step(&mut *bus) {
                            break e;
                        }
                    }
                }
                Err(e) => e,
            };
            // Unplugged or down: keep trying, but say so only once.
            let mut s = self.lock();
            if let Fail::Bus(t) | Fail::Talon(t) = e {
                if t != trouble {
                    s.fail(t.clone());
                    trouble = t;
                }
            }
            (s.mode, s.job, s.status, s.old) = (Mode::Idle, None, None, None);
            drop(s);
            std::thread::sleep(Duration::from_millis(1000));
        }
    }

    /// The next status report. Err(Changed) as soon as the user wants something else.
    fn status(&self, bus: &mut dyn Bus, ms: u64) -> Res<Option<Status>> {
        let r = self.report(bus, ms);
        let mut s = self.lock();
        let now = match (s.talon(), s.outdated()) {
            (Some(t), _) => format!("{:?}", t.state),
            (_, true) => "another version".into(),
            _ => "not answering".into(),
        };
        if now != s.logged {
            let more = s.talon().map(|t| format!(", {:.1} V, {} °C, {:.1} A", t.volts(), t.temp, t.amps)).unwrap_or_default();
            log::write(&format!("Talon: {now}{more}"));
            s.logged = now;
        }
        r
    }
    fn report(&self, bus: &mut dyn Bus, ms: u64) -> Res<Option<Status>> {
        let end = Instant::now() + Duration::from_millis(ms);
        while let Some((id, d)) = bus.recv(end.saturating_duration_since(Instant::now()))? {
            if id != ID_STAT {
                continue;
            }
            let mut s = self.lock();
            match Status::parse(&d) {
                Some(new) => {
                    (s.status, s.old) = (Some((new, Instant::now())), None);
                    return Ok(Some(new));
                }
                None => {
                    (s.old, s.status) = (Some(Instant::now()), None);
                    return Ok(None);
                }
            }
        }
        Ok(None)
    }
    /// The newest report, waiting for one if need be.
    fn latest(&self, bus: &mut dyn Bus) -> Res<Option<Status>> {
        let mut s = self.status(bus, 500)?;
        while s.is_some() {
            match self.status(bus, 0)? {
                None => break,
                new => s = new,
            }
        }
        Ok(s)
    }

    fn step(&self, bus: &mut dyn Bus) -> Res<()> {
        let job = {
            let mut s = self.lock();
            s.change = false;
            s.job.take()
        };
        if let Some(j) = job {
            let s = self.lock();
            log::write(&format!("{j:?}, {:?}, {:.2} W, limit {} A, up to {} kHz", s.size, s.watts, s.amps, s.khz));
        }
        let r = match job {
            None => return self.status(bus, 50).map(|_| ()),
            Some(Job::Check) => self.run_check(bus),
            Some(Job::Update) => self.run_update(bus),
            Some(Job::Play(what, from)) => self.run_play(bus, what, from),
        };
        let mut s = self.lock();
        match r {
            Err(Fail::Bus(e)) => return Err(Fail::Bus(e)),
            Err(Fail::Talon(e)) => s.fail(e),
            Err(Fail::Changed) | Ok(()) => {}
        }
        // Whoever interrupted us has already set the mode it wants.
        if !s.change {
            s.mode = Mode::Idle;
            s.pos = 0.0;
        }
        Ok(())
    }

    fn off(&self, bus: &mut dyn Bus) -> Res<()> {
        bus.send(ID_CTRL, &[3], true)?;
        // Wait until the outputs are off, so that a new start is not confused.
        for _ in 0..30 {
            if !self.latest(bus)?.is_some_and(|s| s.state == State::On) {
                break;
            }
        }
        Ok(())
    }

    fn run_check(&self, bus: &mut dyn Bus) -> Res<()> {
        {
            let mut s = self.lock();
            (s.mode, s.what, s.pos) = (Mode::Checking, None, 0.0);
        }
        let r = self.readings(bus);
        if r == Err(Fail::Changed) {
            self.off(bus)?;
        }
        let (got, supply) = r?;
        let r = speaker_ohms(&got, supply);
        log::write(&format!("speaker check: {r:?} ohm, {supply} mV, readings {got:.1?}"));
        let mut s = self.lock();
        s.speaker = r.map_or(Speaker::None, Speaker::Ohms);
        if let Some(r) = r.filter(|r| *r < if s.size == Size::Sub { 0.8 } else { 1.5 }) {
            s.speaker = Speaker::Unknown;
            drop(s);
            return talon(format!("About {r:.1} Ω: too low for a speaker, check for a short"));
        }
        Ok(())
    }

    fn readings(&self, bus: &mut dyn Bus) -> Res<([f64; 11], f64)> {
        if self.latest(bus)?.is_none() {
            return talon("The Talon is not answering");
        }
        bus.send(ID_CTRL, &[4], true)?;
        let (mut got, mut have, mut heard) = ([0f64; 11], 0u16, Instant::now());
        loop {
            if self.lock().change {
                return Err(Fail::Changed);
            }
            let s = self.status(bus, 100)?;
            if s.is_some() {
                heard = Instant::now();
            } else if heard.elapsed() > Duration::from_millis(2500) {
                return talon("The Talon stopped answering during the check");
            }
            let Some(s) = s.filter(|s| s.state == State::Checking) else { continue };
            match s.gaps {
                n @ 0..=10 => {
                    got[n as usize] = s.frames as f64 / 16.0;
                    have |= 1 << n;
                }
                11 if have == 0x7FF => return Ok((got, s.mv as f64)),
                11 => return talon("The speaker check lost some readings, try again"),
                250 => return talon(format!("The speaker check needs a 9 to 26 V supply, this is {:.1} V", s.volts())),
                251 => return talon("Speaker check stopped"),
                252 => return talon("Too much current: check for a short"),
                _ => return talon("The speaker check got no readings"),
            }
        }
    }

    fn run_update(&self, bus: &mut dyn Bus) -> Res<()> {
        let image = Image::new(flash::AMP).map_err(|e| Fail::Talon(format!("The built-in amp program is damaged: {e}")))?;
        self.lock().mode = Mode::Updating(None);
        flash::update(bus, &image, &mut |p| {
            let mut s = self.lock();
            if p.is_none() && s.change {
                return Err(Fail::Changed);
            }
            s.mode = Mode::Updating(p);
            Ok(())
        })?;
        log::write("amp updated");
        let mut s = self.lock();
        (s.old, s.change) = (None, false);
        Ok(())
    }

    fn run_play(&self, bus: &mut dyn Bus, what: What, from: f64) -> Res<()> {
        let (path, khz, size) = {
            let mut s = self.lock();
            let path = match what {
                What::Song(id) => match s.tracks.iter().find(|t| t.id == id) {
                    Some(t) => t.path.clone(),
                    None => return Ok(()),
                },
                _ => PathBuf::new(),
            };
            (s.mode, s.what, s.pos) = (Mode::Playing, Some(what), from);
            s.now_watts = s.watts.min(START_WATTS); // always come up gently
            s.levels.clear();
            (path, s.khz, s.size)
        };
        let mut source: Box<dyn Source> = match what {
            What::Song(_) => Box::new(Song::new(path, from, khz)),
            What::Tone(hz) => {
                let (low, high) = match size {
                    Size::Sub => (20.0, 120.0),
                    Size::Full => (20.0, 18000.0),
                    _ => (40.0, 18000.0),
                };
                if !(low..=high).contains(&hz) {
                    return talon(format!("Tones for this speaker go from {low} to {high} Hz"));
                }
                Box::new(Tone::new(hz as f64, 5.0))
            }
            What::Live => match &*self.output {
                Some(o) => Box::new(o.listen(khz)),
                None => return talon("There is no Talon Amp output on this PC"),
            },
        };
        let r = self.feed(bus, &mut *source, from);
        if !matches!(r, Err(Fail::Bus(_))) {
            self.off(bus)?;
        }
        r?;
        if let What::Song(id) = what {
            let mut s = self.lock();
            let at = s.tracks.iter().position(|t| t.id == id);
            if let Some(next) = at.and_then(|i| s.tracks.get(i + 1)).map(|t| t.id).filter(|_| !s.change) {
                s.play(What::Song(next), 0.0);
            }
        }
        Ok(())
    }

    fn feed(&self, bus: &mut dyn Bus, source: &mut dyn Source, from: f64) -> Res<()> {
        let level = |w: f32, ohms: f32| ((2.0 * w * ohms).sqrt() * 1000.0).round().min(65535.0) as u16;
        let set = |bus: &mut dyn Bus, cmd: u8, v: u16| bus.send(ID_CTRL, &[cmd, v as u8, (v >> 8) as u8], true);
        let on = |s: Option<Status>| match s {
            None if self.lock().outdated() => talon("The Talon runs another version of the amp program: press Update amp"),
            None => talon("The Talon is not answering"),
            Some(s) if s.state != State::On => talon(s.trouble()),
            Some(s) => Ok(s),
        };
        let (ohms, mut amps, mut watts) = {
            let s = self.lock();
            (s.load(), s.amps, s.now_watts)
        };
        if self.latest(bus)?.is_none() {
            on(None)?;
        }
        set(bus, 5, (amps * 10.0) as u16)?;
        set(bus, 1, level(watts, ohms))?;
        let mut s = None;
        for _ in 0..30 {
            // Older reports may still show the last run's state.
            s = self.latest(bus)?;
            if s.is_some_and(|s| s.state == State::On) {
                break;
            }
        }
        on(s)?;

        let (mut codec, mut pcm, mut sent, mut ended) = (Codec::default(), Vec::<i16>::new(), 0usize, false);
        let (mut tuner, mut raw) = (Tuner::new(self.lock().tuning()), Vec::<f32>::new());
        while !ended {
            let now = on(self.latest(bus)?)?;
            let wish = {
                let mut s = self.lock();
                if s.change {
                    return Err(Fail::Changed);
                }
                s.pos = from + sent.saturating_sub(now.fill()) as f64 / RATE as f64;
                // Down at once, up gradually: a slip on the slider cannot blast.
                s.now_watts = s.watts.min(s.now_watts * 1.06 + 0.002);
                tuner.goal = s.tuning();
                (s.amps, s.now_watts)
            };
            if wish.0 != amps {
                amps = wish.0;
                set(bus, 5, (amps * 10.0).round() as u16)?;
            }
            if wish.1 != watts {
                watts = wish.1;
                set(bus, 2, level(watts, ohms))?;
            }
            // The Talon's clock sets the pace: top its buffer up each time it reports.
            let want = (TARGET.saturating_sub(now.frames as usize) * SAMPLES).saturating_sub(pcm.len());
            if want == 0 {
                continue;
            }
            let before = pcm.len();
            raw.clear();
            match source.read(want, &mut raw) {
                Got::Some => {}
                Got::End => {
                    ended = true;
                    // The last 2 ms are still in the limiter; and only whole frames can go.
                    raw.resize((before + 80).next_multiple_of(SAMPLES) - before, 0.0);
                }
                Got::NotYet if now.frames as usize >= FLOOR => continue,
                Got::NotYet => raw.resize(want.min((FLOOR - now.frames as usize) * SAMPLES), 0.0),
            }
            tuner.run(&raw, &mut pcm);
            let new = &pcm[before..];
            let peak = new.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
            let heard = Instant::now() + Duration::from_secs_f64((now.fill() + before) as f64 / RATE as f64);
            self.lock().levels.push_back((heard, peak));
            sent += new.len();
            let whole = pcm.len() / SAMPLES * SAMPLES;
            for f in pcm[..whole].chunks_exact(SAMPLES) {
                bus.send(ID_AUDIO, &codec.encode(f.try_into().unwrap()), true)?;
            }
            pcm.drain(..whole);
        }
        // Let the rest play out.
        while let Some(s) = self.latest(bus)?.filter(|s| s.state == State::On && s.frames > 0) {
            let mut me = self.lock();
            if me.change {
                return Err(Fail::Changed);
            }
            me.pos = from + sent.saturating_sub(s.fill()) as f64 / RATE as f64;
        }
        Ok(())
    }
}

/// Rough, 10-15 %. Scale from two speakers in series, 7.9 ohm by meter, on 12 V (PLAN_ohms.md).
/// None: nothing connected.
fn speaker_ohms(readings: &[f64; 11], supply_mv: f64) -> Option<f32> {
    let mean = -MOMENTS.iter().sum::<f64>() / 5.0;
    let spread: f64 = MOMENTS.iter().map(|m| (-m - mean).powi(2)).sum();
    let way = |first: usize| {
        let y: Vec<f64> = (0..5).map(|i| readings[first + i] - readings[0]).collect();
        let avg = y.iter().sum::<f64>() / 5.0;
        let slope = MOMENTS.iter().zip(&y).map(|(m, y)| (-m - mean) * (y - avg)).sum::<f64>() / spread;
        // The coil makes the current rise during the pulse: its average is at the middle.
        avg + slope * (-500.0 / 120.0 - mean)
    };
    let supply = supply_mv / 12000.0;
    let current = (way(1) + way(6)) / 2.0 - 0.68 * supply; // 0.68: what it reads with nothing connected
    (current > 0.8 * supply).then_some((28.7 * supply / current) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn until(what: &str, secs: f64, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs_f64(secs);
        while !ok() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn demo(settings: Option<PathBuf>) -> Engine {
        let e = Engine::start(Box::new(|| Ok(Box::new(Demo::new()))), None, settings);
        until("answer", 1.0, || e.lock().talon().is_some());
        e
    }

    /// Recorded on the Talon, see PLAN_ohms.md. The same answers as canplay.py.
    #[test]
    fn ohms_from_recordings() {
        for (file, want) in [("4ohm", 3.4), ("35", 4.1), ("series74", 7.9), ("series11", 7.9), ("open", 0.0)] {
            let text = std::fs::read(format!("{}/../can-audio/test/ohms_{file}.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&text).unwrap();
            let mut got = [131.3; 11];
            for (first, sign) in [(1, 1), (6, -1)] {
                let rows: Vec<_> = v["runs"].as_array().unwrap().iter().filter(|r| r["mv"] == 2000 && r["sign"] == sign).collect();
                for i in 0..5 {
                    got[first + i] += rows.iter().map(|r| r["row"][1 + i].as_f64().unwrap()).sum::<f64>() / rows.len() as f64;
                }
            }
            let r = speaker_ohms(&got, 12000.0).unwrap_or(0.0);
            assert!((r - want).abs() < 0.06, "{file}: {r}");
        }
    }

    #[test]
    fn plays_a_list() {
        let dir = std::env::temp_dir().join(format!("talon-engine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = demo(None);
        for (n, secs) in [("a", 1.0), ("b", 8.0)] {
            let p = dir.join(format!("{n}.flac"));
            assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("sine=300:d={secs}")]).arg(&p).status().unwrap().success());
            e.add(&p, None).unwrap();
        }
        let ids: Vec<u32> = e.lock().tracks.iter().map(|t| t.id).collect();
        e.set_watts(3.0);
        e.play(What::Song(ids[0]), 0.0);
        until("first song", 1.0, || e.lock().pos > 0.3);
        assert!(e.lock().now_watts < 3.0 && e.lock().level() > 0.05);
        let t = Instant::now();
        until("second song by itself", 2.0, || e.lock().what == Some(What::Song(ids[1])) && e.lock().pos > 0.2);
        assert!(t.elapsed() < Duration::from_millis(1500));
        e.pause();
        until("pause", 0.5, || e.lock().mode == Mode::Paused && e.lock().talon().is_some_and(|s| s.state == State::Off));
        let at = e.lock().pos;
        std::thread::sleep(Duration::from_millis(100));
        assert!(e.lock().pos == at && at > 0.2);
        e.play(What::Song(ids[1]), 5.0);
        until("seek", 1.0, || e.lock().pos > 5.2);
        e.set_khz(10.0);
        until("other pitch range, same place", 1.0, || e.lock().mode == Mode::Playing && e.lock().pos > 5.5);
        until("end of the list", 4.0, || e.lock().mode == Mode::Idle);
        assert_eq!(e.lock().pos, 0.0);
        e.play(What::Song(ids[1]), 0.0);
        until("again", 1.0, || e.lock().pos > 0.1);
        e.remove(ids[1]);
        until("removed", 1.0, || e.lock().mode == Mode::Idle && e.lock().tracks.len() == 1);
        assert!(e.lock().error.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn speaker_size_limits_and_check() {
        let dir = std::env::temp_dir().join(format!("talon-settings-{}", std::process::id()));
        let file = dir.join("talon-amp/settings.json");
        let e = demo(Some(file.clone()));
        assert!(e.lock().watts == START_WATTS && e.lock().size == Size::Small);
        e.set_watts(99.0);
        assert_eq!(e.lock().watts, 5.0);
        e.set_size(Size::Big);
        e.set_watts(40.0);
        assert_eq!(e.lock().watts, 40.0);
        e.set_size(Size::Medium);
        assert_eq!(e.lock().watts, 20.0);
        e.check();
        until("check", 4.0, || matches!(e.lock().speaker, Speaker::Ohms(r) if (r - 4.0).abs() < 0.1));
        until("idle", 1.0, || e.lock().mode == Mode::Idle);
        e.set_size(Size::Sub);
        assert!(e.lock().watts == START_WATTS && matches!(e.lock().speaker, Speaker::Ohms(_)), "the check is kept");
        assert!((e.lock().load() - 4.0).abs() < 0.1);
        e.play(What::Tone(1000.0), 0.0);
        until("no high tones on a sub", 1.0, || e.lock().error.is_some());
        e.play(What::Tone(40.0), 0.0);
        until("tone", 1.0, || e.lock().pos > 0.2);
        e.set_size(Size::Small);
        until("other speaker stops the tone", 1.0, || e.lock().mode == Mode::Idle);
        for (ask, got) in [(500.0, 30.0), (0.0, 1.0), (12.5, 12.5)] {
            e.set_amps(ask);
            assert_eq!(e.lock().amps, got);
        }
        let mut t = e.lock().tuning();
        (t.bands[1], t.low) = (7.5, 55.0);
        e.set_tuning(t);
        e.set_size(Size::Full);
        assert_eq!(e.lock().tuning(), Size::Full.tuning());
        e.save();
        let again = demo(Some(file));
        assert!(again.lock().amps == 12.5 && again.lock().size == Size::Small && again.lock().watts == START_WATTS && again.lock().tuning() == t);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn live_waits_for_sound() {
        let out = Output::new("talon_amp_test2", "Talon Amp (test 2)").unwrap();
        let e = Engine::start(Box::new(|| Ok(Box::new(Demo::new()))), Some(out), None);
        until("answer", 1.0, || e.lock().talon().is_some());
        e.play(What::Live, 0.0);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(e.lock().mode == Mode::Playing && e.lock().error.is_none(), "gave up without sound");
        let mut play = Command::new("ffmpeg").args(["-v", "error", "-re", "-f", "lavfi", "-i", "sine=440:d=1,volume=8", "-f", "pulse", "-device", "talon_amp_test2", "x"]).spawn().unwrap();
        until("sound", 1.5, || e.lock().level() > 0.5);
        play.wait().unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        assert!(e.lock().mode == Mode::Playing && e.lock().error.is_none(), "gave up after the sound");
        assert!(e.lock().talon().unwrap().frames as usize >= START_FILL - 200);
    }

    /// On the real Talon, silent: cargo test live_on_the_talon -- --ignored. Close the app first.
    #[test]
    #[ignore]
    fn live_on_the_talon() {
        let out = Output::new("talon_amp_test", "Talon Amp (test)").unwrap();
        let e = Engine::start(Box::new(|| Ok(Box::new(Can::open("can0")?))), Some(out), None);
        until("answer", 2.0, || e.lock().talon().is_some());
        e.set_watts(MIN_WATTS);
        e.play(What::Live, 0.0);
        until("on", 2.0, || e.lock().talon().is_some_and(|t| t.state == State::On));
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            let s = e.lock().clone();
            assert!(s.mode == Mode::Playing, "stopped {:?} before the end: {:?}", end - Instant::now(), s.error);
            std::thread::sleep(Duration::from_millis(10));
        }
        e.stop();
        until("off", 1.0, || e.lock().talon().is_some_and(|t| t.state == State::Off));
    }

    /// What the Talon can say, and what the user gets to read.
    struct Says(u8, u8);
    impl Bus for Says {
        fn send(&mut self, _: u32, _: &[u8], _: bool) -> Res<()> {
            Ok(())
        }
        fn recv(&mut self, t: Duration) -> Res<Option<(u32, [u8; 8])>> {
            std::thread::sleep(t.min(Duration::from_millis(2)));
            if t.is_zero() {
                return Ok(None);
            }
            let [lo, hi] = 8800u16.to_le_bytes();
            Ok(Some((ID_STAT, [self.0 << 4 | self.1, 0, 0, 0, lo, hi, 0, 80])))
        }
    }

    #[test]
    fn says_what_is_wrong() {
        for (version, state, text) in [(4, 6, "Battery low, 8.8 V"), (4, 2, "too much current"), (4, 5, "Too hot"), (3, 0, "Update amp")] {
            let e = Engine::start(Box::new(move || Ok(Box::new(Says(version, state)))), None, None);
            e.play(What::Tone(200.0), 0.0);
            until(text, 3.0, || e.lock().error.as_ref().is_some_and(|x| x.0.contains(text)));
            until("idle", 1.0, || e.lock().mode == Mode::Idle);
            assert_eq!(e.lock().outdated(), version == 3);
        }
        let e = Engine::start(Box::new(|| Err(Fail::Bus("Plug in".into()))), None, None);
        until("no adapter", 1.0, || e.lock().error.is_some());
        assert!(e.lock().talon().is_none());
    }
}
