//! Shared global `EngineRuntime` state and preference helpers for `KeyKeyMacIM`.

use std::sync::{Mutex, OnceLock};

use keykey_engine::cantonese::CantoneseScheme;
use keykey_engine::engine::{EngineRuntime, LOADER_IDENTIFIER};
use keykey_engine::plist::PlistFile;

use crate::paths;

pub struct SharedEngine {
    pub runtime: EngineRuntime,
    /// When `true`, alphanumeric mode is active (pass keys through directly without composing).
    pub english_mode: bool,
}

impl SharedEngine {
    pub fn new() -> Result<Self, String> {
        let data_dir = paths::resolve_data_dir();
        let user_dir = paths::resolve_user_dir();
        let locale = paths::detect_ui_locale();
        let mut runtime = EngineRuntime::initialize(data_dir, user_dir, locale)?;
        // Enable 聯想字 (AssociatedPhrase) by default on macOS if user hasn't configured ActivatedAroundFilters yet.
        let loader_path = runtime.user_dir().join(format!("{LOADER_IDENTIFIER}.plist"));
        let mut pf = PlistFile::open_or_new(loader_path, true);
        if pf.root().get("ActivatedAroundFilters").is_none() {
            pf.root_mut().set_string_array(
                "ActivatedAroundFilters",
                vec![
                    "BopomofoCorrection".to_string(),
                    "AssociatedPhrase".to_string(),
                ],
            );
            let _ = pf.write();
            runtime.check_and_reload_config_if_needed(true, true);
        }
        let english_mode = runtime
            .appearance_settings()
            .initial_input_mode
            .eq_ignore_ascii_case("English");
        Ok(Self {
            runtime,
            english_mode,
        })
    }

    pub fn loader_plist_path(&self) -> std::path::PathBuf {
        self.runtime
            .user_dir()
            .join(format!("{LOADER_IDENTIFIER}.plist"))
    }

    pub fn module_plist_path(&self, module_id: &str) -> std::path::PathBuf {
        self.runtime
            .user_dir()
            .join(format!("{LOADER_IDENTIFIER}.{module_id}.plist"))
    }

    pub fn current_cantonese_scheme(&self) -> CantoneseScheme {
        let pf = PlistFile::open_or_new(self.module_plist_path("SmartCantonese"), true);
        pf.root()
            .get_str("RomanizationScheme")
            .map(CantoneseScheme::from_name)
            .unwrap_or(CantoneseScheme::Yale)
    }

    pub fn set_cantonese_scheme(&mut self, scheme: CantoneseScheme) {
        let mut pf = PlistFile::open_or_new(self.module_plist_path("SmartCantonese"), true);
        pf.root_mut().set_string("RomanizationScheme", scheme.name());
        let _ = pf.write();
        self.runtime.check_and_reload_config_if_needed(true, true);
    }

    pub fn is_canto_fuzzy_enabled(&self) -> bool {
        let pf = PlistFile::open_or_new(self.module_plist_path("SmartCantonese"), true);
        pf.root().get_bool("FuzzyLazySounds", false)
    }

    pub fn toggle_canto_fuzzy(&mut self) -> bool {
        let next = !self.is_canto_fuzzy_enabled();
        let mut pf = PlistFile::open_or_new(self.module_plist_path("SmartCantonese"), true);
        pf.root_mut().set_bool("FuzzyLazySounds", next);
        let _ = pf.write();
        self.runtime.check_and_reload_config_if_needed(true, true);
        next
    }

    pub fn is_canto_abbrev_enabled(&self) -> bool {
        let pf = PlistFile::open_or_new(self.module_plist_path("SmartCantonese"), true);
        pf.root().get_bool("EnableInitialAbbreviations", false)
    }

    pub fn toggle_canto_abbrev(&mut self) -> bool {
        let next = !self.is_canto_abbrev_enabled();
        let mut pf = PlistFile::open_or_new(self.module_plist_path("SmartCantonese"), true);
        pf.root_mut().set_bool("EnableInitialAbbreviations", next);
        let _ = pf.write();
        self.runtime.check_and_reload_config_if_needed(true, true);
        next
    }

    pub fn toggle_candidate_horizontal(&mut self) -> bool {
        let next = !self.runtime.appearance_settings().horizontal_candidate_panel;
        let mut pf = PlistFile::open_or_new(self.loader_plist_path(), true);
        pf.root_mut().set_string(
            "OneDimensionalCandidatePanelStyle",
            if next { "horizontal" } else { "vertical" },
        );
        let _ = pf.write();
        self.runtime.check_and_reload_config_if_needed(true, true);
        next
    }

    pub fn set_theme_mode(&mut self, mode: &str) {
        let mut pf = PlistFile::open_or_new(self.loader_plist_path(), true);
        pf.root_mut().set_string("Win11ThemeMode", mode);
        let _ = pf.write();
        self.runtime.check_and_reload_config_if_needed(true, true);
    }

    pub fn reload_config(&mut self) {
        self.runtime.check_and_reload_config_if_needed(true, true);
    }
}

static GLOBAL_ENGINE: OnceLock<Mutex<SharedEngine>> = OnceLock::new();

pub fn init_global_engine() -> Result<(), String> {
    if GLOBAL_ENGINE.get().is_some() {
        return Ok(());
    }
    let engine = SharedEngine::new()?;
    let _ = GLOBAL_ENGINE.set(Mutex::new(engine));
    Ok(())
}

pub fn global_engine() -> Option<&'static Mutex<SharedEngine>> {
    GLOBAL_ENGINE.get()
}
