//! The program on a PC: options, installing, one copy at a time.
use crate::engine::Engine;
use crate::sound::Output;
use crate::{can, engine, log, ui};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

const HELP: &str = "Talon Amp: plays music through a Talon SRX.

  talon-amp [FILES]    open the player. While it runs, this PC has an extra sound
                       output, Talon Amp; \"This PC\" plays what is sent there
  --demo               a simulated Talon: no hardware, no sound
  --channel NAME       the CAN adapter, default can0
  --log                print where the log is
  --install            copy it to ~/.local/bin and add it to the app menu";

fn install() -> std::io::Result<()> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or(std::io::Error::other("no HOME"))?);
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(home.join(".local/share"));
    let (bin, apps, icons) = (home.join(".local/bin"), data.join("applications"), data.join("icons/hicolor/scalable/apps"));
    for d in [&bin, &apps, &icons] {
        std::fs::create_dir_all(d)?;
    }
    let (exe, new) = (bin.join("talon-amp"), bin.join(".talon-amp.new"));
    std::fs::copy(std::env::current_exe()?, &new)?;
    std::fs::rename(&new, &exe)?; // works while an older copy is running, too
    std::fs::write(icons.join("talon-amp.svg"), include_str!("../assets/talon-amp.svg"))?;
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Talon Amp\nComment=Play music through a Talon SRX\nExec=\"{}\" %F\nIcon=talon-amp\nCategories=AudioVideo;Audio;Player;\nMimeType=audio/mpeg;audio/flac;audio/ogg;audio/mp4;audio/x-wav;\nStartupWMClass=talon-amp\n",
        exe.display()
    );
    std::fs::write(apps.join("talon-amp.desktop"), entry)?;
    println!("ok installed as {} and in the app menu", exe.display());
    Ok(())
}

/// Two players would fight over the amp. The lock lasts as long as the file is open.
fn only_one(channel: &str) -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let f = std::fs::File::options().create(true).append(true).open(dir.join(format!("talon-amp-{}.lock", channel.replace('/', "_")))).ok()?;
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(f)
}

fn quit(text: &str) -> ! {
    eprintln!("error: {text}");
    let _ = std::process::Command::new("notify-send").args(["-a", "Talon Amp", "Talon Amp", text]).status();
    std::process::exit(1)
}

pub fn main() {
    let (mut demo, mut channel, mut files) = (false, "can0".to_string(), vec![]);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--demo" => demo = true,
            "--channel" => channel = args.next().unwrap_or_else(|| quit("--channel needs a name")),
            "--install" => return install().unwrap_or_else(|e| quit(&format!("Could not install: {e}"))),
            "--log" => return println!("{}", log::start().map_or("no log here".into(), |p| p.display().to_string())),
            "--help" | "-h" => return println!("{HELP}"),
            f if Path::new(f).exists() => files.push(PathBuf::from(f)),
            other => quit(&format!("What is {other}? See --help")),
        }
    }
    let _lock = if demo { None } else { Some(only_one(&channel).unwrap_or_else(|| quit("Talon Amp is already open"))) };
    if !demo && log::start().is_some() {
        log::write(&format!("start, version {}, amp protocol {}", env!("CARGO_PKG_VERSION"), can::PROTOCOL));
    }
    let (name, label) = if demo { ("talon_amp_demo", "Talon Amp (demo)") } else { ("talon_amp", "Talon Amp") };
    let (output, problem) = match Output::new(name, label) {
        Ok(o) => (Some(o), None),
        Err(e) => (None, Some(e)),
    };
    let open: Box<dyn FnMut() -> can::Res<Box<dyn can::Bus>> + Send> = if demo {
        Box::new(|| Ok(Box::new(can::Demo::new())))
    } else {
        Box::new(move || Ok(Box::new(can::Can::open(&channel)?)))
    };
    let engine = Engine::start(open, output, if demo { None } else { engine::settings_file() });
    if let Some(p) = problem {
        engine.complain(p);
    }
    let r = ui::run(engine.clone(), demo, files, Default::default());
    engine.stop(); // let the amp fade out
    let end = std::time::Instant::now() + std::time::Duration::from_millis(700);
    while std::time::Instant::now() < end && engine.lock().talon().is_some_and(|t| t.state == can::State::On) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    log::write("closed");
    if let Err(e) = r {
        quit(&format!("No window: {e}"));
    }
}
