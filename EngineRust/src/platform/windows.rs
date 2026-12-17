//! Safe RAII Windows FFI wrappers for Windows 11 inbox `winsqlite3.dll`
//! and Win32 `kernel32.dll` (`CreateFileMappingW`, `MapViewOfFile`, atomic replace).
//!
//! CRITICAL ABI NOTE: On 32-bit Windows (`i686-pc-windows-msvc`), both `winsqlite3.dll`
//! and `kernel32.dll` export `__stdcall` (`WINAPI`), so every extern block MUST use
//! `extern "system"` (never `extern "C"`).

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double, c_int, c_void};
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

#[link(name = "winsqlite3")]
extern "system" {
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
        // Ignore error if filesystem/sandbox does not support WAL (e.g. read-only or FAT).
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
// Win32 kernel32.dll wrappers: ReadOnlyMmap, atomic MoveFileExW, NTFS FILETIME
// ---------------------------------------------------------------------------

type Handle = isize;
const INVALID_HANDLE_VALUE: Handle = -1;
const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_DELETE: u32 = 0x0000_0004;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const PAGE_READONLY: u32 = 0x02;
const FILE_MAP_READ: u32 = 0x0004;
const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
const GET_FILE_EX_INFO_STANDARD: i32 = 0;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Win32FileAttributeData {
    attributes: u32,
    creation_time: FileTime,
    last_access_time: FileTime,
    last_write_time: FileTime,
    file_size_high: u32,
    file_size_low: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct ByHandleFileInformation {
    file_attributes: u32,
    creation_time: FileTime,
    last_access_time: FileTime,
    last_write_time: FileTime,
    volume_serial_number: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index_high: u32,
    file_index_low: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *const c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: Handle,
    ) -> Handle;
    fn GetFileSizeEx(h_file: Handle, lp_file_size: *mut i64) -> c_int;
    fn CreateFileMappingW(
        h_file: Handle,
        lp_attributes: *const c_void,
        fl_protect: u32,
        dw_max_size_high: u32,
        dw_max_size_low: u32,
        lp_name: *const u16,
    ) -> Handle;
    fn MapViewOfFile(
        h_file_mapping_object: Handle,
        dw_desired_access: u32,
        dw_file_offset_high: u32,
        dw_file_offset_low: u32,
        dw_number_of_bytes_to_map: usize,
    ) -> *const c_void;
    fn UnmapViewOfFile(lp_base_address: *const c_void) -> c_int;
    fn CloseHandle(h_object: Handle) -> c_int;
    fn MoveFileExW(
        lp_existing_file_name: *const u16,
        lp_new_file_name: *const u16,
        dw_flags: u32,
    ) -> c_int;
    fn GetFileAttributesExW(
        lp_file_name: *const u16,
        f_info_level_id: i32,
        lp_file_information: *mut Win32FileAttributeData,
    ) -> c_int;
    fn GetFileInformationByHandle(
        h_file: Handle,
        lp_file_information: *mut ByHandleFileInformation,
    ) -> c_int;
    fn ReadFile(
        h_file: Handle,
        lp_buffer: *mut u8,
        n_number_of_bytes_to_read: u32,
        lp_number_of_bytes_read: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> c_int;
    fn GetLastError() -> u32;
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: c_int,
        lp_wide_char_str: *mut u16,
        cch_wide_char: c_int,
    ) -> c_int;
    fn WideCharToMultiByte(
        code_page: u32,
        dw_flags: u32,
        lp_wide_char_str: *const u16,
        cch_wide_char: c_int,
        lp_multi_byte_str: *mut u8,
        cb_multi_byte: c_int,
        lp_default_char: *const u8,
        lp_used_default_char: *mut c_int,
    ) -> c_int;
    fn GetLocalTime(lp_system_time: *mut SystemTimeWin32);
    fn NormalizeString(
        norm_form: c_int,
        lp_src_string: *const u16,
        cw_src_length: c_int,
        lp_dst_string: *mut u16,
        cw_dst_length: c_int,
    ) -> c_int;
}

#[repr(C)]
#[derive(Default)]
struct SystemTimeWin32 {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

/// Returns current Windows local `(year, month, day, hour, minute, second)`.
pub fn local_date_time() -> (u16, u16, u16, u16, u16, u16) {
    let mut st = SystemTimeWin32::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    (st.year, st.month, st.day, st.hour, st.minute, st.second)
}

const CP_BIG5: u32 = 950;
const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;
const WC_NO_BEST_FIT_CHARS: u32 = 0x0000_0400;
const NORMALIZATION_C: c_int = 1;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// Normalizes a UTF-8 string to Unicode Normalization Form C (NFC) using Windows 11 inbox
/// `kernel32!NormalizeString`. Maps CJK Compatibility Ideographs (`U+F900..=U+FAFF`,
/// `U+2F800..=U+2FA1F`) to their canonical unified codepoints with zero external crates.
pub fn normalize_nfc(text: &str) -> String {
    if text.is_empty() || text.is_ascii() {
        return text.to_string();
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let Ok(src_len) = c_int::try_from(wide.len()) else {
        return text.to_string();
    };
    if src_len <= 0 {
        return text.to_string();
    }
    let est = unsafe {
        NormalizeString(
            NORMALIZATION_C,
            wide.as_ptr(),
            src_len,
            ptr::null_mut(),
            0,
        )
    };
    if est <= 0 {
        return text.to_string();
    }
    let mut cap = (est as usize).max(wide.len()).saturating_add(4);
    for _ in 0..3 {
        let Ok(dst_cap) = c_int::try_from(cap) else {
            return text.to_string();
        };
        let mut buf = vec![0u16; cap];
        let written = unsafe {
            NormalizeString(
                NORMALIZATION_C,
                wide.as_ptr(),
                src_len,
                buf.as_mut_ptr(),
                dst_cap,
            )
        };
        if written > 0 {
            buf.truncate(written as usize);
            return String::from_utf16(&buf).unwrap_or_else(|_| text.to_string());
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_INSUFFICIENT_BUFFER {
            let needed = if written < 0 {
                written.unsigned_abs() as usize
            } else {
                0
            };
            cap = needed.max(cap.saturating_mul(2)).saturating_add(8);
            continue;
        }
        break;
    }
    text.to_string()
}

/// Returns `true` if every character in `text` can be losslessly represented in CP950 (Big5)
/// without best-fit substitution (matching upstream `WVEncodingService` `"BIG-5"` filter).
pub fn is_cp950_encodable(text: &str) -> bool {
    if text.is_empty() || text.is_ascii() {
        return true;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let Ok(cch) = c_int::try_from(wide.len()) else {
        return false;
    };
    let mut used_default: c_int = 0;
    let needed = unsafe {
        WideCharToMultiByte(
            CP_BIG5,
            WC_NO_BEST_FIT_CHARS,
            wide.as_ptr(),
            cch,
            ptr::null_mut(),
            0,
            ptr::null(),
            &mut used_default,
        )
    };
    if needed <= 0 || used_default != 0 {
        return false;
    }
    let mut buf = vec![0u8; needed as usize];
    used_default = 0;
    let written = unsafe {
        WideCharToMultiByte(
            CP_BIG5,
            WC_NO_BEST_FIT_CHARS,
            wide.as_ptr(),
            cch,
            buf.as_mut_ptr(),
            needed,
            ptr::null(),
            &mut used_default,
        )
    };
    written > 0 && used_default == 0
}

/// Decodes Traditional Chinese Big5 / CP950 / HKSCS bytes strictly using Win32 `MultiByteToWideChar`.
pub fn decode_cp950_strict(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let cb = c_int::try_from(bytes.len()).ok()?;
    let needed = unsafe {
        MultiByteToWideChar(
            CP_BIG5,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            cb,
            ptr::null_mut(),
            0,
        )
    };
    if needed <= 0 {
        return None;
    }
    let mut wide = vec![0u16; needed as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_BIG5,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            cb,
            wide.as_mut_ptr(),
            needed,
        )
    };
    if written <= 0 {
        return None;
    }
    wide.truncate(written as usize);
    String::from_utf16(&wide).ok()
}

pub fn to_wide_nul(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

/// Returns `(ntfs_100ns_write_time, file_size_bytes)` or `None` if file absent.
pub fn file_write_stamp(path: &Path) -> Option<(u64, u64)> {
    let s = path.to_str()?;
    let w = to_wide_nul(s);
    let mut data = Win32FileAttributeData::default();
    let ok = unsafe {
        GetFileAttributesExW(w.as_ptr(), GET_FILE_EX_INFO_STANDARD, &mut data)
    };
    if ok == 0 {
        return None;
    }
    let write_time = ((data.last_write_time.high as u64) << 32) | (data.last_write_time.low as u64);
    let size = ((data.file_size_high as u64) << 32) | (data.file_size_low as u64);
    Some((write_time, size))
}

/// Returns `(volume_serial, file_index, write_time, file_size, klm_header_checksum)` for a KLM
/// file using an atomic Win32 handle inspection (`GetFileInformationByHandle` + 32-byte header read).
/// Prevents stale mmap cache reuse even if a replacement file preserves path, size, and write time.
pub fn klm_file_cache_identity(path: &Path) -> Option<(u32, u64, u64, u64, u64)> {
    let s = path.to_str()?;
    let w = to_wide_nul(s);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE || h == 0 {
        return None;
    }
    let mut info = ByHandleFileInformation::default();
    let ok_info = unsafe { GetFileInformationByHandle(h, &mut info) };
    let mut hdr = [0u8; 32];
    let mut bytes_read: u32 = 0;
    let ok_read = unsafe {
        ReadFile(
            h,
            hdr.as_mut_ptr(),
            hdr.len() as u32,
            &mut bytes_read,
            ptr::null_mut(),
        )
    };
    unsafe {
        CloseHandle(h);
    }
    if ok_info == 0 || ok_read == 0 || bytes_read < 32 {
        return None;
    }
    let file_index = ((info.file_index_high as u64) << 32) | (info.file_index_low as u64);
    let write_time =
        ((info.last_write_time.high as u64) << 32) | (info.last_write_time.low as u64);
    let size = ((info.file_size_high as u64) << 32) | (info.file_size_low as u64);
    let header_checksum = u64::from_le_bytes(hdr[24..32].try_into().unwrap());
    Some((
        info.volume_serial_number,
        file_index,
        write_time,
        size,
        header_checksum,
    ))
}

/// Atomically replaces `dst` with `src` using `MoveFileExW` with retry on sharing violations.
pub fn move_file_replace_with_retry(src: &Path, dst: &Path, retries: u32, delay_ms: u32) -> Result<(), u32> {
    let src_s = src.to_str().ok_or(87u32)?;
    let dst_s = dst.to_str().ok_or(87u32)?;
    let w_src = to_wide_nul(src_s);
    let w_dst = to_wide_nul(dst_s);
    let flags = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;

    for attempt in 0..=retries {
        let ok = unsafe { MoveFileExW(w_src.as_ptr(), w_dst.as_ptr(), flags) };
        if ok != 0 {
            return Ok(());
        }
        let err = unsafe { GetLastError() };
        // ERROR_ACCESS_DENIED (5) or ERROR_SHARING_VIOLATION (32) or ERROR_LOCK_VIOLATION (33)
        if (err == 5 || err == 32 || err == 33) && attempt < retries {
            crate::platform::sleep_ms(delay_ms);
            continue;
        }
        return Err(err);
    }
    Err(32)
}

/// Zero-copy read-only Win32 `MapViewOfFile` handle shared across OS processes.
pub struct ReadOnlyMmap {
    file_handle: Handle,
    map_handle: Handle,
    base_ptr: *const u8,
    len: usize,
}

// Read-only memory mapping is immutable and safe to read across threads.
unsafe impl Send for ReadOnlyMmap {}
unsafe impl Sync for ReadOnlyMmap {}

impl ReadOnlyMmap {
    pub fn open(path: &Path) -> Result<Self, String> {
        let s = path
            .to_str()
            .ok_or_else(|| "Non-UTF-8 path for mmap".to_string())?;
        let w = to_wide_nul(s);
        let file_handle = unsafe {
            CreateFileW(
                w.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        };
        if file_handle == INVALID_HANDLE_VALUE || file_handle == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("CreateFileW failed for '{s}' (Win32 {err})"));
        }

        let mut file_size: i64 = 0;
        let ok_size = unsafe { GetFileSizeEx(file_handle, &mut file_size) };
        if ok_size == 0 || file_size <= 0 {
            unsafe {
                CloseHandle(file_handle);
            }
            return Err(format!("Empty or unreadable mmap file '{s}'"));
        }
        let len = match isize::try_from(file_size) {
            Ok(v) => v as usize,
            Err(_) => {
                unsafe {
                    CloseHandle(file_handle);
                }
                return Err(format!("Mmap file exceeds isize::MAX address space: '{s}'"));
            }
        };

        let map_handle = unsafe {
            CreateFileMappingW(file_handle, ptr::null(), PAGE_READONLY, 0, 0, ptr::null())
        };
        if map_handle == 0 {
            let err = unsafe { GetLastError() };
            unsafe {
                CloseHandle(file_handle);
            }
            return Err(format!("CreateFileMappingW failed for '{s}' (Win32 {err})"));
        }

        let view = unsafe { MapViewOfFile(map_handle, FILE_MAP_READ, 0, 0, 0) };
        if view.is_null() {
            let err = unsafe { GetLastError() };
            unsafe {
                CloseHandle(map_handle);
                CloseHandle(file_handle);
            }
            return Err(format!("MapViewOfFile failed for '{s}' (Win32 {err})"));
        }

        Ok(Self {
            file_handle,
            map_handle,
            base_ptr: view as *const u8,
            len,
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.base_ptr, self.len) }
    }

    /// Returns `(volume_serial, file_index, write_time, file_size, klm_header_checksum)`
    /// atomically from this open mapping's own file handle and mapped header view (zero TOCTOU).
    pub fn file_identity(&self) -> Option<(u32, u64, u64, u64, u64)> {
        if self.file_handle == 0 || self.file_handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let bytes = self.as_bytes();
        let hdr_sum_bytes: [u8; 8] = bytes.get(24..32)?.try_into().ok()?;
        let mut info = ByHandleFileInformation::default();
        let ok_info = unsafe { GetFileInformationByHandle(self.file_handle, &mut info) };
        if ok_info == 0 {
            return None;
        }
        let file_index = ((info.file_index_high as u64) << 32) | (info.file_index_low as u64);
        let write_time =
            ((info.last_write_time.high as u64) << 32) | (info.last_write_time.low as u64);
        let size = ((info.file_size_high as u64) << 32) | (info.file_size_low as u64);
        let header_checksum = u64::from_le_bytes(hdr_sum_bytes);
        Some((
            info.volume_serial_number,
            file_index,
            write_time,
            size,
            header_checksum,
        ))
    }
}

impl Drop for ReadOnlyMmap {
    fn drop(&mut self) {
        unsafe {
            if !self.base_ptr.is_null() {
                UnmapViewOfFile(self.base_ptr as *const c_void);
                self.base_ptr = ptr::null();
            }
            if self.map_handle != 0 {
                CloseHandle(self.map_handle);
                self.map_handle = 0;
            }
            if self.file_handle != 0 && self.file_handle != INVALID_HANDLE_VALUE {
                CloseHandle(self.file_handle);
                self.file_handle = INVALID_HANDLE_VALUE;
            }
        }
    }
}
