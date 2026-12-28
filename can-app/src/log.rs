//! ~/.local/state/talon-amp/log.txt: what happened, for when something goes wrong.
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Mutex<File>> = OnceLock::new();

pub fn start() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    let path = base.join("talon-amp/log.txt");
    std::fs::create_dir_all(path.parent()?).ok()?;
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(&path, path.with_extension("old.txt"));
    }
    let f = File::options().create(true).append(true).open(&path).ok()?;
    let _ = FILE.set(Mutex::new(f));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        write(&format!("crash in {}: {p}", std::thread::current().name().unwrap_or("a thread")));
        before(p);
    }));
    Some(path)
}

pub fn write(text: &str) {
    if let Some(f) = FILE.get() {
        let mut t: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&libc::time(std::ptr::null_mut()), &mut t) };
        let (y, m, d) = (t.tm_year + 1900, t.tm_mon + 1, t.tm_mday);
        let line = format!("{y}-{m:02}-{d:02} {:02}:{:02}:{:02}  {}\n", t.tm_hour, t.tm_min, t.tm_sec, text.replace('\n', " "));
        let _ = f.lock().unwrap_or_else(|e| e.into_inner()).write_all(line.as_bytes());
    }
}
