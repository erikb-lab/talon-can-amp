//! What each system does its own way. Everything else in the app is shared.
//! A new system needs these functions, a Bus (can.rs, usb.rs) and an Output (sound.rs).
#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(target_os = "android"))]
pub use desktop::*;

use std::path::PathBuf;
/// A place to read from, and its name if that does not show in the path.
pub type Picked = Vec<(PathBuf, Option<String>)>;
