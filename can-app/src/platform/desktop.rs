use super::Picked;
use crate::engine::{Engine, What};
use std::fs::File;
use std::path::Path;

pub const LIVE: &str = "This PC";
pub const LIVE_ON: &str = "Live from this PC";

pub fn live_note(demo: bool) -> String {
    format!("Choose “Talon Amp{}” as the output of an app or the whole PC. About 0.2 s behind the picture.", if demo { " (demo)" } else { "" })
}

pub fn pick(add: impl FnOnce(Picked) + Send + 'static) {
    std::thread::spawn(move || {
        let kinds = ["mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav", "wma", "aiff", "mka", "mp4", "mkv", "webm", "mov"];
        let files = rfd::FileDialog::new().set_title("Add music").add_filter("Sound and video", &kinds).add_filter("All files", &["*"]).pick_files();
        add(files.unwrap_or_default().into_iter().map(|f| (f, None)).collect());
    });
}

pub fn go_live(engine: &Engine) {
    engine.play(What::Live, 0.0);
}

pub fn open(path: &Path) -> Option<File> {
    File::open(path).ok()
}

/// Left, top, right, bottom in pixels: what the system covers.
pub fn covered() -> [f32; 4] {
    [0.0; 4]
}
