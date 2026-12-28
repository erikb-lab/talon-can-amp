//! Talks to MainActivity.java and PlayService.java.
use super::Picked;
use crate::can::{Bus, Demo, Fail, Res};
use crate::engine::{Engine, Mode, What};
use crate::{log, sound, ui, usb};
use winit::platform::android::activity::AndroidApp;
use jni::objects::{GlobalRef, JClass, JFloatArray, JObject, JObjectArray, JString, JValue, JValueOwned};
use jni::{JNIEnv, JavaVM};
use nusb::MaybeFuture;
use std::fs::File;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const LIVE: &str = "This phone";
pub const LIVE_ON: &str = "Live from this phone";

static JAVA: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();
static ENGINE: OnceLock<Engine> = OnceLock::new();
type Add = Box<dyn FnOnce(Picked) + Send>;
static PICKING: Mutex<Option<Add>> = Mutex::new(None);
static COVERED: [AtomicI32; 4] = [const { AtomicI32::new(0) }; 4];

pub fn live_note(_: bool) -> String {
    "Plays what other apps play. Turn the phone's own volume down. Some apps, such as Spotify, do not allow it.".into()
}
pub fn covered() -> [f32; 4] {
    std::array::from_fn(|i| COVERED[i].load(Relaxed) as f32)
}

/// Calls a method of the activity. None if Java threw something, which then is in the system log.
fn call<R>(name: &str, sig: &str, args: &dyn Fn(&mut JNIEnv) -> jni::errors::Result<Vec<JValueOwned<'static>>>, then: impl FnOnce(JValueOwned) -> jni::errors::Result<R>) -> Option<R> {
    let (vm, activity) = JAVA.get()?;
    let mut env = vm.attach_current_thread_permanently().ok()?;
    let made = args(&mut env).ok()?;
    let refs: Vec<JValue> = made.iter().map(|a| a.borrow()).collect();
    let r = env.call_method(activity, name, sig, &refs).and_then(then);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    if let Err(e) = &r {
        log::write(&format!("problem: {name}: {e}"));
    }
    r.ok()
}
/// Our threads never return to Java, so local references would pile up: make them global and wrap.
fn text(env: &mut JNIEnv, s: &str) -> jni::errors::Result<JValueOwned<'static>> {
    let s = env.new_string(s)?;
    // Safe: used and freed within one call of `call`, on the same thread.
    Ok(JValueOwned::Object(unsafe { JObject::from_raw(s.into_raw()) }))
}

pub fn pick(add: impl FnOnce(Picked) + Send + 'static) {
    *PICKING.lock().unwrap() = Some(Box::new(add));
    call("pick", "()V", &|_| Ok(vec![]), |r| r.v());
}
pub fn go_live(_: &Engine) {
    // Asks the user; onCapture below then starts the engine.
    call("capture", "()V", &|_| Ok(vec![]), |r| r.v());
}
pub fn open(path: &Path) -> Option<File> {
    let uri = path.to_str()?;
    if !uri.starts_with("content:") {
        return File::open(path).ok();
    }
    let (vm, _) = JAVA.get()?;
    let mut env = vm.attach_current_thread_permanently().ok()?;
    let fd = env.with_local_frame(8, |_| Ok::<_, jni::errors::Error>(call("openUri", "(Ljava/lang/String;)I", &|e| Ok(vec![text(e, uri)?]), |r| r.i()))).ok()??;
    (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
}

fn open_adapter() -> Res<Box<dyn Bus>> {
    let bus = |t: &str| Fail::Bus(t.into());
    match call("openAdapter", "()I", &|_| Ok(vec![]), |r| r.i()) {
        Some(fd) if fd >= 0 => {
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            let e = |e: nusb::Error| Fail::Bus(format!("CAN adapter: {e}"));
            let interface = nusb::Device::from_fd(fd).wait().map_err(e)?.detach_and_claim_interface(0).wait().map_err(e)?;
            Ok(Box::new(usb::UsbCan::new(interface)?))
        }
        Some(-2) => Err(bus("Allow Talon Amp to use the CAN adapter")),
        _ => Err(bus("Plug in the USB-CAN adapter")),
    }
}

/// Keeps the notification, and with it our life in the background, in step with the engine.
fn follow(engine: Engine) {
    let mut told = (0, String::new());
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let now = {
            let s = engine.lock();
            match (s.mode, s.what) {
                (Mode::Playing, Some(What::Live)) => (2, LIVE_ON.to_string()),
                (Mode::Playing, Some(What::Tone(hz))) => (1, format!("{hz} Hz")),
                (Mode::Playing, _) => (1, s.track().map(|t| t.title.clone()).unwrap_or_default()),
                _ => (0, String::new()),
            }
        };
        if now != told {
            let (vm, _) = JAVA.get().unwrap();
            if let Ok(mut env) = vm.attach_current_thread_permanently() {
                let _ = env.with_local_frame(8, |_| {
                    call("playing", "(ILjava/lang/String;)V", &|e| Ok(vec![JValueOwned::Int(now.0), text(e, &now.1)?]), |r| r.v());
                    Ok::<_, jni::errors::Error>(())
                });
            }
            told = now;
        }
    }
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    // The window library can start only once in a process. MainActivity ends the process with the
    // window, so this is only a safeguard.
    if ENGINE.get().is_some() {
        std::process::exit(0);
    }
    unsafe {
        let vm = JavaVM::from_raw(app.vm_as_ptr().cast()).expect("a VM");
        let env = vm.attach_current_thread_permanently().expect("attached");
        let activity = env.new_global_ref(JObject::from_raw(app.activity_as_ptr().cast())).expect("activity");
        drop(env);
        let _ = JAVA.set((vm, activity));
        if let Some(dir) = app.internal_data_path() {
            std::env::set_var("XDG_CONFIG_HOME", &dir);
            std::env::set_var("XDG_STATE_HOME", &dir);
        }
    }
    log::start();
    log::write(&format!("start, version {}, amp protocol {}", env!("CARGO_PKG_VERSION"), crate::can::PROTOCOL));
    // For trying it without hardware, on a debug build, with the songs in that folder:
    // adb shell run-as io.github.erikblab.talonamp mkdir files/demo
    let songs = std::env::var_os("XDG_STATE_HOME").and_then(|d| std::fs::read_dir(Path::new(&d).join("demo")).ok());
    let demo = songs.is_some();
    let songs = songs.into_iter().flatten().flatten().map(|f| f.path()).collect();
    let open: Box<dyn FnMut() -> Res<Box<dyn Bus>> + Send> = if demo { Box::new(|| Ok(Box::new(Demo::new()))) } else { Box::new(open_adapter) };
    let engine = Engine::start(open, sound::Output::new("", "").ok(), crate::engine::settings_file());
    let _ = ENGINE.set(engine.clone());
    let e = engine.clone();
    std::thread::spawn(move || follow(e));
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    if let Err(e) = ui::run(engine, demo, songs, options) {
        log::write(&format!("problem: no window: {e}"));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_erikblab_talonamp_MainActivity_onFiles(mut env: JNIEnv, _: JClass, uris: JObjectArray, names: JObjectArray) {
    let mut files: Picked = vec![];
    for i in 0..env.get_array_length(&uris).unwrap_or(0) {
        let mut get = |a: &JObjectArray| -> Option<String> {
            let s = JString::from(env.get_object_array_element(a, i).ok()?);
            env.get_string(&s).ok().map(|s| s.into())
        };
        if let Some(uri) = get(&uris) {
            files.push((uri.into(), get(&names)));
        }
    }
    if let Some(add) = PICKING.lock().unwrap().take() {
        std::thread::spawn(move || add(files));
    }
}

/// Capturing what other apps play has started, or the user or the system said no.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_erikblab_talonamp_PlayService_onCapture(mut env: JNIEnv, _: JClass, ok: u8, why: JString) {
    let Some(engine) = ENGINE.get() else { return };
    if ok != 0 {
        engine.play(What::Live, 0.0);
    } else {
        engine.complain(env.get_string(&why).map(|s| s.into()).unwrap_or("Could not listen to this phone".into()));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_erikblab_talonamp_PlayService_push(env: JNIEnv, _: JClass, data: JFloatArray, n: i32) {
    let mut buf = [0f32; 1920];
    let n = (n.max(0) as usize).min(buf.len());
    if env.get_float_array_region(&data, 0, &mut buf[..n]).is_ok() {
        sound::phone_plays(&buf[..n]);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_erikblab_talonamp_PlayService_onStop(_: JNIEnv, _: JClass) {
    if let Some(e) = ENGINE.get() {
        e.stop();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_erikblab_talonamp_MainActivity_onCovered(_: JNIEnv, _: JClass, l: i32, t: i32, r: i32, b: i32) {
    for (a, v) in COVERED.iter().zip([l, t, r, b]) {
        a.store(v, Relaxed);
    }
}
