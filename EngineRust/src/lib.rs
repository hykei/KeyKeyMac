//! KeyKey 2026 Pure-Rust Linguistic Engine (cross-platform Windows & macOS).
//!
//! Zero external crates: uses Rust `std` plus inbox OS libraries
//! (`winsqlite3` + Win32 on Windows; `libsqlite3` + `CoreFoundation` + POSIX `mmap` on macOS).

pub mod cantonese;
pub mod cin;
pub mod en2zh_hybrid;
pub mod engine;
pub mod ffi;
pub mod klm;
pub mod mandarin;
pub mod platform;
pub mod plist;
pub mod tc2sc;
pub mod user_db;
pub mod viterbi;
