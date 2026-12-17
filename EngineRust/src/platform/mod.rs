//! Cross-platform OS abstraction layer for `keykey_engine`.
//!
//! Zero external crates: uses Rust `std` plus inbox OS system libraries:
//! - Windows: `winsqlite3.dll` + `kernel32.dll` (`platform/windows.rs`)
//! - macOS: `/usr/lib/libsqlite3.dylib` + `CoreFoundation.framework` + POSIX `mmap`/`localtime_r` (`platform/macos.rs`)

use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("keykey_engine currently supports Windows and macOS targets.");

pub fn sleep_ms(ms: u32) {
    std::thread::sleep(Duration::from_millis(ms as u64));
}

pub fn tick_count_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}
