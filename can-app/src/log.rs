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

#[cfg(target_os = "android")]
fn system(text: &str) {
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(level: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
    }
    if let Ok(t) = std::ffi::CString::new(text) {
        unsafe { __android_log_write(4, c"TalonAmp".as_ptr(), t.as_ptr()) };
    }
}

pub fn write(text: &str) {
    #[cfg(target_os = "android")]
    system(text);
    if let Some(f) = FILE.get() {
        let mut t: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&libc::time(std::ptr::null_mut()), &mut t) };
        let (y, m, d) = (t.tm_year + 1900, t.tm_mon + 1, t.tm_mday);
        let line = format!("{y}-{m:02}-{d:02} {:02}:{:02}:{:02}  {}\n", t.tm_hour, t.tm_min, t.tm_sec, text.replace('\n', " "));
        let _ = f.lock().unwrap_or_else(|e| e.into_inner()).write_all(line.as_bytes());
    }
}
