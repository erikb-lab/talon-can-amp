//! Puts the amp program on the Talon through its CAN loader, like canload.py. See can-loader/README.md.
use crate::can::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const AMP: &str = include_str!("../firmware/amp.hex");
const FIRST_PAGE: u32 = 6;
const LAST_PAGE: u32 = 41;
const STEP: u32 = 0x800;
const BASE: u32 = FIRST_PAGE * STEP;
const END: u32 = (LAST_PAGE + 1) * STEP;
const CODE: u32 = BASE + 0x400;
const CONFIG: u32 = 0x157EC;
const BLANK: u32 = 0xFFFFFF;
const STATUS: [&str; 8] = ["ok", "out of order", "address out of range", "wrong amount of data", "checksum mismatch", "flash write failed", "no valid app", "unknown command"];

pub struct Image {
    words: Vec<u32>,
    crc: u32,
}

pub fn crc32(data: impl Iterator<Item = u8>) -> u32 {
    !data.fold(!0, |c, b| (0..8).fold(c ^ b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB88320 } else { c >> 1 }))
}
fn bytes(words: &[u32]) -> impl Iterator<Item = u8> + '_ {
    words.iter().flat_map(|w| [*w as u8, (*w >> 8) as u8, (*w >> 16) as u8])
}

fn parse_hex(text: &str) -> Result<HashMap<u32, u32>, String> {
    let (mut words, mut base) = (HashMap::new(), 0u32);
    for (n, line) in text.lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty()) {
        let bad = || format!("line {}: bad hex record", n + 1);
        let hex = line.strip_prefix(':').filter(|h| h.is_ascii() && h.len() % 2 == 0).ok_or_else(bad)?;
        let r: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>().map_err(|_| bad())?;
        if r.len() < 5 || r.len() != r[0] as usize + 5 || r.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
            return Err(bad());
        }
        let data = &r[4..r.len() - 1];
        match r[3] {
            0 => {
                for (i, b) in data.iter().enumerate() {
                    let at = base + u32::from_be_bytes([0, 0, r[1], r[2]]) + i as u32;
                    if at % 4 < 3 {
                        let (w, s) = (words.entry(at / 4 * 2).or_insert(BLANK), at % 4 * 8);
                        *w = *w & !(0xFF << s) | (*b as u32) << s;
                    }
                }
            }
            1 => break,
            4 if data.len() == 2 => base = u32::from_be_bytes([data[0], data[1], 0, 0]),
            _ => return Err(bad()),
        }
    }
    Ok(words)
}

impl Image {
    pub fn new(hex: &str) -> Result<Image, String> {
        let words = parse_hex(hex)?;
        let get = |a: u32| words.get(&a).copied().unwrap_or(BLANK);
        if get(0) >> 16 != 4 || !words.contains_key(&2) {
            return Err("no reset vector".into());
        }
        let entry = get(0) & 0xFFFE | (get(2) & 0x7F) << 16;
        let code = CODE..END;
        if !code.contains(&entry) || words.iter().any(|(a, w)| *w != BLANK && (0x200..CONFIG).contains(a) && !code.contains(a)) {
            return Err("not built for the CAN loader".into());
        }
        if words.iter().any(|(a, w)| *a >= CONFIG && w & 0xFF != 0xFF) {
            return Err("sets configuration bits, which belong to the loader".into());
        }
        let used = words.iter().filter(|(a, w)| code.contains(a) && **w != BLANK).map(|(a, _)| *a).max().ok_or("empty")?;
        let n = ((used - BASE) / 2 + 1).next_multiple_of(2);
        let mut img: Vec<u32> = (0..n).map(|i| get(BASE + 2 * i)).collect();
        // Unused interrupts go where most of them go: the compiler's default handler.
        let vectors: Vec<u32> = (4..0x200).step_by(2).map(get).filter(|v| *v != BLANK).collect();
        let default = *vectors.iter().max_by_key(|v| vectors.iter().filter(|w| w == v).count()).ok_or("no vectors")?;
        for slot in 0..254u32 {
            let target = match (slot, get(4 + 2 * slot)) {
                (0, _) => entry,
                (_, BLANK) => default,
                (_, v) => v,
            };
            img[(4 + 2 * slot) as usize] = 0x040000 | target & 0xFFFE;
            img[(5 + 2 * slot) as usize] = target >> 16 & 0x7F;
        }
        img[..4].fill(BLANK);
        let crc = crc32(bytes(&img[4..]));
        Ok(Image { words: img, crc })
    }
}

fn ask(bus: &mut dyn Bus, cmd: &[u8], ms: u64, tries: u32, page: Option<u8>) -> Res<Option<[u8; 8]>> {
    for _ in 0..tries {
        bus.send(ID_CMD, cmd, cmd[0] != 1)?;
        let end = Instant::now() + Duration::from_millis(ms);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match bus.recv(left)? {
                Some((ID_REPLY, r)) if r[0] == cmd[0] | 0x80 && page.is_none_or(|p| r[2] == p) => return Ok(Some(r)),
                _ => {}
            }
        }
    }
    Ok(None)
}

fn good(r: Option<[u8; 8]>, what: &str) -> Res<()> {
    match r {
        None => talon(format!("Update, {what}: no answer from the Talon")),
        Some(r) if r[1] != 0 => talon(format!("Update, {what}: {}", STATUS.get(r[1] as usize).unwrap_or(&"unknown error"))),
        _ => Ok(()),
    }
}

/// tell gets the share done, or None while waiting for the Talon; it may stop us with Err.
pub fn update(bus: &mut dyn Bus, img: &Image, tell: &mut dyn FnMut(Option<f32>) -> Res<()>) -> Res<()> {
    // A running amp restarts into the loader. One without a working program needs its power
    // switched off and on: the loader listens for half a second then.
    let end = Instant::now() + Duration::from_secs(60);
    while ask(bus, &[1], 30, 5, None)?.is_none() {
        tell(None)?;
        if Instant::now() > end {
            return talon("Update: no answer from the Talon");
        }
    }
    // Hellos queued while it was off arrive in a burst; let them pass first.
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end && bus.recv(Duration::from_millis(100))?.is_some() {}

    // From here on, no stopping halfway: it takes a second, and the old program is gone.
    let _ = tell(Some(0.0));
    good(ask(bus, b"\x02LOAD", 500, 4, None)?, "start")?;
    let pages = img.words.chunks(1024).count();
    for (k, chunk) in img.words.chunks(1024).enumerate() {
        let page = FIRST_PAGE as u8 + k as u8;
        let mut words = chunk.to_vec();
        words.resize(1024, BLANK);
        let data: Vec<u8> = bytes(&words).collect();
        let mut commit = vec![4, page];
        commit.extend(crc32(data.iter().copied()).to_le_bytes());
        let mut r = None;
        for _ in 0..8 {
            bus.send(ID_CMD, &[3, page], true)?;
            for part in data.chunks(8) {
                bus.send(ID_DATA, part, true)?;
            }
            r = ask(bus, &commit, 1000, 1, Some(page))?;
            if r.is_some_and(|r| r[1] == 0) {
                break;
            }
        }
        good(r, &format!("page {page}"))?;
        let _ = tell(Some((k + 1) as f32 / pages as f32));
    }
    let n = img.words.len() as u16;
    let mut finish = vec![5];
    finish.extend(n.to_le_bytes());
    finish.extend(img.crc.to_le_bytes());
    good(ask(bus, &finish, 1500, 4, None)?, "final check")?;
    good(ask(bus, &[6], 300, 4, None)?, "restart")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// The same image as canload.py, which is proven on the Talon.
    #[test]
    fn same_image_as_canload() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let py = format!("import sys; sys.dont_write_bytecode = True; sys.path.insert(0, '{root}/can-loader')\nimport canload\nimg, n, crc = canload.make_image(canload.load_hex('{root}/can-app/firmware/amp.hex'))\nprint(n, crc, canload.zlib.crc32(b''.join(w.to_bytes(4, 'little') for w in img)))");
        let out = Command::new("python3").args(["-c", &py]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let i = Image::new(AMP).unwrap();
        let all = crc32(i.words.iter().flat_map(|w| w.to_le_bytes()));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), format!("{} {} {}", i.words.len(), i.crc, all));
    }

    /// A loader that loses one page and answers one commit with a checksum error.
    struct Fake {
        page: u8,
        got: Vec<u8>,
        flash: HashMap<u8, Vec<u8>>,
        replies: Vec<[u8; 8]>,
        faults: u32,
        deaf: u32,
        ran: bool,
    }
    impl Bus for Fake {
        fn send(&mut self, id: u32, d: &[u8], _: bool) -> Res<()> {
            if id == ID_DATA {
                self.got.extend(d);
                return Ok(());
            }
            if self.deaf > 0 {
                self.deaf -= 1;
                return Ok(());
            }
            let mut r = [d[0] | 0x80, 0, 0, 0, 0, 0, 0, 0];
            match d[0] {
                3 => {
                    (self.page, self.got) = (d[1], vec![]);
                    return Ok(());
                }
                4 => {
                    r[2] = d[1];
                    let right = crc32(self.got.iter().copied()).to_le_bytes() == d[2..6] && self.got.len() == 3072 && d[1] == self.page;
                    if self.faults > 0 {
                        self.faults -= 1;
                        r[1] = 4;
                        if self.faults == 0 {
                            return Ok(()); // no answer at all this time
                        }
                    } else {
                        assert!(right);
                        self.flash.insert(self.page, self.got.clone());
                    }
                }
                6 => self.ran = true,
                _ => {}
            }
            self.replies.push(r);
            Ok(())
        }
        fn recv(&mut self, timeout: Duration) -> Res<Option<(u32, [u8; 8])>> {
            if self.replies.is_empty() {
                std::thread::sleep(timeout);
            }
            Ok(self.replies.pop().map(|r| (ID_REPLY, r)))
        }
    }

    #[test]
    fn update_repeats_failed_pages() {
        let img = Image::new(AMP).unwrap();
        let mut bus = Fake { page: 0, got: vec![], flash: HashMap::new(), replies: vec![], faults: 2, deaf: 12, ran: false };
        let (mut waits, mut last) = (0, 0.0);
        update(&mut bus, &img, &mut |p| {
            match p {
                None => waits += 1,
                Some(p) => last = p,
            }
            Ok(())
        })
        .unwrap();
        assert!(bus.ran && waits == 2 && last == 1.0, "{waits} {last}");
        let flat: Vec<u8> = (0..bus.flash.len() as u8).flat_map(|k| bus.flash[&(6 + k)].clone()).collect();
        assert!(flat[..img.words.len() * 3] == bytes(&img.words).collect::<Vec<_>>()[..]);
    }

    #[test]
    fn waiting_can_be_cancelled() {
        let mut bus = Fake { page: 0, got: vec![], flash: HashMap::new(), replies: vec![], faults: 0, deaf: 1000, ran: false };
        assert_eq!(update(&mut bus, &Image::new(AMP).unwrap(), &mut |_| Err(Fail::Changed)), Err(Fail::Changed));
        assert!(bus.flash.is_empty());
    }
}
