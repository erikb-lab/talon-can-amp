//! SocketCAN, the amp's status reports, and a simulated Talon for --demo.
use crate::codec::SAMPLES;
#[cfg(not(target_os = "android"))]
use std::io::Error as Io;
#[cfg(not(target_os = "android"))]
use std::process::Command;
use std::time::{Duration, Instant};

pub const ID_CMD: u32 = 0x5A0;
pub const ID_DATA: u32 = 0x5A1;
pub const ID_REPLY: u32 = 0x5A2;
pub const ID_CTRL: u32 = 0x5A8;
pub const ID_STAT: u32 = 0x5A9;
pub const ID_AUDIO: u32 = 0x5B1;
pub const PROTOCOL: u8 = 4; // must match amp.c
pub const RATE: u32 = 40000;
/// Frames the Talon wants to have before it plays; START_FILL in dsp.h.
pub const START_FILL: usize = 570;

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// The user asked for something else.
    Changed,
    /// The Talon has a complaint; the bus itself is fine.
    Talon(String),
    /// The adapter is gone or off: open it again.
    Bus(String),
}
pub type Res<T> = Result<T, Fail>;
pub fn talon<T>(text: impl Into<String>) -> Res<T> {
    Err(Fail::Talon(text.into()))
}

pub trait Bus: Send {
    /// wait = false: rather drop the frame than let old commands pile up for a Talon that is off.
    fn send(&mut self, id: u32, data: &[u8], wait: bool) -> Res<()>;
    fn recv(&mut self, timeout: Duration) -> Res<Option<(u32, [u8; 8])>>;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Off,
    On,
    Tripped,
    BadSupply,
    Checking,
    Hot,
    LowBattery,
}

#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub state: State,
    pub gaps: u8, // while checking: the number of the reading
    pub frames: u16,
    pub mv: u16,
    pub amps: f32,
    pub temp: i32,
}

impl Status {
    /// None: another version of amp.c.
    pub fn parse(d: &[u8; 8]) -> Option<Status> {
        use State::*;
        if d[0] >> 4 != PROTOCOL {
            return None;
        }
        Some(Status {
            state: *[Off, On, Tripped, BadSupply, Checking, Hot, LowBattery].get((d[0] & 15) as usize)?,
            gaps: d[1],
            frames: u16::from_le_bytes([d[2], d[3]]),
            mv: u16::from_le_bytes([d[4], d[5]]),
            amps: (d[6] as i8 as f32 / 3.6).max(0.0), // +-15 %
            temp: d[7] as i32 - 50,
        })
    }
    pub fn volts(&self) -> f32 {
        self.mv as f32 / 1000.0
    }
    pub fn fill(&self) -> usize {
        self.frames as usize * SAMPLES
    }
    pub fn trouble(&self) -> String {
        let v = self.volts();
        match self.state {
            State::Off => "The amp switched off".into(),
            State::Tripped => "Switched off: too much current. Raise the battery limit, or check for a short".into(),
            State::BadSupply => format!("{v:.1} V is too much for the amp"),
            State::Hot => "Too hot. Let it cool to 75 °C".into(),
            State::LowBattery => format!("Battery low, {v:.1} V. The amp stops at 9 V. Charge it"),
            State::On | State::Checking => "The amp is busy".into(),
        }
    }
}

#[cfg(not(target_os = "android"))]
pub struct Can {
    fd: libc::c_int,
}

#[cfg(not(target_os = "android"))]
impl Can {
    /// Switches the adapter on first if it is there but down: that is how it comes back after replugging.
    pub fn open(channel: &str) -> Res<Can> {
        let base = format!("/sys/class/net/{channel}");
        let bus = |e: String| Fail::Bus(e);
        let flags = std::fs::read_to_string(format!("{base}/flags")).map_err(|_| bus("Plug in the USB-CAN adapter".into()))?;
        if u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).unwrap_or(0) & 1 == 0 {
            for args in [&["down"][..], &["up", "type", "can", "bitrate", "1000000"], &["txqueuelen", "1000"]] {
                let r = Command::new("sudo").args(["-n", "ip", "link", "set", channel]).args(args).output();
                if !r.is_ok_and(|r| r.status.success()) {
                    return Err(bus(format!("Could not switch on the CAN adapter. Run: sudo ip link set {channel} up type can bitrate 1000000")));
                }
            }
        }
        let last = |what: &str| Fail::Bus(format!("CAN adapter, {what}: {}", Io::last_os_error()));
        unsafe {
            let fd = libc::socket(libc::PF_CAN, libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, libc::CAN_RAW);
            if fd < 0 {
                return Err(last("socket"));
            }
            let can = Can { fd };
            let exact = libc::CAN_SFF_MASK | libc::CAN_EFF_FLAG | libc::CAN_RTR_FLAG;
            let filters = [ID_STAT, ID_REPLY].map(|id| libc::can_filter { can_id: id, can_mask: exact });
            // Few frames in flight: whatever is queued while the Talon is off reaches it when it comes back.
            let room: libc::c_int = 8192;
            for (level, name, value, len) in [
                (libc::SOL_CAN_RAW, libc::CAN_RAW_FILTER, filters.as_ptr() as *const libc::c_void, size_of_val(&filters)),
                (libc::SOL_SOCKET, libc::SO_SNDBUF, &room as *const _ as *const libc::c_void, 4),
            ] {
                if libc::setsockopt(fd, level, name, value, len as u32) < 0 {
                    return Err(last("setup"));
                }
            }
            let name = std::ffi::CString::new(channel).map_err(|_| bus("bad channel name".into()))?;
            let mut addr: libc::sockaddr_can = std::mem::zeroed();
            addr.can_family = libc::AF_CAN as u16;
            addr.can_ifindex = libc::if_nametoindex(name.as_ptr()) as i32;
            if addr.can_ifindex == 0 || libc::bind(fd, &addr as *const _ as *const libc::sockaddr, size_of_val(&addr) as u32) < 0 {
                return Err(last("bind"));
            }
            Ok(can)
        }
    }

    fn poll(&self, events: i16, timeout: Duration) {
        let mut p = libc::pollfd { fd: self.fd, events, revents: 0 };
        let t = libc::timespec { tv_sec: timeout.as_secs() as _, tv_nsec: timeout.subsec_nanos() as _ };
        unsafe { libc::ppoll(&mut p, 1, &t, std::ptr::null()) };
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for Can {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

#[cfg(not(target_os = "android"))]
impl Bus for Can {
    fn send(&mut self, id: u32, data: &[u8], wait: bool) -> Res<()> {
        let mut f: libc::can_frame = unsafe { std::mem::zeroed() };
        (f.can_id, f.can_dlc) = (id, data.len() as u8);
        f.data[..data.len()].copy_from_slice(data);
        let end = Instant::now() + Duration::from_millis(1000);
        loop {
            let size = size_of::<libc::can_frame>();
            if unsafe { libc::write(self.fd, &f as *const _ as *const libc::c_void, size) } == size as isize {
                return Ok(());
            }
            match Io::last_os_error() {
                e if !matches!(e.raw_os_error(), Some(libc::EAGAIN | libc::ENOBUFS | libc::EINTR)) => return Err(Fail::Bus(format!("CAN adapter: {e}"))),
                _ if !wait => return Ok(()),
                _ if Instant::now() > end => return talon("The CAN bus is stuck: check the wires and the amp's power"),
                _ => std::thread::sleep(Duration::from_micros(300)),
            }
        }
    }

    fn recv(&mut self, timeout: Duration) -> Res<Option<(u32, [u8; 8])>> {
        let end = Instant::now() + timeout;
        loop {
            let mut f: libc::can_frame = unsafe { std::mem::zeroed() };
            let n = unsafe { libc::read(self.fd, &mut f as *mut _ as *mut libc::c_void, size_of::<libc::can_frame>()) };
            if n < 0 {
                match Io::last_os_error() {
                    e if !matches!(e.raw_os_error(), Some(libc::EAGAIN | libc::EINTR)) => return Err(Fail::Bus(format!("CAN adapter: {e}"))),
                    _ => {}
                }
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(None);
                }
                self.poll(libc::POLLIN, left);
            } else if f.can_dlc == 8 {
                return Ok(Some((f.can_id, f.data)));
            }
        }
    }
}

/// Behaves like the Talon with amp.c, in real time.
pub struct Demo {
    state: u8,
    fill: f64,
    flowing: bool,
    fed: Instant, // when it last had something to play
    at: Instant,
    next: Instant,
    check: Option<usize>,
    peak: f64,
    limit: f64,
    pub loud: f64,
}

/// Where in a pulse the speaker check measures, us before its end; see amp.c.
pub const MOMENTS: [f64; 5] = [80.0 / 120.0, 1.0, 1.5, 2.0, 2.5];

impl Demo {
    pub fn new() -> Demo {
        Demo { state: 0, fill: 0.0, flowing: false, fed: Instant::now(), at: Instant::now(), next: Instant::now(), check: None, peak: 0.0, limit: 8.0, loud: 0.0 }
    }
    fn run(&mut self) {
        let dt = self.at.elapsed().as_secs_f64();
        self.at = Instant::now();
        if self.state == 1 {
            self.flowing |= self.fill >= (START_FILL * SAMPLES) as f64;
            if self.flowing {
                self.fill = (self.fill - dt * RATE as f64).max(0.0);
                self.flowing = self.fill > 0.0;
                self.fed = Instant::now();
            } else if self.fed.elapsed() > Duration::from_millis(300) {
                self.state = 0;
            }
        }
    }
}

impl Bus for Demo {
    fn send(&mut self, id: u32, d: &[u8], _: bool) -> Res<()> {
        self.run();
        let word = || u16::from_le_bytes([d[1], d[2]]) as f64;
        match (id, d[0]) {
            (ID_AUDIO, _) => {
                self.fill = (self.fill + SAMPLES as f64).min(1023.0 * SAMPLES as f64);
                self.loud += 0.001 * ((d[0] & 15) as f64 / 9.0 - self.loud);
            }
            (ID_CTRL, 1) => {
                std::thread::sleep(Duration::from_millis(130));
                self.run();
                (self.state, self.fill, self.peak) = (1, 0.0, word() / 1000.0);
                (self.flowing, self.fed) = (false, Instant::now());
            }
            (ID_CTRL, 2) => self.peak = word() / 1000.0,
            (ID_CTRL, 3) => (self.state, self.check) = (0, None),
            (ID_CTRL, 4) => self.check = Some(0),
            (ID_CTRL, 5) => self.limit = word() / 10.0,
            _ => {}
        }
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Res<Option<(u32, [u8; 8])>> {
        let wait = self.next.saturating_duration_since(Instant::now());
        std::thread::sleep(wait.min(timeout));
        if wait > timeout {
            return Ok(None);
        }
        self.next = (self.next + Duration::from_millis(20)).max(Instant::now());
        self.run();
        let (mut head, mut a, mut b) = (self.state, 0u8, (self.fill / 7.0) as u16);
        if let Some(n) = self.check {
            std::thread::sleep(Duration::from_millis(120));
            let v = match n {
                0 => 131.3,
                1..=5 => 140.9 - 0.6 * MOMENTS[n - 1],
                6..=10 => 142.9 - 0.6 * MOMENTS[n - 6],
                _ => 0.0,
            };
            (head, a, b) = (4, n as u8, (v * 16.0) as u16);
            self.check = if n < 11 { Some(n + 1) } else { None };
        }
        let amps = if self.state == 1 { (self.peak * self.loud).powi(2) / 5.0 / 12.0 } else { 0.0 };
        let [lo, hi] = b.to_le_bytes();
        let [vl, vh] = 12380u16.to_le_bytes();
        Ok(Some((ID_STAT, [PROTOCOL << 4 | head, a, lo, hi, vl, vh, (amps.min(self.limit) * 3.6) as u8, 88])))
    }
}
