//! Pure-Rust `IMKInputController` subclass (`KeyKeyInputController`).
//!
//! Bridges macOS `InputMethodKit` events, `IMKTextInput` client composition,
//! macOS Input Menu items, and our custom `CandidatePanel` directly to `keykey_engine`.

use std::cell::{Cell, RefCell};
use std::process::Command;

use keykey_engine::cantonese::CantoneseScheme;
use keykey_engine::engine::{EngineSession, StepSnapshot};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker};
use objc2_app_kit::{
    NSBeep, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask, NSEventType,
    NSMenu, NSMenuItem, NSUnderlineStyle, NSUnderlineStyleAttributeName,
};
use objc2_foundation::{
    NSBundle, NSDictionary, NSMutableAttributedString, NSNotFound, NSNumber, NSPoint, NSRange,
    NSRect, NSSize, NSString,
};
use objc2_input_method_kit::{kIMKCommandClientName, kIMKCommandMenuItemName, IMKInputController, IMKServer};

use crate::candidate_panel::with_shared_candidate_panel;
use crate::keymap::{translate_key_down, KeyAction, ShiftTapTracker, NS_MOD_CAPS_LOCK};
use crate::state::global_engine;
use crate::symbol_panel::with_shared_symbol_panel;

thread_local! {
    /// Raw pointer to the currently active controller on the main thread for panel mouse clicks.
    /// Cleared on deactivate / close / drop so it is never dangling.
    static ACTIVE_CONTROLLER: Cell<*const KeyKeyInputController> = const { Cell::new(std::ptr::null()) };
}

pub struct ControllerState {
    session: EngineSession,
    shift_tap: ShiftTapTracker,
    last_caps_lock: bool,
    active_client: Option<Retained<AnyObject>>,
}

impl Default for ControllerState {
    fn default() -> Self {
        Self {
            session: EngineSession::new(),
            shift_tap: ShiftTapTracker::default(),
            last_caps_lock: false,
            active_client: None,
        }
    }
}

pub struct ControllerIvars {
    state: RefCell<ControllerState>,
}

define_class!(
    #[unsafe(super = IMKInputController)]
    #[thread_kind = AnyThread]
    #[name = "KeyKeyInputController"]
    #[ivars = ControllerIvars]
    pub struct KeyKeyInputController;

    impl KeyKeyInputController {
        #[unsafe(method_id(initWithServer:delegate:client:))]
        unsafe fn init_with_server_delegate_client(
            this: objc2::rc::Allocated<Self>,
            server: Option<&IMKServer>,
            delegate: Option<&AnyObject>,
            input_client: Option<&AnyObject>,
        ) -> Option<Retained<Self>> {
            let this = this.set_ivars(ControllerIvars {
                state: RefCell::new(ControllerState::default()),
            });
            msg_send![
                super(this),
                initWithServer: server,
                delegate: delegate,
                client: input_client
            ]
        }

        #[unsafe(method(recognizedEvents:))]
        fn recognized_events(&self, _sender: Option<&AnyObject>) -> usize {
            (NSEventMask::KeyDown | NSEventMask::FlagsChanged).0 as usize
        }

        #[unsafe(method(activateServer:))]
        fn activate_server(&self, sender: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            ACTIVE_CONTROLLER.with(|c| c.set(self as *const Self));

            // Wire candidate panel mouse-click callback to the currently active controller.
            with_shared_candidate_panel(mtm, |panel| {
                panel.set_click_callback(Box::new(|page_idx| {
                    ACTIVE_CONTROLLER.with(|cell| {
                        let ptr = cell.get();
                        if !ptr.is_null() {
                            unsafe {
                                (&*ptr).handle_candidate_click(page_idx);
                            }
                        }
                    });
                }));
            });

            let mut st = self.ivars().state.borrow_mut();
            st.shift_tap.reset();
            st.active_client = sender.map(|obj| unsafe { retain_any_object(obj) });
            if let Some(eng_lock) = global_engine() {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.runtime.check_and_reload_config_if_needed(false, false);
                    st.session.activate(&mut eng.runtime);
                }
            }
        }

        #[unsafe(method(deactivateServer:))]
        fn deactivate_server(&self, sender: Option<&AnyObject>) {
            self.commit_composition_inner(sender);
            if let Some(mtm) = MainThreadMarker::new() {
                with_shared_candidate_panel(mtm, |panel| panel.hide());
                with_shared_symbol_panel(mtm, |panel| panel.hide());
            }
            let mut st = self.ivars().state.borrow_mut();
            st.shift_tap.reset();
            if let Some(eng_lock) = global_engine() {
                if let Ok(mut eng) = eng_lock.lock() {
                    st.session.deactivate(&mut eng.runtime);
                    eng.runtime.flush_user_cache();
                }
            }
            st.active_client = None;
            ACTIVE_CONTROLLER.with(|c| {
                if c.get() == (self as *const Self) {
                    c.set(std::ptr::null());
                }
            });
        }

        #[unsafe(method(inputControllerWillClose))]
        fn input_controller_will_close(&self) {
            if let Some(mtm) = MainThreadMarker::new() {
                with_shared_candidate_panel(mtm, |panel| panel.hide());
                with_shared_symbol_panel(mtm, |panel| panel.hide());
            }
            self.ivars().state.borrow_mut().active_client = None;
            ACTIVE_CONTROLLER.with(|c| {
                if c.get() == (self as *const Self) {
                    c.set(std::ptr::null());
                }
            });
        }

        #[unsafe(method(hidePalettes))]
        fn hide_palettes(&self) {
            if let Some(mtm) = MainThreadMarker::new() {
                with_shared_candidate_panel(mtm, |panel| panel.hide());
                with_shared_symbol_panel(mtm, |panel| panel.hide());
            }
        }

        #[unsafe(method(commitComposition:))]
        fn commit_composition(&self, sender: Option<&AnyObject>) {
            self.commit_composition_inner(sender);
        }

        #[unsafe(method(handleEvent:client:))]
        fn handle_event_client(
            &self,
            event: Option<&NSEvent>,
            sender: Option<&AnyObject>,
        ) -> Bool {
            let Some(event) = event else {
                return Bool::NO;
            };
            let Some(client) = sender else {
                return Bool::NO;
            };
            Bool::new(self.process_event(event, client))
        }

        #[unsafe(method_id(menu))]
        fn menu(&self) -> Option<Retained<NSMenu>> {
            MainThreadMarker::new().map(|mtm| self.build_menu(mtm))
        }

        #[unsafe(method(showPreferences:))]
        fn show_preferences(&self, _sender: Option<&AnyObject>) {
            launch_preferences_app();
        }

        #[unsafe(method(menuAction:))]
        fn menu_action(&self, sender: Option<&AnyObject>) {
            let Some(sender_obj) = sender else {
                return;
            };
            // IMK passes an NSDictionary with kIMKCommandMenuItemName and kIMKCommandClientName
            let (cmd_opt, client_opt): (Option<String>, Option<Retained<AnyObject>>) = unsafe {
                let dict_ptr = sender_obj as *const AnyObject as *const NSDictionary<NSString, AnyObject>;
                let dict = &*dict_ptr;
                let item_obj = dict.objectForKey(kIMKCommandMenuItemName);
                let client_obj = dict.objectForKey(kIMKCommandClientName);

                let cmd = item_obj.and_then(|obj| {
                    let item = &*(Retained::as_ptr(&obj) as *const NSMenuItem);
                    item.representedObject().map(|rep| {
                        let ns = &*(Retained::as_ptr(&rep) as *const NSString);
                        ns.to_string()
                    })
                });
                (cmd, client_obj)
            };

            let Some(cmd) = cmd_opt else {
                return;
            };
            self.dispatch_menu_command(&cmd, client_opt.as_deref());
        }
    }
);

impl Drop for KeyKeyInputController {
    fn drop(&mut self) {
        ACTIVE_CONTROLLER.with(|c| {
            if c.get() == (self as *const Self) {
                c.set(std::ptr::null());
            }
        });
    }
}

impl KeyKeyInputController {
    fn process_event(&self, event: &NSEvent, client: &AnyObject) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let Some(eng_lock) = global_engine() else {
            return false;
        };

        let event_type = event.r#type();
        let flags = event.modifierFlags().0;

        // 1. Handle modifier-only events (Shift-tap / Caps Lock mode toggle)
        if event_type == NSEventType::FlagsChanged {
            let mut st = self.ivars().state.borrow_mut();
            let (ignore_shift, caps_alnum) = {
                let Ok(eng) = eng_lock.lock() else {
                    return false;
                };
                let app = eng.runtime.appearance_settings();
                (app.ignore_shift_toggle, app.caps_lock_alphanumeric)
            };

            let caps_now = (flags & NS_MOD_CAPS_LOCK) != 0;
            let caps_changed = caps_now != st.last_caps_lock;
            st.last_caps_lock = caps_now;

            if caps_alnum && caps_changed {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.english_mode = caps_now;
                }
                if caps_now {
                    drop(st);
                    self.commit_composition_inner(Some(client));
                }
                return false;
            }

            if !ignore_shift && st.shift_tap.on_flags_changed(flags) {
                let entering_english = if let Ok(mut eng) = eng_lock.lock() {
                    eng.english_mode = !eng.english_mode;
                    eng.english_mode
                } else {
                    false
                };
                if entering_english {
                    drop(st);
                    self.commit_composition_inner(Some(client));
                }
                return false;
            }
            return false;
        }

        if event_type != NSEventType::KeyDown {
            return false;
        }

        let mac_key_code = event.keyCode();
        let chars = event
            .characters()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let chars_no_mod = event
            .charactersIgnoringModifiers()
            .map(|s| s.to_string())
            .unwrap_or_default();

        // Esc dismisses symbol picker if open
        if mac_key_code == crate::keymap::VK_ESCAPE {
            let closed = with_shared_symbol_panel(mtm, |panel| {
                if panel.is_visible() {
                    panel.hide();
                    true
                } else {
                    false
                }
            });
            if closed {
                return true;
            }
        }

        let mut st = self.ivars().state.borrow_mut();
        st.shift_tap.note_key_down();
        st.active_client = Some(unsafe { retain_any_object(client) });

        let Ok(mut eng) = eng_lock.lock() else {
            return false;
        };
        eng.runtime.check_and_reload_config_if_needed(false, false);

        let toggle_ctrl_bs = eng.runtime.appearance_settings().toggle_im_with_ctrl_backslash;
        let conv_key = eng
            .runtime
            .appearance_settings()
            .chinese_converter_toggle_key
            .clone();

        let action = translate_key_down(
            mac_key_code,
            flags,
            &chars,
            &chars_no_mod,
            toggle_ctrl_bs,
            &conv_key,
        );

        match action {
            KeyAction::PassThrough => false,
            KeyAction::CycleInputMethod => {
                // Commit any active composition first, then switch IM
                let residue = st.session.residue_composing_text(&eng.runtime);
                if !residue.is_empty() {
                    client_insert_text(client, &residue);
                }
                st.session.clear();
                eng.runtime.cycle_next_input_method();
                eng.english_mode = false;
                client_clear_marked_text(client);
                with_shared_candidate_panel(mtm, |panel| panel.hide());
                true
            }
            KeyAction::ToggleSimplified => {
                eng.runtime.toggle_simplified_chinese();
                true
            }
            KeyAction::ToggleSymbolPicker => {
                let cats = eng.runtime.symbol_categories();
                let appearance = eng.runtime.appearance_settings().clone();
                drop(eng);
                drop(st);
                self.toggle_symbol_picker(client, cats, &appearance, mtm);
                true
            }
            KeyAction::OvKey {
                key_code,
                modifiers,
            } => {
                if eng.english_mode && !st.session.is_composing() && !st.session.is_candidate_visible() {
                    return false;
                }

                let snapshot = st
                    .session
                    .handle_ov_key(&mut eng.runtime, key_code, modifiers, "");
                let appearance = eng.runtime.appearance_settings().clone();
                drop(eng);
                drop(st);

                self.apply_snapshot(client, &snapshot, &appearance, mtm);
                snapshot.handled
            }
        }
    }

    fn handle_symbol_insert(&self, text: String) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let client_opt = self.ivars().state.borrow().active_client.clone();
        if let Some(client) = client_opt {
            client_insert_text(&client, &text);
        }
        with_shared_symbol_panel(mtm, |panel| panel.hide());
    }

    fn toggle_symbol_picker(
        &self,
        client: &AnyObject,
        categories: Vec<keykey_engine::engine::SymbolCategory>,
        appearance: &keykey_engine::engine::AppearanceSettings,
        mtm: MainThreadMarker,
    ) {
        let already_visible = with_shared_symbol_panel(mtm, |p| p.is_visible());
        if already_visible {
            with_shared_symbol_panel(mtm, |p| p.hide());
            return;
        }
        let rect = client_cursor_rect(client);
        with_shared_symbol_panel(mtm, |panel| {
            panel.set_callbacks(
                Box::new(|sym| {
                    ACTIVE_CONTROLLER.with(|cell| {
                        let ptr = cell.get();
                        if !ptr.is_null() {
                            unsafe {
                                (&*ptr).handle_symbol_insert(sym);
                            }
                        }
                    });
                }),
                Box::new(|| {
                    if let Some(mtm_inner) = MainThreadMarker::new() {
                        with_shared_symbol_panel(mtm_inner, |p| p.hide());
                    }
                }),
            );
            panel.show(categories, appearance, rect, mtm);
        });
    }

    fn handle_candidate_click(&self, page_idx: usize) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(eng_lock) = global_engine() else {
            return;
        };

        let mut st = self.ivars().state.borrow_mut();
        let Some(client) = st.active_client.clone() else {
            return;
        };
        let Ok(mut eng) = eng_lock.lock() else {
            return;
        };
        let snapshot = st
            .session
            .select_candidate_at_page_index(&mut eng.runtime, page_idx);
        let appearance = eng.runtime.appearance_settings().clone();
        drop(eng);
        drop(st);

        self.apply_snapshot(&client, &snapshot, &appearance, mtm);
    }

    fn commit_composition_inner(&self, sender: Option<&AnyObject>) {
        let Some(eng_lock) = global_engine() else {
            return;
        };
        let mut st = self.ivars().state.borrow_mut();
        if !st.session.is_composing() && !st.session.is_candidate_visible() {
            return;
        }
        let client_ref = sender.or(st.active_client.as_deref());
        if let Ok(eng) = eng_lock.lock() {
            let residue = st.session.residue_composing_text(&eng.runtime);
            if let Some(client) = client_ref {
                if !residue.is_empty() {
                    client_insert_text(client, &residue);
                } else {
                    client_clear_marked_text(client);
                }
            }
        }
        st.session.clear();
        if let Some(mtm) = MainThreadMarker::new() {
            with_shared_candidate_panel(mtm, |panel| panel.hide());
        }
    }

    fn apply_snapshot(
        &self,
        client: &AnyObject,
        snapshot: &StepSnapshot,
        appearance: &keykey_engine::engine::AppearanceSettings,
        mtm: MainThreadMarker,
    ) {
        if snapshot.beep && appearance.play_sound_on_typing_error {
            NSBeep();
        }

        if !snapshot.committed_text.is_empty() {
            client_insert_text(client, &snapshot.committed_text);
        }

        if !snapshot.composing_text.is_empty() {
            client_set_marked_text(client, snapshot);
        } else if snapshot.state_changed || !snapshot.committed_text.is_empty() {
            client_clear_marked_text(client);
        }

        with_shared_candidate_panel(mtm, |panel| {
            if (snapshot.candidate_visible && !snapshot.candidates.is_empty())
                || !snapshot.tool_tip_text.is_empty()
            {
                let rect = client_cursor_rect(client);
                panel.update_and_show(snapshot, appearance, rect, mtm);
            } else {
                panel.hide();
            }
        });
    }

    fn build_menu(&self, mtm: MainThreadMarker) -> Retained<NSMenu> {
        let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("KeyKey"));
        let Some(eng_lock) = global_engine() else {
            return menu;
        };
        let Ok(eng) = eng_lock.lock() else {
            return menu;
        };

        let active_id = eng.runtime.primary_input_method();
        let all_ims = eng.runtime.available_input_methods();
        for im in &all_ims {
            if im.suppressed {
                continue;
            }
            let item = make_menu_item(
                mtm,
                &im.localized_name,
                &format!("im:{}", im.identifier),
                im.identifier == active_id && !eng.english_mode,
            );
            menu.addItem(&item);
        }

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        // Chinese / English toggle
        let en_item = make_menu_item(
            mtm,
            "英文輸入模式 (Shift)",
            "mode:toggle_en",
            eng.english_mode,
        );
        menu.addItem(&en_item);

        // Traditional / Simplified toggle
        let sc_item = make_menu_item(
            mtm,
            "輸出簡體中文 (Ctrl+Opt+S)",
            "mode:toggle_sc",
            eng.runtime.is_simplified_chinese_enabled(),
        );
        menu.addItem(&sc_item);

        // AssociatedPhrase (聯想字) toggle
        let assoc_item = make_menu_item(
            mtm,
            "聯想字預測 (⇧1–9 選字)",
            "mode:toggle_assoc",
            eng.runtime.is_associated_phrase_enabled(),
        );
        menu.addItem(&assoc_item);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        // Cantonese Romanization Scheme submenu
        let canto_parent = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("智慧粵語拼音方案"),
                None,
                &NSString::from_str(""),
            )
        };
        let canto_sub = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("智慧粵語拼音方案"));
        let cur_scheme = eng.current_cantonese_scheme();
        for scheme in [
            CantoneseScheme::Yale,
            CantoneseScheme::Jyutping,
            CantoneseScheme::SidneyLau,
            CantoneseScheme::EduHK,
        ] {
            canto_sub.addItem(&make_menu_item(
                mtm,
                scheme.display_name(),
                &format!("canto:scheme:{}", scheme.name()),
                scheme == cur_scheme,
            ));
        }
        canto_sub.addItem(&NSMenuItem::separatorItem(mtm));
        canto_sub.addItem(&make_menu_item(
            mtm,
            "懶音容錯 (n/l, ng/∅, -n/-ng)",
            "canto:toggle_fuzzy",
            eng.is_canto_fuzzy_enabled(),
        ));
        canto_sub.addItem(&make_menu_item(
            mtm,
            "聲母簡拼 (mgs → 唔該晒)",
            "canto:toggle_abbrev",
            eng.is_canto_abbrev_enabled(),
        ));
        canto_parent.setSubmenu(Some(&canto_sub));
        menu.addItem(&canto_parent);

        // Appearance submenu
        let ui_parent = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("候選欄外觀"),
                None,
                &NSString::from_str(""),
            )
        };
        let ui_sub = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str("候選欄外觀"));
        let app = eng.runtime.appearance_settings();
        ui_sub.addItem(&make_menu_item(
            mtm,
            "橫排候選欄 (Horizontal)",
            "ui:toggle_horiz",
            app.horizontal_candidate_panel,
        ));
        ui_sub.addItem(&NSMenuItem::separatorItem(mtm));
        for (mode_id, label) in [
            ("Auto", "跟隨系統 (Auto Light/Dark)"),
            ("Light", "淺色 (Light)"),
            ("Dark", "深色 (Dark)"),
            ("Classic", "經典 KeyKey 紫色 (Classic Purple)"),
        ] {
            ui_sub.addItem(&make_menu_item(
                mtm,
                label,
                &format!("theme:{mode_id}"),
                app.theme_mode == mode_id,
            ));
        }
        ui_parent.setSubmenu(Some(&ui_sub));
        menu.addItem(&ui_parent);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        menu.addItem(&make_menu_item(
            mtm,
            "符號與常用片語表 (Ctrl+Opt+.)",
            "util:symbol_picker",
            false,
        ));
        menu.addItem(&make_menu_item(
            mtm,
            "偏好設定…",
            "util:open_prefs",
            false,
        ));
        menu.addItem(&make_menu_item(
            mtm,
            "打開用戶設定及自訂 .cin 資料夾…",
            "util:open_user_dir",
            false,
        ));
        menu.addItem(&make_menu_item(
            mtm,
            "重新載入設定與碼表",
            "util:reload",
            false,
        ));

        menu
    }

    fn dispatch_menu_command(&self, cmd: &str, client: Option<&AnyObject>) {
        let Some(eng_lock) = global_engine() else {
            return;
        };
        if let Some(im_id) = cmd.strip_prefix("im:") {
            self.commit_composition_inner(client);
            if let Ok(mut eng) = eng_lock.lock() {
                eng.runtime.set_primary_input_method(im_id);
                eng.english_mode = false;
            }
            return;
        }
        if let Some(scheme_name) = cmd.strip_prefix("canto:scheme:") {
            if let Ok(mut eng) = eng_lock.lock() {
                eng.set_cantonese_scheme(CantoneseScheme::from_name(scheme_name));
            }
            return;
        }
        if let Some(theme_mode) = cmd.strip_prefix("theme:") {
            if let Ok(mut eng) = eng_lock.lock() {
                eng.set_theme_mode(theme_mode);
            }
            return;
        }

        match cmd {
            "mode:toggle_en" => {
                let entering_en = if let Ok(mut eng) = eng_lock.lock() {
                    eng.english_mode = !eng.english_mode;
                    eng.english_mode
                } else {
                    false
                };
                if entering_en {
                    self.commit_composition_inner(client);
                }
            }
            "mode:toggle_sc" => {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.runtime.toggle_simplified_chinese();
                }
            }
            "mode:toggle_assoc" => {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.runtime.toggle_associated_phrase();
                }
            }
            "canto:toggle_fuzzy" => {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.toggle_canto_fuzzy();
                }
            }
            "canto:toggle_abbrev" => {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.toggle_canto_abbrev();
                }
            }
            "ui:toggle_horiz" => {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.toggle_candidate_horizontal();
                }
            }
            "util:symbol_picker" => {
                if let Some(mtm) = MainThreadMarker::new() {
                    let active_client = client
                        .map(|c| unsafe { retain_any_object(c) })
                        .or_else(|| self.ivars().state.borrow().active_client.clone());
                    if let (Some(c), Ok(eng)) = (active_client, eng_lock.lock()) {
                        let cats = eng.runtime.symbol_categories();
                        let appearance = eng.runtime.appearance_settings().clone();
                        drop(eng);
                        self.toggle_symbol_picker(&c, cats, &appearance, mtm);
                    }
                }
            }
            "util:open_prefs" => {
                launch_preferences_app();
            }
            "util:open_user_dir" => {
                if let Ok(eng) = eng_lock.lock() {
                    let user_dir = eng.runtime.user_dir().to_path_buf();
                    drop(eng);
                    let _ = Command::new("/usr/bin/open").arg(user_dir).spawn();
                }
            }
            "util:reload" => {
                if let Ok(mut eng) = eng_lock.lock() {
                    eng.reload_config();
                }
            }
            _ => {}
        }
    }
}

fn launch_preferences_app() {
    let bundle = NSBundle::mainBundle();
    let bundle_path = std::path::PathBuf::from(bundle.bundlePath().to_string());
    let embedded = bundle_path
        .join("Contents")
        .join("Helpers")
        .join("KeyKeyPreferences.app");
    if embedded.exists() {
        let _ = Command::new("/usr/bin/open").arg(embedded).spawn();
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().skip(1).take(5) {
            let dev_app = anc.join("dist").join("KeyKeyPreferences.app");
            if dev_app.exists() {
                let _ = Command::new("/usr/bin/open").arg(dev_app).spawn();
                return;
            }
        }
    }
}

fn make_menu_item(
    mtm: MainThreadMarker,
    title: &str,
    command_id: &str,
    checked: bool,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(title),
            Some(sel!(menuAction:)),
            &NSString::from_str(""),
        )
    };
    let rep = NSString::from_str(command_id);
    unsafe {
        item.setRepresentedObject(Some(&*rep));
    }
    item.setState(if checked {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    item
}

unsafe fn retain_any_object(obj: &AnyObject) -> Retained<AnyObject> {
    let ptr: *mut AnyObject = msg_send![obj, retain];
    Retained::from_raw(ptr).expect("retain returned null")
}

fn client_insert_text(client: &AnyObject, text: &str) {
    let ns_text = NSString::from_str(text);
    let repl = NSRange::new(NSNotFound as usize, 0);
    unsafe {
        let _: () = msg_send![client, insertText: &*ns_text, replacementRange: repl];
    }
}

fn client_clear_marked_text(client: &AnyObject) {
    let empty = NSString::from_str("");
    let sel = NSRange::new(0, 0);
    let repl = NSRange::new(NSNotFound as usize, 0);
    unsafe {
        let _: () = msg_send![
            client,
            setMarkedText: &*empty,
            selectionRange: sel,
            replacementRange: repl
        ];
    }
}

fn client_set_marked_text(client: &AnyObject, snapshot: &StepSnapshot) {
    let ns_text = NSString::from_str(&snapshot.composing_text);
    let utf16_len = ns_text.length();
    let attr = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns_text);

    // Base thin underline for the entire marked composition buffer
    if utf16_len > 0 {
        let thin_num = NSNumber::new_isize(NSUnderlineStyle::Single.0);
        unsafe {
            let thin_obj: &AnyObject = &*(Retained::as_ptr(&thin_num) as *const AnyObject);
            attr.addAttribute_value_range(
                NSUnderlineStyleAttributeName,
                thin_obj,
                NSRange::new(0, utf16_len),
            );
        }

        // Thick underline for active target clause(s) / active reading range
        let thick_num = NSNumber::new_isize(NSUnderlineStyle::Thick.0);
        let thick_obj: &AnyObject = unsafe { &*(Retained::as_ptr(&thick_num) as *const AnyObject) };

        for &(start, len) in &snapshot.solid_highlight_ranges {
            if len > 0 && start < utf16_len {
                let clamped_len = len.min(utf16_len - start);
                unsafe {
                    attr.addAttribute_value_range(
                        NSUnderlineStyleAttributeName,
                        thick_obj,
                        NSRange::new(start, clamped_len),
                    );
                }
            }
        }
        let (r_start, r_len) = snapshot.reading_range_utf16;
        if r_len > 0 && r_start < utf16_len {
            let clamped_len = r_len.min(utf16_len - r_start);
            unsafe {
                attr.addAttribute_value_range(
                    NSUnderlineStyleAttributeName,
                    thick_obj,
                    NSRange::new(r_start, clamped_len),
                );
            }
        }
    }

    let cursor = snapshot.cursor_index_utf16.min(utf16_len);
    let sel = NSRange::new(cursor, 0);
    let repl = NSRange::new(NSNotFound as usize, 0);
    unsafe {
        let _: () = msg_send![
            client,
            setMarkedText: &*attr,
            selectionRange: sel,
            replacementRange: repl
        ];
    }
}

fn client_cursor_rect(client: &AnyObject) -> NSRect {
    let mut actual = NSRange::new(0, 0);
    let query = NSRange::new(0, 0);
    let rect: NSRect = unsafe {
        msg_send![
            client,
            firstRectForCharacterRange: query,
            actualRange: &mut actual
        ]
    };
    if rect.size.width.is_nan() || rect.size.height.is_nan() {
        return NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
    }
    rect
}
