//! Panic-safe `extern "C"` FFI bridge for `WindowsModern/Core/KeyKeyEngine.cpp`
//! and `WindowsModern/Core/PhraseBridge.cpp`.
//!
//! Every exported function wraps execution in `std::panic::catch_unwind` so a panic
//! never unwinds across the C/TSF boundary. Variable-length results are passed as
//! deterministic little-endian byte buffers (`KkBytes`) freed via `kk_bytes_free`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::slice;

use crate::engine::{AppearanceSettings, EngineRuntime, EngineSession, StepSnapshot};
use crate::mandarin::{BopomofoReadingBuffer, KeyboardLayout};
use crate::plist::PlistFile;
use crate::user_db;
use crate::platform;

#[repr(C)]
pub struct KkBytes {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl KkBytes {
    fn empty() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

    fn from_vec(mut v: Vec<u8>) -> Self {
        let out = Self {
            ptr: v.as_mut_ptr(),
            len: v.len(),
            cap: v.capacity(),
        };
        std::mem::forget(v);
        out
    }

    fn from_string(s: String) -> Self {
        Self::from_vec(s.into_bytes())
    }
}

pub struct KkRuntime(EngineRuntime);
pub struct KkSession(EngineSession);
pub struct KkPlist(PlistFile);

unsafe fn slice_to_str<'a>(ptr: *const u8, len: usize) -> &'a str {
    if ptr.is_null() || len == 0 || len > (isize::MAX as usize) {
        return "";
    }
    let bytes = slice::from_raw_parts(ptr, len);
    std::str::from_utf8(bytes).unwrap_or("")
}

fn push_u8(buf: &mut Vec<u8>, v: u8) {
    buf.push(v);
}

fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_i32(buf: &mut Vec<u8>, v: i32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_str(buf: &mut Vec<u8>, s: &str) {
    push_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

fn encode_appearance(a: &AppearanceSettings) -> Vec<u8> {
    let mut b = Vec::with_capacity(192);
    push_u8(&mut b, a.horizontal_candidate_panel as u8);
    push_str(&mut b, &a.theme_mode);
    push_u32(&mut b, a.candidate_font_size as u32);
    push_u8(&mut b, a.show_notify_window as u8);
    push_u8(&mut b, a.ignore_shift_toggle as u8);
    push_u8(&mut b, a.caps_lock_alphanumeric as u8);
    push_str(&mut b, &a.initial_input_mode);
    push_str(&mut b, &a.chinese_converter_toggle_key);
    push_str(&mut b, &a.ui_language);
    push_u8(&mut b, a.toggle_im_with_ctrl_backslash as u8);
    push_str(&mut b, &a.repeat_last_commit_text_key);
    push_str(&mut b, &a.one_key_trigger);
    push_u8(&mut b, a.play_sound_on_typing_error as u8);
    push_u8(&mut b, a.show_floating_bar as u8);
    push_u8(&mut b, a.floating_bar_mini_mode as u8);
    push_i32(&mut b, a.floating_bar_pos_x);
    push_i32(&mut b, a.floating_bar_pos_y);
    push_u8(&mut b, a.transparent_status_bar as u8);
    push_u8(&mut b, a.use_floating_input_buffer as u8);
    push_u8(&mut b, a.keyboard_follow_cursor as u8);
    push_str(&mut b, &a.highlight_color);
    push_str(&mut b, &a.background_color);
    push_str(&mut b, &a.text_color);
    push_i32(&mut b, a.last_symbol_table_page);
    b
}

fn encode_snapshot(s: &StepSnapshot) -> Vec<u8> {
    let mut b = Vec::with_capacity(288);
    push_u8(&mut b, s.handled as u8);
    push_u8(&mut b, s.state_changed as u8);
    push_u8(&mut b, s.beep as u8);
    push_str(&mut b, &s.committed_text);
    push_str(&mut b, &s.composing_text);
    push_u32(&mut b, s.cursor_index_utf16 as u32);

    push_u32(&mut b, s.solid_highlight_ranges.len() as u32);
    for &(st, len) in &s.solid_highlight_ranges {
        push_u32(&mut b, st as u32);
        push_u32(&mut b, len as u32);
    }

    push_u8(&mut b, s.candidate_visible as u8);
    push_u8(&mut b, s.candidate_horizontal as u8);
    push_u32(&mut b, s.highlighted_candidate_index as u32);
    push_u32(&mut b, s.current_page as u32);
    push_u32(&mut b, s.page_count as u32);
    push_u32(&mut b, s.candidates_per_page as u32);

    push_u32(&mut b, s.candidates.len() as u32);
    for c in &s.candidates {
        push_str(&mut b, c);
    }
    push_u32(&mut b, s.all_candidates.len() as u32);
    for c in &s.all_candidates {
        push_str(&mut b, c);
    }
    let sel_str: String = s.selection_keys.iter().collect();
    push_str(&mut b, &sel_str);
    push_str(&mut b, &s.tool_tip_text);
    push_u32(&mut b, s.reading_range_utf16.0 as u32);
    push_u32(&mut b, s.reading_range_utf16.1 as u32);
    push_u8(&mut b, s.candidate_in_control as u8);
    b
}

// ---------------------------------------------------------------------------
// Memory & Diagnostics
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kk_bytes_free(buf: KkBytes) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !buf.ptr.is_null()
            && buf.cap > 0
            && buf.len <= buf.cap
            && buf.cap <= (isize::MAX as usize)
        {
            unsafe {
                drop(Vec::from_raw_parts(buf.ptr, buf.len, buf.cap));
            }
        }
    }));
}

#[no_mangle]
pub extern "C" fn kk_sqlite_runtime_version() -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        KkBytes::from_string(platform::sqlite_libversion())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_compose_bopomofo_keys(
    layout_ptr: *const u8,
    layout_len: usize,
    keys_ptr: *const u8,
    keys_len: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        let layout_name = unsafe { slice_to_str(layout_ptr, layout_len) };
        let keys = unsafe { slice_to_str(keys_ptr, keys_len) };
        let layout = KeyboardLayout::from_name(layout_name);
        let mut buf = BopomofoReadingBuffer::new(layout);
        for ch in keys.chars() {
            buf.combine_key(ch);
        }
        KkBytes::from_string(buf.syllable().composed_string())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

// ---------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kk_runtime_create(
    data_dir_ptr: *const u8,
    data_dir_len: usize,
    user_dir_ptr: *const u8,
    user_dir_len: usize,
    locale_ptr: *const u8,
    locale_len: usize,
    out_err: *mut KkBytes,
) -> *mut KkRuntime {
    catch_unwind(AssertUnwindSafe(|| {
        let data_dir = PathBuf::from(unsafe { slice_to_str(data_dir_ptr, data_dir_len) });
        let user_dir = PathBuf::from(unsafe { slice_to_str(user_dir_ptr, user_dir_len) });
        let locale = unsafe { slice_to_str(locale_ptr, locale_len) }.to_string();
        match EngineRuntime::initialize(data_dir, user_dir, locale) {
            Ok(rt) => Box::into_raw(Box::new(KkRuntime(rt))),
            Err(e) => {
                if !out_err.is_null() {
                    unsafe {
                        *out_err = KkBytes::from_string(e);
                    }
                }
                std::ptr::null_mut()
            }
        }
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn kk_runtime_destroy(rt: *mut KkRuntime) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !rt.is_null() {
            unsafe {
                drop(Box::from_raw(rt));
            }
        }
    }));
}

#[no_mangle]
pub extern "C" fn kk_runtime_database_version(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        KkBytes::from_string(r.database_version().to_string())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_is_mmap_active(rt: *const KkRuntime) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &(*rt).0 };
        r.is_mmap_active() as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_unigram_count(rt: *const KkRuntime) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &(*rt).0 };
        r.unigram_count() as u64
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_bigram_count(rt: *const KkRuntime) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &(*rt).0 };
        r.bigram_count() as u64
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_check_reload(rt: *mut KkRuntime, force: i32, signaled: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &mut (*rt).0 };
        if force == 2 {
            r.check_and_reload_config_stamps_now(signaled != 0) as i32
        } else {
            r.check_and_reload_config_if_needed(force != 0, signaled != 0) as i32
        }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_get_appearance(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        KkBytes::from_vec(encode_appearance(r.appearance_settings()))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_available_ims(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        let ims = r.available_input_methods();
        let mut b = Vec::with_capacity(256);
        push_u32(&mut b, ims.len() as u32);
        for im in &ims {
            push_str(&mut b, &im.identifier);
            push_str(&mut b, &im.localized_name);
            push_u8(&mut b, im.suppressed as u8);
        }
        KkBytes::from_vec(b)
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_primary_im(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        KkBytes::from_string(r.primary_input_method())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_primary_im_localized(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        KkBytes::from_string(r.primary_input_method_localized_name())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_set_primary_im(
    rt: *mut KkRuntime,
    id_ptr: *const u8,
    id_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &mut (*rt).0 };
        let id = unsafe { slice_to_str(id_ptr, id_len) };
        r.set_primary_input_method(id) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_cycle_next_im(rt: *mut KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &mut (*rt).0 };
        KkBytes::from_string(r.cycle_next_input_method())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_is_sc_enabled(rt: *const KkRuntime) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &(*rt).0 };
        r.is_simplified_chinese_enabled() as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_toggle_sc(rt: *mut KkRuntime) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &mut (*rt).0 };
        r.toggle_simplified_chinese() as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_set_sc_enabled(rt: *mut KkRuntime, enabled: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &mut (*rt).0 };
        r.set_simplified_chinese_enabled(enabled != 0) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_active_reverse_lookup(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        KkBytes::from_string(r.active_reverse_lookup())
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_set_reverse_lookup(
    rt: *mut KkRuntime,
    id_ptr: *const u8,
    id_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return 0;
        }
        let r = unsafe { &mut (*rt).0 };
        let id = unsafe { slice_to_str(id_ptr, id_len) };
        r.set_reverse_lookup(id) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_runtime_symbol_categories(rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        let cats = r.symbol_categories();
        let mut b = Vec::with_capacity(512);
        push_u32(&mut b, cats.len() as u32);
        for cat in &cats {
            push_str(&mut b, &cat.name);
            push_u8(&mut b, cat.is_button_list as u8);
            push_u32(&mut b, cat.items.len() as u32);
            for (idx, item) in cat.items.iter().enumerate() {
                push_str(&mut b, item);
                let lbl = cat.labels.get(idx).map(|s| s.as_str()).unwrap_or(item.as_str());
                push_str(&mut b, lbl);
            }
        }
        KkBytes::from_vec(b)
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_runtime_convert_output_filters(
    rt: *const KkRuntime,
    text_ptr: *const u8,
    text_len: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if rt.is_null() {
            return KkBytes::empty();
        }
        let r = unsafe { &(*rt).0 };
        let text = unsafe { slice_to_str(text_ptr, text_len) };
        KkBytes::from_string(r.convert_output_filters(text))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kk_session_create() -> *mut KkSession {
    catch_unwind(AssertUnwindSafe(|| {
        Box::into_raw(Box::new(KkSession(EngineSession::new())))
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn kk_session_destroy(s: *mut KkSession) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !s.is_null() {
            unsafe {
                drop(Box::from_raw(s));
            }
        }
    }));
}

#[no_mangle]
pub extern "C" fn kk_session_activate(s: *mut KkSession, rt: *mut KkRuntime) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return;
        }
        unsafe { (*s).0.activate(&mut (*rt).0) };
    }));
}

#[no_mangle]
pub extern "C" fn kk_session_deactivate(s: *mut KkSession, rt: *mut KkRuntime) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return;
        }
        unsafe { (*s).0.deactivate(&mut (*rt).0) };
    }));
}

#[no_mangle]
pub extern "C" fn kk_session_clear(s: *mut KkSession) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() {
            return;
        }
        unsafe { (*s).0.clear() };
    }));
}

#[no_mangle]
pub extern "C" fn kk_session_is_composing(s: *const KkSession) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() {
            return 0;
        }
        unsafe { (*s).0.is_composing() as i32 }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_session_is_candidate_visible(s: *const KkSession) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() {
            return 0;
        }
        unsafe { (*s).0.is_candidate_visible() as i32 }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_session_residue_text(s: *const KkSession, rt: *const KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let txt = unsafe { (*s).0.residue_composing_text(&(*rt).0) };
        KkBytes::from_string(txt)
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_test_key(
    s: *mut KkSession,
    rt: *mut KkRuntime,
    key_code: u32,
    mods: u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return 0;
        }
        unsafe { (*s).0.test_ov_key(&mut (*rt).0, key_code, mods) as i32 }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_session_dismiss_associated_if_any(
    s: *mut KkSession,
    rt: *const KkRuntime,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        match unsafe { (*s).0.dismiss_associated_candidates_if_any(&(*rt).0) } {
            Some(snap) => KkBytes::from_vec(encode_snapshot(&snap)),
            None => KkBytes::empty(),
        }
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_handle_key(
    s: *mut KkSession,
    rt: *mut KkRuntime,
    key_code: u32,
    mods: u32,
    direct_ptr: *const u8,
    direct_len: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let direct = unsafe { slice_to_str(direct_ptr, direct_len) };
        let snap = unsafe { (*s).0.handle_ov_key(&mut (*rt).0, key_code, mods, direct) };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_highlight_candidate(
    s: *mut KkSession,
    rt: *mut KkRuntime,
    global_idx: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let snap = unsafe {
            (*s).0
                .highlight_candidate_at_global_index(&mut (*rt).0, global_idx)
        };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_select_candidate(
    s: *mut KkSession,
    rt: *mut KkRuntime,
    page_local_idx: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let snap = unsafe {
            (*s).0
                .select_candidate_at_page_index(&mut (*rt).0, page_local_idx)
        };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_change_page(
    s: *mut KkSession,
    rt: *mut KkRuntime,
    next_page: i32,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let snap = unsafe { (*s).0.change_candidate_page(&mut (*rt).0, next_page != 0) };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_cancel_candidates(
    s: *mut KkSession,
    rt: *mut KkRuntime,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let snap = unsafe { (*s).0.cancel_candidates(&mut (*rt).0) };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_commit_direct(
    s: *mut KkSession,
    rt: *mut KkRuntime,
    text_ptr: *const u8,
    text_len: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let text = unsafe { slice_to_str(text_ptr, text_len) };
        let snap = unsafe { (*s).0.commit_direct_text(&mut (*rt).0, text) };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_repeat_last_commit(s: *mut KkSession, rt: *mut KkRuntime) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let snap = unsafe { (*s).0.repeat_last_commit(&mut (*rt).0) };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_session_snapshot(
    s: *const KkSession,
    rt: *const KkRuntime,
    handled: i32,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if s.is_null() || rt.is_null() {
            return KkBytes::empty();
        }
        let snap = unsafe { (*s).0.snapshot(&(*rt).0, handled != 0) };
        KkBytes::from_vec(encode_snapshot(&snap))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

// ---------------------------------------------------------------------------
// PhraseBridge Backing Operations
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kk_phrase_get_count(db_ptr: *const u8, db_len: usize) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        user_db::phrase_get_count(&p)
    }))
    .unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn kk_phrase_get_row(
    db_ptr: *const u8,
    db_len: usize,
    row_index: i32,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        if let Some((phrase, reading)) = user_db::phrase_get_row(&p, row_index) {
            let mut b = Vec::with_capacity(phrase.len() + reading.len() + 8);
            push_str(&mut b, &phrase);
            push_str(&mut b, &reading);
            KkBytes::from_vec(b)
        } else {
            KkBytes::empty()
        }
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_phrase_get_all(db_ptr: *const u8, db_len: usize) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        if let Some(rows) = user_db::phrase_get_all(&p) {
            let mut b = Vec::with_capacity(4 + rows.len().saturating_mul(32));
            push_u32(&mut b, rows.len() as u32);
            for (phrase, reading) in &rows {
                push_str(&mut b, phrase);
                push_str(&mut b, reading);
            }
            KkBytes::from_vec(b)
        } else {
            KkBytes::empty()
        }
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_phrase_get_readings_for_char(
    sys_db_ptr: *const u8,
    sys_db_len: usize,
    ch_ptr: *const u8,
    ch_len: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(sys_db_ptr, sys_db_len) });
        let ch = unsafe { slice_to_str(ch_ptr, ch_len) };
        let list = user_db::phrase_get_readings_for_char(&p, ch);
        KkBytes::from_string(list.join("|"))
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_phrase_add_or_update(
    db_ptr: *const u8,
    db_len: usize,
    phrase_ptr: *const u8,
    phrase_len: usize,
    reading_ptr: *const u8,
    reading_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        let phrase = unsafe { slice_to_str(phrase_ptr, phrase_len) };
        let reading = unsafe { slice_to_str(reading_ptr, reading_len) };
        user_db::phrase_add_or_update(&p, phrase, reading) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_phrase_delete_row(db_ptr: *const u8, db_len: usize, row_index: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        user_db::phrase_delete_row(&p, row_index) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_phrase_delete_phrase(
    db_ptr: *const u8,
    db_len: usize,
    phrase_ptr: *const u8,
    phrase_len: usize,
    reading_ptr: *const u8,
    reading_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        let phrase = unsafe { slice_to_str(phrase_ptr, phrase_len) };
        let reading = unsafe { slice_to_str(reading_ptr, reading_len) };
        user_db::phrase_delete_exact(&p, phrase, reading) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_phrase_import_file(
    db_ptr: *const u8,
    db_len: usize,
    file_ptr: *const u8,
    file_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let db = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        let file = PathBuf::from(unsafe { slice_to_str(file_ptr, file_len) });
        user_db::phrase_import_file(&db, &file) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_phrase_export_file(
    db_ptr: *const u8,
    db_len: usize,
    file_ptr: *const u8,
    file_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let db = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        let file = PathBuf::from(unsafe { slice_to_str(file_ptr, file_len) });
        user_db::phrase_export_file(&db, &file) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_phrase_get_exclusion_count(db_ptr: *const u8, db_len: usize) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        user_db::phrase_get_exclusion_count(&p)
    }))
    .unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn kk_phrase_get_exclusion_row(
    db_ptr: *const u8,
    db_len: usize,
    row_index: i32,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        if let Some((phrase, reading)) = user_db::phrase_get_exclusion_row(&p, row_index) {
            let mut b = Vec::with_capacity(phrase.len() + reading.len() + 8);
            push_str(&mut b, &phrase);
            push_str(&mut b, &reading);
            KkBytes::from_vec(b)
        } else {
            KkBytes::empty()
        }
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_phrase_add_exclusion(
    db_ptr: *const u8,
    db_len: usize,
    phrase_ptr: *const u8,
    phrase_len: usize,
    reading_ptr: *const u8,
    reading_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        let phrase = unsafe { slice_to_str(phrase_ptr, phrase_len) };
        let reading = unsafe { slice_to_str(reading_ptr, reading_len) };
        user_db::phrase_add_exclusion(&p, phrase, reading) as i32
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn kk_phrase_remove_exclusion(
    db_ptr: *const u8,
    db_len: usize,
    phrase_ptr: *const u8,
    phrase_len: usize,
    reading_ptr: *const u8,
    reading_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(db_ptr, db_len) });
        let phrase = unsafe { slice_to_str(phrase_ptr, phrase_len) };
        let reading = unsafe { slice_to_str(reading_ptr, reading_len) };
        user_db::phrase_remove_exclusion(&p, phrase, reading) as i32
    }))
    .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Atomic Plist Helper (used by tests & C++ utilities)
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn kk_plist_open(
    path_ptr: *const u8,
    path_len: usize,
    read_if_exists: i32,
) -> *mut KkPlist {
    catch_unwind(AssertUnwindSafe(|| {
        let p = PathBuf::from(unsafe { slice_to_str(path_ptr, path_len) });
        Box::into_raw(Box::new(KkPlist(PlistFile::open_or_new(
            p,
            read_if_exists != 0,
        ))))
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn kk_plist_destroy(p: *mut KkPlist) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !p.is_null() {
            unsafe {
                drop(Box::from_raw(p));
            }
        }
    }));
}

#[no_mangle]
pub extern "C" fn kk_plist_set_string(
    p: *mut KkPlist,
    k_ptr: *const u8,
    k_len: usize,
    v_ptr: *const u8,
    v_len: usize,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if p.is_null() {
            return;
        }
        let k = unsafe { slice_to_str(k_ptr, k_len) };
        let v = unsafe { slice_to_str(v_ptr, v_len) };
        unsafe { (*p).0.root_mut().set_string(k, v) };
    }));
}

#[no_mangle]
pub extern "C" fn kk_plist_get_string(
    p: *const KkPlist,
    k_ptr: *const u8,
    k_len: usize,
) -> KkBytes {
    catch_unwind(AssertUnwindSafe(|| {
        if p.is_null() {
            return KkBytes::empty();
        }
        let k = unsafe { slice_to_str(k_ptr, k_len) };
        if let Some(val) = unsafe { (*p).0.root().get_str(k) } {
            KkBytes::from_string(val.to_string())
        } else {
            KkBytes::empty()
        }
    }))
    .unwrap_or_else(|_| KkBytes::empty())
}

#[no_mangle]
pub extern "C" fn kk_plist_write(p: *mut KkPlist) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if p.is_null() {
            return 0;
        }
        unsafe { (*p).0.write() as i32 }
    }))
    .unwrap_or(0)
}
