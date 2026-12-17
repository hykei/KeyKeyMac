use std::env;
use std::path::PathBuf;

use objc2_foundation::{NSBundle, NSLocale};

/// Resolves the read-only data directory containing `Databases/KeyKeyLexicon.klm` and `KeyKey.db`.
///
/// Search order:
/// 1. `KEYKEY_DATA_DIR` environment variable (useful for development & automated tests)
/// 2. App bundle `Contents/Resources/Data`
/// 3. App bundle `Contents/Resources`
/// 4. Workspace `build/data` fallback when running directly from `target/`
pub fn resolve_data_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("KEYKEY_DATA_DIR") {
        let p = PathBuf::from(override_dir);
        if p.join("Databases").is_dir() {
            return p;
        }
    }

    let bundle = NSBundle::mainBundle();
    if let Some(res_path) = bundle.resourcePath() {
        let res = PathBuf::from(res_path.to_string());
        let data_sub = res.join("Data");
        if data_sub.join("Databases").is_dir() {
            return data_sub;
        }
        if res.join("Databases").is_dir() {
            return res;
        }
    }

    if let Ok(exe) = env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(5) {
            let candidate = ancestor.join("build").join("data");
            if candidate.join("Databases").is_dir() {
                return candidate;
            }
        }
    }

    PathBuf::from("build/data")
}

/// Resolves the per-user writable data directory (`~/Library/Application Support/KeyKey`).
pub fn resolve_user_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("KEYKEY_USER_DIR") {
        return PathBuf::from(override_dir);
    }

    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("KeyKey");
    }

    env::temp_dir().join("KeyKey")
}

/// Detects preferred UI locale tag (`zh_HK`, `zh_TW`, `zh_CN`, or `en`) from macOS `NSLocale`.
pub fn detect_ui_locale() -> String {
    if let Ok(override_loc) = env::var("KEYKEY_LOCALE") {
        if !override_loc.trim().is_empty() {
            return override_loc;
        }
    }

    let langs = NSLocale::preferredLanguages();
    if let Some(first) = langs.firstObject() {
        let tag = first.to_string();
        let lower = tag.to_ascii_lowercase();
        if lower.starts_with("zh-hk")
            || lower.starts_with("zh_hk")
            || lower.starts_with("zh-hant-hk")
            || lower.starts_with("yue")
        {
            return "zh_HK".to_string();
        }
        if lower.starts_with("zh-tw")
            || lower.starts_with("zh_tw")
            || lower.starts_with("zh-hant")
        {
            return "zh_TW".to_string();
        }
        if lower.starts_with("zh-cn")
            || lower.starts_with("zh_cn")
            || lower.starts_with("zh-hans")
        {
            return "zh_CN".to_string();
        }
        if lower.starts_with("en") {
            return "en".to_string();
        }
    }

    "zh_HK".to_string()
}
