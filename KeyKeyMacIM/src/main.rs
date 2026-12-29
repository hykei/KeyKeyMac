//! KeyKey for macOS — 100% Pure-Rust `InputMethodKit` Server.
//!
//! Powered directly by `keykey_engine` (zero-crate pure-Rust linguistic core)
//! and `objc2-input-method-kit` / `objc2-app-kit`.

mod candidate_panel;
mod controller;
mod keymap;
mod paths;
mod state;
mod symbol_panel;

use std::env;
use std::process::ExitCode;

use keykey_engine::cantonese::CantoneseScheme;
use keykey_engine::engine::{EngineRuntime, EngineSession, KEY_RETURN, KEY_SPACE};
use objc2::{AnyThread, ClassType, MainThreadMarker};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSBundle, NSCopying, NSString};
use objc2_input_method_kit::IMKServer;

use crate::controller::KeyKeyInputController;

const DEFAULT_CONNECTION_NAME: &str = "KeyKey_1_Connection";
const DEFAULT_BUNDLE_ID: &str = "com.keykeymac.inputmethod.KeyKey";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        return run_self_test();
    }

    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("[KeyKeyMac] Must be started on the main thread");
        return ExitCode::FAILURE;
    };

    if let Err(err) = state::init_global_engine() {
        eprintln!("[KeyKeyMac] Engine initialization failed: {err}");
        return ExitCode::FAILURE;
    }

    let app = NSApplication::sharedApplication(mtm);

    // Ensure Objective-C runtime registers our Rust IMKInputController subclass before IMKServer starts.
    let _controller_cls = KeyKeyInputController::class();

    let bundle = NSBundle::mainBundle();
    let bundle_id = bundle
        .bundleIdentifier()
        .unwrap_or_else(|| NSString::from_str(DEFAULT_BUNDLE_ID));

    let conn_name = bundle
        .objectForInfoDictionaryKey(&NSString::from_str("InputMethodConnectionName"))
        .map(|obj| unsafe {
            let ns = &*(objc2::rc::Retained::as_ptr(&obj) as *const NSString);
            ns.copy()
        })
        .unwrap_or_else(|| NSString::from_str(DEFAULT_CONNECTION_NAME));

    let server = unsafe {
        IMKServer::initWithName_bundleIdentifier(
            IMKServer::alloc(),
            Some(&conn_name),
            Some(&bundle_id),
        )
    };
    let Some(_server) = server else {
        eprintln!(
            "[KeyKeyMac] Failed to initialize IMKServer (connection={}, bundle={})",
            conn_name, bundle_id
        );
        return ExitCode::FAILURE;
    };

    // Keep `_server` alive for the entire NSApplication event loop.
    app.run();
    ExitCode::SUCCESS
}

fn type_ascii(sess: &mut EngineSession, rt: &mut EngineRuntime, keys: &str) -> keykey_engine::engine::StepSnapshot {
    let mut last = keykey_engine::engine::StepSnapshot::default();
    for b in keys.bytes() {
        last = sess.handle_ov_key(rt, b as u32, 0, "");
    }
    last
}

/// Headless end-to-end verification against the cooked lexicon (`KeyKeyLexicon.klm`).
fn run_self_test() -> ExitCode {
    let data_dir = paths::resolve_data_dir();
    let tmp_user_dir = env::temp_dir().join(format!("keykey_mac_selftest_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_user_dir);

    println!("[SelfTest] data_dir = {}", data_dir.display());
    let mut rt = match EngineRuntime::initialize(data_dir, tmp_user_dir.clone(), "zh_HK".to_string()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[SelfTest] FAIL: EngineRuntime::initialize: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "[SelfTest] Lexicon loaded: version={}, mmap={}, unigrams={}, bigrams={}",
        rt.database_version(),
        rt.is_mmap_active(),
        rt.unigram_count(),
        rt.bigram_count()
    );

    if !rt.is_mmap_active() {
        eprintln!("[SelfTest] FAIL: Expected zero-copy POSIX mmap to be active");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    let ims = rt.available_input_methods();
    println!("[SelfTest] Available input methods ({}):", ims.len());
    for im in &ims {
        println!("  - {} ({})", im.identifier, im.localized_name);
    }

    let mut sess = EngineSession::new();
    sess.activate(&mut rt);

    // 1. Smart Cantonese (Yale): `heunggong` -> `香港`
    assert!(rt.set_primary_input_method("SmartCantonese"));
    let snap = type_ascii(&mut sess, &mut rt, "heunggong");
    let commit = sess.handle_ov_key(&mut rt, KEY_RETURN, 0, "");
    println!(
        "[SelfTest] SmartCantonese (Yale) 'heunggong' -> composing='{}', committed='{}', cands={:?}",
        snap.composing_text,
        commit.committed_text,
        &snap.candidates[..snap.candidates.len().min(5)]
    );
    if !commit.committed_text.contains("香港") {
        eprintln!("[SelfTest] FAIL: SmartCantonese Yale 'heunggong' did not produce '香港'");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 2. Smart Cantonese (Jyutping): `gwongdungwaa` -> `廣東話`
    {
        let mut pf = keykey_engine::plist::PlistFile::open_or_new(
            rt.user_dir().join("com.keykeywin.KeyKey.SmartCantonese.plist"),
            true,
        );
        pf.root_mut()
            .set_string("RomanizationScheme", CantoneseScheme::Jyutping.name());
        let _ = pf.write();
        rt.check_and_reload_config_if_needed(true, true);
    }
    let snap_jp = type_ascii(&mut sess, &mut rt, "gwongdungwaa");
    let commit_jp = sess.handle_ov_key(&mut rt, KEY_RETURN, 0, "");
    println!(
        "[SelfTest] SmartCantonese (Jyutping) 'gwongdungwaa' -> committed='{}'",
        commit_jp.committed_text
    );
    if !commit_jp.committed_text.contains("廣東話") && !snap_jp.composing_text.contains("廣東話") {
        eprintln!("[SelfTest] FAIL: SmartCantonese Jyutping 'gwongdungwaa' did not produce '廣東話'");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 3. RelaxHK Cantonese (`Generic-Relaxhk-cin`): `hk` or `mgoi`
    assert!(rt.set_primary_input_method("Generic-Relaxhk-cin"));
    let snap_rhk = type_ascii(&mut sess, &mut rt, "heung");
    println!(
        "[SelfTest] RelaxHK 'heung' -> cands={:?}",
        &snap_rhk.candidates[..snap_rhk.candidates.len().min(5)]
    );
    sess.clear();
    if snap_rhk.candidates.is_empty() {
        eprintln!("[SelfTest] FAIL: RelaxHK produced no candidates");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 4. Hybrid 翻譯 (`Generic-en2zh-cin`: EN→ZH + 普通話拼音 + 廣東話拼音)
    assert!(rt.set_primary_input_method("Generic-en2zh-cin"));
    let _ = type_ascii(&mut sess, &mut rt, "good");
    let tr_good = sess.handle_ov_key(&mut rt, KEY_SPACE, 0, "");
    let _ = type_ascii(&mut sess, &mut rt, "yes");
    let tr_yes = sess.handle_ov_key(&mut rt, KEY_SPACE, 0, "");
    let tr_he_snap = type_ascii(&mut sess, &mut rt, "he");
    let tr_he = sess.handle_ov_key(&mut rt, KEY_SPACE, 0, "");
    let tr_ho_snap = type_ascii(&mut sess, &mut rt, "ho");
    sess.clear();
    let tr_nihao_snap = type_ascii(&mut sess, &mut rt, "nihao");
    sess.clear();
    let tr_hk_snap = type_ascii(&mut sess, &mut rt, "heunggong");
    sess.clear();
    println!(
        "[SelfTest] 翻譯 hybrid: good->'{}', yes->'{}', he->'{}' (cands={:?}), ho cands={:?}, nihao cands={:?}, heunggong cands={:?}",
        tr_good.committed_text,
        tr_yes.committed_text,
        tr_he.committed_text,
        &tr_he_snap.candidates[..tr_he_snap.candidates.len().min(6)],
        &tr_ho_snap.candidates[..tr_ho_snap.candidates.len().min(6)],
        &tr_nihao_snap.candidates[..tr_nihao_snap.candidates.len().min(4)],
        &tr_hk_snap.candidates[..tr_hk_snap.candidates.len().min(4)],
    );
    if tr_good.committed_text != "好"
        || tr_yes.committed_text != "是的"
        || tr_he.committed_text != "他"
        || !tr_he_snap.candidates.iter().any(|c| c == "何")
        || !tr_ho_snap.candidates.iter().any(|c| c == "何")
        || !tr_nihao_snap.candidates.iter().any(|c| c == "你好")
        || !tr_hk_snap.candidates.iter().any(|c| c == "香港")
    {
        eprintln!("[SelfTest] FAIL: 翻譯 hybrid unexpected output");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 5. Cangjie 5 HK (`Generic-cj5-hk-cin`): `a` + Space + `1` (or auto-commit) -> `日`
    assert!(rt.set_primary_input_method("Generic-cj5-hk-cin"));
    let _ = type_ascii(&mut sess, &mut rt, "a");
    let cj5_space = sess.handle_ov_key(&mut rt, KEY_SPACE, 0, "");
    let cj5_text = if !cj5_space.committed_text.is_empty() {
        cj5_space.committed_text.clone()
    } else {
        sess.handle_ov_key(&mut rt, b'1' as u32, 0, "").committed_text
    };
    println!(
        "[SelfTest] Cangjie 5 HK 'a' -> space_cands={:?}, committed='{}'",
        &cj5_space.candidates[..cj5_space.candidates.len().min(5)],
        cj5_text
    );
    if cj5_text != "日" {
        eprintln!("[SelfTest] FAIL: Cangjie 5 HK 'a' expected '日', got '{cj5_text}'");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 5. Quick 5 HK (`Generic-simplex5-hk-cin`): `oi`
    assert!(rt.set_primary_input_method("Generic-simplex5-hk-cin"));
    let q5_snap = type_ascii(&mut sess, &mut rt, "oi");
    println!(
        "[SelfTest] Quick 5 HK 'oi' -> cands={:?}",
        &q5_snap.candidates[..q5_snap.candidates.len().min(5)]
    );
    sess.clear();
    if q5_snap.candidates.is_empty() {
        eprintln!("[SelfTest] FAIL: Quick 5 HK produced no candidates");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 6. Smart Phonetic (`SmartMandarin`): `su3cl3` (ㄋㄧˇㄏㄠˇ) -> `你好`
    assert!(rt.set_primary_input_method("SmartMandarin"));
    let _ = type_ascii(&mut sess, &mut rt, "su3cl3");
    let bpmf_commit = sess.handle_ov_key(&mut rt, KEY_RETURN, 0, "");
    println!("[SelfTest] SmartMandarin 'su3cl3' -> committed='{}'", bpmf_commit.committed_text);
    if bpmf_commit.committed_text != "你好" {
        eprintln!(
            "[SelfTest] FAIL: SmartMandarin 'su3cl3' expected '你好', got '{}'",
            bpmf_commit.committed_text
        );
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 7. AssociatedPhrase (聯想字): committing '香港' (multi-char bigram) & '聯' (single-char tails)
    assert!(rt.set_associated_phrase_enabled(true));
    assert!(rt.set_primary_input_method("SmartCantonese"));
    // SmartCantonese is in Jyutping mode from step 2 -> `hoenggong` commits `香港`
    let _ = type_ascii(&mut sess, &mut rt, "hoenggong");
    let assoc_hk = sess.handle_ov_key(&mut rt, KEY_RETURN, 0, "");
    println!(
        "[SelfTest] 聯想字 after '{}' -> visible={}, cands={:?}",
        assoc_hk.committed_text,
        assoc_hk.candidate_visible,
        &assoc_hk.candidates[..assoc_hk.candidates.len().min(6)]
    );
    if assoc_hk.committed_text != "香港"
        || !assoc_hk.candidate_visible
        || !assoc_hk.candidates.iter().any(|c| c == "人")
    {
        eprintln!("[SelfTest] FAIL: 聯想字 after '香港' missing expected predictions");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }
    let assoc_pick = sess.handle_ov_key(&mut rt, b'!' as u32, keykey_engine::engine::MOD_SHIFT, "");
    println!(
        "[SelfTest] 聯想字 Shift+1 -> committed='{}', chained_visible={}, chained={:?}",
        assoc_pick.committed_text,
        assoc_pick.candidate_visible,
        &assoc_pick.candidates[..assoc_pick.candidates.len().min(5)]
    );
    if assoc_pick.committed_text.is_empty() {
        eprintln!("[SelfTest] FAIL: 聯想字 Shift+1 did not commit");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }
    sess.clear();

    // Also test 聯 -> 合/盟/絡/想 via 翻譯 (hybrid Mandarin Pinyin `lian`)
    assert!(rt.set_primary_input_method("Generic-en2zh-cin"));
    let lian_snap = type_ascii(&mut sess, &mut rt, "lian");
    let lian_idx = lian_snap
        .candidates
        .iter()
        .position(|c| c == "聯")
        .unwrap_or(0);
    let assoc_lian = sess.select_candidate_at_page_index(&mut rt, lian_idx);
    println!(
        "[SelfTest] 聯想字 after '{}' -> visible={}, cands={:?}",
        assoc_lian.committed_text,
        assoc_lian.candidate_visible,
        &assoc_lian.candidates[..assoc_lian.candidates.len().min(8)]
    );
    if assoc_lian.committed_text == "聯"
        && (!assoc_lian.candidate_visible || !assoc_lian.candidates.iter().any(|c| c == "合" || c == "絡" || c == "想"))
    {
        eprintln!("[SelfTest] FAIL: 聯想字 after '聯' missing expected predictions");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }
    sess.clear();
    let _ = rt.set_associated_phrase_enabled(false);

    // 8. TC -> SC OpenCC conversion
    rt.set_simplified_chinese_enabled(true);
    let sc_out = rt.convert_output_filters("香港廣東話繁體中文輸入法");
    println!("[SelfTest] OpenCC TC->SC -> '{sc_out}'");
    if sc_out != "香港广东话繁体中文输入法" {
        eprintln!("[SelfTest] FAIL: OpenCC TC->SC unexpected output: '{sc_out}'");
        let _ = std::fs::remove_dir_all(&tmp_user_dir);
        return ExitCode::FAILURE;
    }

    // 8. Verify ObjC class registration for IMKInputController subclass
    let cls = KeyKeyInputController::class();
    println!("[SelfTest] ObjC class registered: {:?}", cls.name());

    let _ = std::fs::remove_dir_all(&tmp_user_dir);
    println!("[SelfTest] ALL CHECKS PASSED!");
    ExitCode::SUCCESS
}
