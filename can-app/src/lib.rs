mod can;
mod codec;
mod engine;
mod flash;
mod log;
#[cfg(target_os = "android")]
mod media;
mod platform;
mod sound;
mod tune;
#[cfg(any(test, target_os = "android"))]
mod usb;
mod ui;

#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(not(target_os = "android"))]
pub use desktop::main;
