//! Safe RAII macOS FFI wrappers for macOS inbox `/usr/lib/libsqlite3.dylib`,
//! `CoreFoundation.framework` (Unicode NFC normalization & CP950/Big5 conversion),
//! POSIX `mmap(2)` shared read-only lexicon mapping, and `localtime_r`.
//!
//! Zero external crates: links strictly to macOS inbox system libraries.

use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::os::raw::{c_char, c_double, c_int, c_long, c_void};
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::ptr;

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_ROW: c_int = 100;
pub const SQLITE_DONE: c_int = 101;

pub const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
pub const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
pub const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
pub const SQLITE_OPEN_FULLMUTEX: c_int = 0x0001_0000;

const SQLITE_TRANSIENT: usize = usize::MAX; // ((sqlite3_destructor_type)-1)

#[repr(C)]
pub struct Sqlite3Raw {
    _private: [u8; 0],
}

#[repr(C)]
pub struct Sqlite3StmtRaw {
    _private: [u8; 0],
}

#[link(name = "sqlite3")]
extern "C" {
    fn sqlite3_libversion() -> *const c_char;
    #[cfg(test)]
    fn sqlite3_libversion_number() -> c_int;
    fn sqlite3_open_v2(
        filename: *const c_char,
        pp_db: *mut *mut Sqlite3Raw,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close_v2(db: *mut Sqlite3Raw) -> c_int;
    fn sqlite3_exec(
        db: *mut Sqlite3Raw,
        sql: *const c_char,
        callback: *mut c_void,
        arg: *mut c_void,
        errmsg: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_free(ptr: *mut c_void);
    fn sqlite3_prepare_v2(
        db: *mut Sqlite3Raw,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut Sqlite3StmtRaw,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut Sqlite3StmtRaw) -> c_int;
    fn sqlite3_reset(stmt: *mut Sqlite3StmtRaw) -> c_int;
    fn sqlite3_clear_bindings(stmt: *mut Sqlite3StmtRaw) -> c_int;
    fn sqlite3_finalize(stmt: *mut Sqlite3StmtRaw) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut Sqlite3StmtRaw,
        idx: c_int,
        val: *const c_char,
        n_bytes: c_int,
        destructor: usize,
    ) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut Sqlite3StmtRaw, idx: c_int, val: i64) -> c_int;
    fn sqlite3_bind_double(stmt: *mut Sqlite3StmtRaw, idx: c_int, val: c_double) -> c_int;
    fn sqlite3_column_text(stmt: *mut Sqlite3StmtRaw, col: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut Sqlite3StmtRaw, col: c_int) -> c_int;
    fn sqlite3_column_int64(stmt: *mut Sqlite3StmtRaw, col: c_int) -> i64;
    fn sqlite3_column_double(stmt: *mut Sqlite3StmtRaw, col: c_int) -> c_double;
    fn sqlite3_changes(db: *mut Sqlite3Raw) -> c_int;
    fn sqlite3_errmsg(db: *mut Sqlite3Raw) -> *const c_char;
    fn sqlite3_busy_timeout(db: *mut Sqlite3Raw, ms: c_int) -> c_int;
}

pub fn sqlite_libversion() -> String {
    unsafe {
        let p = sqlite3_libversion();
        if p.is_null() {
            return String::new();
        }
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

#[cfg(test)]
pub fn sqlite_libversion_number() -> i32 {
    unsafe { sqlite3_libversion_number() }
}

pub struct SqliteDb {
    raw: *mut Sqlite3Raw,
}

// SqliteDb is always opened with SQLITE_OPEN_FULLMUTEX and guarded by a Rust Mutex.
unsafe impl Send for SqliteDb {}

impl SqliteDb {
    pub fn open_readonly(path: &str) -> Result<Self, String> {
        Self::open_with_flags(path, SQLITE_OPEN_READONLY | SQLITE_OPEN_FULLMUTEX)
    }

    pub fn open_readwrite_create(path: &str) -> Result<Self, String> {
        Self::open_with_flags(
            path,
            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX,
        )
    }

    fn open_with_flags(path: &str, flags: c_int) -> Result<Self, String> {
        let c_path = CString::new(path).map_err(|_| "NUL byte in SQLite path".to_string())?;
        let mut raw: *mut Sqlite3Raw = ptr::null_mut();
        let rc = unsafe { sqlite3_open_v2(c_path.as_ptr(), &mut raw, flags, ptr::null()) };
        if rc != SQLITE_OK || raw.is_null() {
            let err = if !raw.is_null() {
                let msg = unsafe {
                    let p = sqlite3_errmsg(raw);
                    if p.is_null() {
                        format!("sqlite3_open_v2 failed ({rc})")
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                };
                unsafe {
                    sqlite3_close_v2(raw);
                }
                msg
            } else {
                format!("sqlite3_open_v2 failed ({rc})")
            };
            return Err(err);
        }
        Ok(Self { raw })
    }

    pub fn busy_timeout(&self, ms: i32) {
        unsafe {
            sqlite3_busy_timeout(self.raw, ms);
        }
    }

    pub fn last_error(&self) -> String {
        unsafe {
            let p = sqlite3_errmsg(self.raw);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    pub fn changes(&self) -> i32 {
        unsafe { sqlite3_changes(self.raw) }
    }

    pub fn execute(&self, sql: &str) -> Result<(), String> {
        let c_sql = CString::new(sql).map_err(|_| "NUL byte in SQL".to_string())?;
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe {
            sqlite3_exec(
                self.raw,
                c_sql.as_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut err_ptr,
            )
        };
        if rc != SQLITE_OK {
            let msg = if !err_ptr.is_null() {
                let s = unsafe { CStr::from_ptr(err_ptr).to_string_lossy().into_owned() };
                unsafe {
                    sqlite3_free(err_ptr as *mut c_void);
                }
                s
            } else {
                self.last_error()
            };
            return Err(format!("SQLite exec failed ({rc}): {msg}"));
        }
        if !err_ptr.is_null() {
            unsafe {
                sqlite3_free(err_ptr as *mut c_void);
            }
        }
        Ok(())
    }

    pub fn prepare<'a>(&'a self, sql: &str) -> Result<SqliteStmt<'a>, String> {
        let c_sql = CString::new(sql).map_err(|_| "NUL byte in SQL".to_string())?;
        let mut stmt: *mut Sqlite3StmtRaw = ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(self.raw, c_sql.as_ptr(), -1, &mut stmt, ptr::null_mut())
        };
        if rc != SQLITE_OK || stmt.is_null() {
            return Err(format!(
                "SQLite prepare failed ({rc}): {}",
                self.last_error()
            ));
        }
        Ok(SqliteStmt {
            raw: stmt,
            _db: self,
        })
    }

    pub fn has_table(&self, name: &str) -> Result<bool, String> {
        let mut st = self.prepare(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=? LIMIT 1",
        )?;
        st.bind_text(1, name)?;
        Ok(st.step()? == StepResult::Row)
    }

    pub fn enable_wal_or_fallback(&self) {
        let _ = self.execute("PRAGMA journal_mode = WAL;");
        let _ = self.execute("PRAGMA synchronous = NORMAL;");
    }
}

impl Drop for SqliteDb {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                sqlite3_close_v2(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    Row,
    Done,
}

pub struct SqliteStmt<'a> {
    raw: *mut Sqlite3StmtRaw,
    _db: &'a SqliteDb,
}

impl<'a> SqliteStmt<'a> {
    pub fn reset(&mut self) {
        unsafe {
            sqlite3_reset(self.raw);
            sqlite3_clear_bindings(self.raw);
        }
    }

    pub fn bind_text(&mut self, idx: i32, value: &str) -> Result<(), String> {
        let len = i32::try_from(value.len()).map_err(|_| "bind text too large".to_string())?;
        let ptr = if value.is_empty() {
            b"\0".as_ptr() as *const c_char
        } else {
            value.as_ptr() as *const c_char
        };
        let rc = unsafe { sqlite3_bind_text(self.raw, idx, ptr, len, SQLITE_TRANSIENT) };
        if rc != SQLITE_OK {
            return Err(format!("bind_text({idx}) failed ({rc})"));
        }
        Ok(())
    }

    pub fn bind_i64(&mut self, idx: i32, value: i64) -> Result<(), String> {
        let rc = unsafe { sqlite3_bind_int64(self.raw, idx, value) };
        if rc != SQLITE_OK {
            return Err(format!("bind_i64({idx}) failed ({rc})"));
        }
        Ok(())
    }

    pub fn bind_f64(&mut self, idx: i32, value: f64) -> Result<(), String> {
        let rc = unsafe { sqlite3_bind_double(self.raw, idx, value) };
        if rc != SQLITE_OK {
            return Err(format!("bind_f64({idx}) failed ({rc})"));
        }
        Ok(())
    }

    pub fn step(&mut self) -> Result<StepResult, String> {
        let rc = unsafe { sqlite3_step(self.raw) };
        match rc {
            SQLITE_ROW => Ok(StepResult::Row),
            SQLITE_DONE => Ok(StepResult::Done),
            other => Err(format!(
                "sqlite3_step failed ({other}): {}",
                self._db.last_error()
            )),
        }
    }

    pub fn col_text(&self, col: i32) -> String {
        unsafe {
            let p = sqlite3_column_text(self.raw, col);
            if p.is_null() {
                return String::new();
            }
            let len = sqlite3_column_bytes(self.raw, col);
            if len <= 0 {
                return String::new();
            }
            let slice = std::slice::from_raw_parts(p, len as usize);
            String::from_utf8_lossy(slice).into_owned()
        }
    }

    pub fn col_i64(&self, col: i32) -> i64 {
        unsafe { sqlite3_column_int64(self.raw, col) }
    }

    pub fn col_f64(&self, col: i32) -> f64 {
        unsafe { sqlite3_column_double(self.raw, col) }
    }
}

impl<'a> Drop for SqliteStmt<'a> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                sqlite3_finalize(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

// ---------------------------------------------------------------------------
// CoreFoundation wrappers: Unicode NFC normalization & CP950/Big5 codecs
// ---------------------------------------------------------------------------

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFMutableStringRef = *mut c_void;
type CFIndex = isize;
type CFStringEncoding = u32;
type CFStringNormalizationForm = isize;
type Boolean = u8;

const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;
const K_CF_STRING_ENCODING_DOS_CHINESE_TRAD: CFStringEncoding = 0x0423; // Code Page 950 (Big5)
const K_CF_STRING_NORMALIZATION_FORM_C: CFStringNormalizationForm = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct CFRange {
    location: CFIndex,
    length: CFIndex,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: CFStringEncoding,
        is_external_representation: Boolean,
    ) -> CFStringRef;
    fn CFStringCreateMutableCopy(
        alloc: CFAllocatorRef,
        max_length: CFIndex,
        the_string: CFStringRef,
    ) -> CFMutableStringRef;
    fn CFStringNormalize(the_string: CFMutableStringRef, the_form: CFStringNormalizationForm);
    fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    fn CFStringGetBytes(
        the_string: CFStringRef,
        range: CFRange,
        encoding: CFStringEncoding,
        loss_byte: u8,
        is_external_representation: Boolean,
        buffer: *mut u8,
        max_buf_len: CFIndex,
        used_buf_len: *mut CFIndex,
    ) -> CFIndex;
}

struct CfGuard(CFTypeRef);

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CFRelease(self.0);
            }
            self.0 = ptr::null();
        }
    }
}

fn cfstring_to_rust_string(cf_str: CFStringRef) -> Option<String> {
    if cf_str.is_null() {
        return None;
    }
    let len = unsafe { CFStringGetLength(cf_str) };
    if len <= 0 {
        return Some(String::new());
    }
    let range = CFRange {
        location: 0,
        length: len,
    };
    let mut used: CFIndex = 0;
    let converted = unsafe {
        CFStringGetBytes(
            cf_str,
            range,
            K_CF_STRING_ENCODING_UTF8,
            0,
            0,
            ptr::null_mut(),
            0,
            &mut used,
        )
    };
    if converted != len || used < 0 {
        return None;
    }
    let mut buf = vec![0u8; used as usize];
    let mut actual_used: CFIndex = 0;
    let converted2 = unsafe {
        CFStringGetBytes(
            cf_str,
            range,
            K_CF_STRING_ENCODING_UTF8,
            0,
            0,
            buf.as_mut_ptr(),
            used,
            &mut actual_used,
        )
    };
    if converted2 != len || actual_used < 0 {
        return None;
    }
    buf.truncate(actual_used as usize);
    String::from_utf8(buf).ok()
}

/// Normalizes a UTF-8 string to Unicode Normalization Form C (NFC) using macOS inbox
/// `CoreFoundation` `CFStringNormalize`. Maps CJK Compatibility Ideographs (`U+F900..=U+FAFF`,
/// `U+2F800..=U+2FA1F`) to their canonical unified codepoints with zero external crates.
pub fn normalize_nfc(text: &str) -> String {
    if text.is_empty() || text.is_ascii() {
        return text.to_string();
    }
    let Ok(num_bytes) = CFIndex::try_from(text.len()) else {
        return text.to_string();
    };
    let immutable = unsafe {
        CFStringCreateWithBytes(
            ptr::null(),
            text.as_ptr(),
            num_bytes,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    };
    if immutable.is_null() {
        return text.to_string();
    }
    let _imm_guard = CfGuard(immutable);

    let mutable = unsafe { CFStringCreateMutableCopy(ptr::null(), 0, immutable) };
    if mutable.is_null() {
        return text.to_string();
    }
    let _mut_guard = CfGuard(mutable as CFTypeRef);

    unsafe {
        CFStringNormalize(mutable, K_CF_STRING_NORMALIZATION_FORM_C);
    }

    cfstring_to_rust_string(mutable as CFStringRef).unwrap_or_else(|| text.to_string())
}

/// Returns `true` if every character in `text` can be losslessly represented in CP950 (Big5)
/// without best-fit substitution.
pub fn is_cp950_encodable(text: &str) -> bool {
    if text.is_empty() || text.is_ascii() {
        return true;
    }
    let Ok(num_bytes) = CFIndex::try_from(text.len()) else {
        return false;
    };
    let cf_str = unsafe {
        CFStringCreateWithBytes(
            ptr::null(),
            text.as_ptr(),
            num_bytes,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    };
    if cf_str.is_null() {
        return false;
    }
    let _guard = CfGuard(cf_str);

    let cf_len = unsafe { CFStringGetLength(cf_str) };
    if cf_len <= 0 {
        return true;
    }
    let range = CFRange {
        location: 0,
        length: cf_len,
    };
    let mut used: CFIndex = 0;
    let converted = unsafe {
        CFStringGetBytes(
            cf_str,
            range,
            K_CF_STRING_ENCODING_DOS_CHINESE_TRAD,
            0, // lossByte = 0 => strict, stops on first unrepresentable character
            0,
            ptr::null_mut(),
            0,
            &mut used,
        )
    };
    converted == cf_len && used > 0
}

/// Decodes Traditional Chinese Big5 / CP950 bytes strictly using CoreFoundation.
pub fn decode_cp950_strict(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let num_bytes = CFIndex::try_from(bytes.len()).ok()?;
    let cf_str = unsafe {
        CFStringCreateWithBytes(
            ptr::null(),
            bytes.as_ptr(),
            num_bytes,
            K_CF_STRING_ENCODING_DOS_CHINESE_TRAD,
            0,
        )
    };
    if cf_str.is_null() {
        return None;
    }
    let _guard = CfGuard(cf_str);
    cfstring_to_rust_string(cf_str)
}

// ---------------------------------------------------------------------------
// POSIX local time, filesystem stamps, atomic rename, and ReadOnlyMmap
// ---------------------------------------------------------------------------

#[repr(C)]
struct Tm {
    tm_sec: c_int,
    tm_min: c_int,
    tm_hour: c_int,
    tm_mday: c_int,
    tm_mon: c_int,
    tm_year: c_int,
    tm_wday: c_int,
    tm_yday: c_int,
    tm_isdst: c_int,
    tm_gmtoff: c_long,
    tm_zone: *const c_char,
}

const PROT_READ: c_int = 0x01;
const MAP_SHARED: c_int = 0x0001;

extern "C" {
    fn time(tloc: *mut c_long) -> c_long;
    fn localtime_r(timep: *const c_long, result: *mut Tm) -> *mut Tm;
    fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
}

/// Returns current local `(year, month, day, hour, minute, second)`.
pub fn local_date_time() -> (u16, u16, u16, u16, u16, u16) {
    let mut now: c_long = 0;
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 1,
        tm_mon: 0,
        tm_year: 70,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: ptr::null(),
    };
    unsafe {
        time(&mut now);
        localtime_r(&now, &mut tm);
    }
    let year = (tm.tm_year + 1900).clamp(0, u16::MAX as c_int) as u16;
    let month = (tm.tm_mon + 1).clamp(1, 12) as u16;
    let day = tm.tm_mday.clamp(1, 31) as u16;
    let hour = tm.tm_hour.clamp(0, 23) as u16;
    let minute = tm.tm_min.clamp(0, 59) as u16;
    let second = tm.tm_sec.clamp(0, 60) as u16;
    (year, month, day, hour, minute, second)
}

fn metadata_mtime_ns(meta: &fs::Metadata) -> u64 {
    let secs = meta.mtime().max(0) as u64;
    let nsec = meta.mtime_nsec().max(0) as u64;
    secs.saturating_mul(1_000_000_000).saturating_add(nsec)
}

/// Returns `(mtime_ns, file_size_bytes)` or `None` if file absent.
pub fn file_write_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((metadata_mtime_ns(&meta), meta.size()))
}

/// Returns `(dev, ino, mtime_ns, file_size, klm_header_checksum)` for a KLM file
/// using a single open file descriptor (`fstat` + 32-byte header read).
pub fn klm_file_cache_identity(path: &Path) -> Option<(u32, u64, u64, u64, u64)> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let mut hdr = [0u8; 32];
    file.read_exact(&mut hdr).ok()?;
    let header_checksum = u64::from_le_bytes(hdr[24..32].try_into().ok()?);
    Some((
        meta.dev() as u32,
        meta.ino(),
        metadata_mtime_ns(&meta),
        meta.size(),
        header_checksum,
    ))
}

/// Atomically replaces `dst` with `src` using POSIX `rename(2)` with brief retry on transient errors.
pub fn move_file_replace_with_retry(
    src: &Path,
    dst: &Path,
    retries: u32,
    delay_ms: u32,
) -> Result<(), u32> {
    for attempt in 0..=retries {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let raw = err.raw_os_error().unwrap_or(1) as u32;
                let retryable = matches!(
                    err.kind(),
                    ErrorKind::PermissionDenied | ErrorKind::WouldBlock | ErrorKind::Interrupted
                );
                if retryable && attempt < retries {
                    crate::platform::sleep_ms(delay_ms);
                    continue;
                }
                return Err(raw);
            }
        }
    }
    Err(1)
}

/// Zero-copy read-only POSIX `mmap(2)` handle shared across OS processes.
pub struct ReadOnlyMmap {
    file: File,
    base_ptr: *const u8,
    len: usize,
}

// Read-only memory mapping is immutable and safe to read across threads.
unsafe impl Send for ReadOnlyMmap {}
unsafe impl Sync for ReadOnlyMmap {}

impl ReadOnlyMmap {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path)
            .map_err(|e| format!("open failed for '{}': {e}", path.display()))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("fstat failed for '{}': {e}", path.display()))?;
        let file_size = meta.size();
        if file_size == 0 {
            return Err(format!("Empty mmap file '{}'", path.display()));
        }
        let len = isize::try_from(file_size)
            .map_err(|_| format!("Mmap file exceeds isize::MAX: '{}'", path.display()))?
            as usize;

        let map_failed = usize::MAX as *mut c_void;
        let ptr = unsafe {
            mmap(
                ptr::null_mut(),
                len,
                PROT_READ,
                MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr.is_null() || ptr == map_failed {
            let err = std::io::Error::last_os_error();
            return Err(format!("mmap failed for '{}': {err}", path.display()));
        }

        Ok(Self {
            file,
            base_ptr: ptr as *const u8,
            len,
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.base_ptr, self.len) }
    }

    /// Returns `(dev, ino, mtime_ns, file_size, klm_header_checksum)` atomically from
    /// this open mapping's own file descriptor and mapped header view (zero TOCTOU).
    pub fn file_identity(&self) -> Option<(u32, u64, u64, u64, u64)> {
        let bytes = self.as_bytes();
        let hdr_sum_bytes: [u8; 8] = bytes.get(24..32)?.try_into().ok()?;
        let meta = self.file.metadata().ok()?;
        let header_checksum = u64::from_le_bytes(hdr_sum_bytes);
        Some((
            meta.dev() as u32,
            meta.ino(),
            metadata_mtime_ns(&meta),
            meta.size(),
            header_checksum,
        ))
    }
}

impl Drop for ReadOnlyMmap {
    fn drop(&mut self) {
        if !self.base_ptr.is_null() && self.len > 0 {
            unsafe {
                munmap(self.base_ptr as *mut c_void, self.len);
            }
            self.base_ptr = ptr::null();
            self.len = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_macos_normalize_nfc_cjk_compat() {
        // CJK Compatibility Ideograph U+F900 (豈) -> unified U+8C48 (豈)
        assert_eq!(normalize_nfc("\u{F900}"), "\u{8C48}");
        // NFD decomposed Latin e + combining acute -> NFC é
        assert_eq!(normalize_nfc("e\u{0301}"), "\u{00E9}");
        // Already NFC Traditional Chinese stays unchanged
        assert_eq!(normalize_nfc("香港廣東話"), "香港廣東話");
    }

    #[test]
    fn test_macos_cp950_encode_and_decode() {
        // Common Big5 / CP950 characters
        assert!(is_cp950_encodable("日"));
        assert!(is_cp950_encodable("香港"));
        // HKSCS Plane-2 character `𨋢` (U+282E2) is NOT representable in strict CP950
        assert!(!is_cp950_encodable("𨋢"));
        // Simplified-only character not in Big5
        assert!(!is_cp950_encodable("简体"));

        // Valid CP950 Big5 bytes for `香港` (0xAD 0xBB 0xB4 0xE4)
        assert_eq!(
            decode_cp950_strict(&[0xAD, 0xBB, 0xB4, 0xE4]).as_deref(),
            Some("香港")
        );
        // Truncated / invalid CP950 lead byte must fail strictly
        assert_eq!(decode_cp950_strict(&[0xAD]), None);
    }

    #[test]
    fn test_macos_local_date_time_sane() {
        let (y, m, d, hh, mm, ss) = local_date_time();
        assert!(y >= 2024 && y <= 2100);
        assert!((1..=12).contains(&m));
        assert!((1..=31).contains(&d));
        assert!(hh <= 23 && mm <= 59 && ss <= 60);
    }
}
