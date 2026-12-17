//! macOS virtual keycode & NSEvent modifier translation into KeyKey `OVKeyCode` / `OVKeyMask`.

use keykey_engine::engine::{
    KEY_BACKSPACE, KEY_DELETE, KEY_DOWN, KEY_END, KEY_ESC, KEY_HOME, KEY_LEFT, KEY_PAGE_DOWN,
    KEY_PAGE_UP, KEY_RETURN, KEY_RIGHT, KEY_SPACE, KEY_TAB, KEY_UP, MOD_CAPSLOCK, MOD_CTRL,
    MOD_NUMLOCK, MOD_OPT, MOD_SHIFT,
};

// Standard macOS NSEventModifierFlags bitmasks (from AppKit/NSEvent.h)
pub const NS_MOD_CAPS_LOCK: usize = 1 << 16;
pub const NS_MOD_SHIFT: usize = 1 << 17;
pub const NS_MOD_CONTROL: usize = 1 << 18;
pub const NS_MOD_OPTION: usize = 1 << 19;
pub const NS_MOD_COMMAND: usize = 1 << 20;
pub const NS_MOD_NUMERIC_PAD: usize = 1 << 21;

// macOS Carbon / HIToolbox virtual keycodes
pub const VK_RETURN: u16 = 0x24;
pub const VK_TAB: u16 = 0x30;
pub const VK_SPACE: u16 = 0x31;
pub const VK_BACKSPACE: u16 = 0x33;
pub const VK_ESCAPE: u16 = 0x35;
pub const VK_BACKSLASH: u16 = 0x2A;
pub const VK_PERIOD: u16 = 0x2F;
pub const VK_KEYPAD_ENTER: u16 = 0x4C;
pub const VK_KEYPAD_0: u16 = 0x52;
pub const VK_KEYPAD_1: u16 = 0x53;
pub const VK_KEYPAD_2: u16 = 0x54;
pub const VK_KEYPAD_3: u16 = 0x55;
pub const VK_KEYPAD_4: u16 = 0x56;
pub const VK_KEYPAD_5: u16 = 0x57;
pub const VK_KEYPAD_6: u16 = 0x58;
pub const VK_KEYPAD_7: u16 = 0x59;
pub const VK_KEYPAD_8: u16 = 0x5B;
pub const VK_KEYPAD_9: u16 = 0x5C;
pub const VK_HOME: u16 = 0x73;
pub const VK_PAGE_UP: u16 = 0x74;
pub const VK_FORWARD_DELETE: u16 = 0x75;
pub const VK_END: u16 = 0x77;
pub const VK_PAGE_DOWN: u16 = 0x79;
pub const VK_LEFT: u16 = 0x7B;
pub const VK_RIGHT: u16 = 0x7C;
pub const VK_DOWN: u16 = 0x7D;
pub const VK_UP: u16 = 0x7E;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// Let macOS / client application handle this key directly (e.g., Cmd+C, Function keys).
    PassThrough,
    /// Cycle enabled KeyKey input methods (`Ctrl + \`).
    CycleInputMethod,
    /// Toggle Traditional / Simplified Chinese conversion (`Ctrl + Option + <key>`).
    ToggleSimplified,
    /// Toggle the 18-category Symbol & Snippet Picker (`Ctrl + Option + .`).
    ToggleSymbolPicker,
    /// Forward translated keystroke to `EngineSession::handle_ov_key`.
    OvKey { key_code: u32, modifiers: u32 },
}

/// Tracks standalone Shift-tap (press Shift alone and release without pressing any other key)
/// to toggle Chinese / English input mode, matching classic KeyKey behavior.
#[derive(Debug, Default, Clone)]
pub struct ShiftTapTracker {
    shift_down: bool,
    tainted: bool,
}

impl ShiftTapTracker {
    pub fn reset(&mut self) {
        self.shift_down = false;
        self.tainted = false;
    }

    pub fn note_key_down(&mut self) {
        if self.shift_down {
            self.tainted = true;
        }
    }

    /// Processes an `NSEventTypeFlagsChanged` modifier bitmask.
    /// Returns `true` when a clean standalone Shift press+release completes.
    pub fn on_flags_changed(&mut self, flags: usize) -> bool {
        let shift = (flags & NS_MOD_SHIFT) != 0;
        let other_mods = (flags & (NS_MOD_CONTROL | NS_MOD_OPTION | NS_MOD_COMMAND)) != 0;

        if other_mods {
            self.tainted = true;
            self.shift_down = shift;
            return false;
        }

        if shift && !self.shift_down {
            // Shift pressed cleanly
            self.shift_down = true;
            self.tainted = false;
            false
        } else if !shift && self.shift_down {
            // Shift released
            let triggered = !self.tainted;
            self.shift_down = false;
            self.tainted = false;
            triggered
        } else {
            false
        }
    }
}

/// Converts macOS keyDown metadata into a `KeyAction`.
pub fn translate_key_down(
    mac_key_code: u16,
    modifier_flags: usize,
    characters: &str,
    characters_ignoring_modifiers: &str,
    toggle_im_with_ctrl_backslash: bool,
    converter_toggle_key: &str,
) -> KeyAction {
    // Never intercept Command shortcuts (Cmd+C, Cmd+V, Cmd+Space, etc.)
    if (modifier_flags & NS_MOD_COMMAND) != 0 {
        return KeyAction::PassThrough;
    }

    let ctrl = (modifier_flags & NS_MOD_CONTROL) != 0;
    let opt = (modifier_flags & NS_MOD_OPTION) != 0;
    let shift = (modifier_flags & NS_MOD_SHIFT) != 0;
    let caps = (modifier_flags & NS_MOD_CAPS_LOCK) != 0;
    let is_numpad = (modifier_flags & NS_MOD_NUMERIC_PAD) != 0
        && matches!(
            mac_key_code,
            VK_KEYPAD_0
                | VK_KEYPAD_1
                | VK_KEYPAD_2
                | VK_KEYPAD_3
                | VK_KEYPAD_4
                | VK_KEYPAD_5
                | VK_KEYPAD_6
                | VK_KEYPAD_7
                | VK_KEYPAD_8
                | VK_KEYPAD_9
                | VK_KEYPAD_ENTER
        );

    // Ctrl + \ cycles input methods
    if toggle_im_with_ctrl_backslash && ctrl && !opt && !shift && mac_key_code == VK_BACKSLASH {
        return KeyAction::CycleInputMethod;
    }

    // Ctrl + Option + . toggles the 18-category Symbol & Snippet Picker
    if ctrl && opt && !shift && mac_key_code == VK_PERIOD {
        return KeyAction::ToggleSymbolPicker;
    }

    // Ctrl + Option + <converter_toggle_key> (default 's') toggles TC <-> SC
    if ctrl && opt && !shift && !converter_toggle_key.is_empty() {
        if let (Some(target), Some(ch)) = (
            converter_toggle_key.chars().next(),
            characters_ignoring_modifiers.chars().next(),
        ) {
            if ch.eq_ignore_ascii_case(&target) {
                return KeyAction::ToggleSimplified;
            }
        }
    }

    let mut ov_mods: u32 = 0;
    if shift {
        ov_mods |= MOD_SHIFT;
    }
    if ctrl {
        ov_mods |= MOD_CTRL;
    }
    if opt {
        ov_mods |= MOD_OPT;
    }
    if caps {
        ov_mods |= MOD_CAPSLOCK;
    }
    if is_numpad {
        ov_mods |= MOD_NUMLOCK;
    }

    // 1. Special / navigation virtual keycodes
    let special = match mac_key_code {
        VK_RETURN | VK_KEYPAD_ENTER => Some(KEY_RETURN),
        VK_TAB => Some(KEY_TAB),
        VK_SPACE => Some(KEY_SPACE),
        VK_BACKSPACE => Some(KEY_BACKSPACE),
        VK_ESCAPE => Some(KEY_ESC),
        VK_FORWARD_DELETE => Some(KEY_DELETE),
        VK_HOME => Some(KEY_HOME),
        VK_END => Some(KEY_END),
        VK_PAGE_UP => Some(KEY_PAGE_UP),
        VK_PAGE_DOWN => Some(KEY_PAGE_DOWN),
        VK_LEFT => Some(KEY_LEFT),
        VK_RIGHT => Some(KEY_RIGHT),
        VK_UP => Some(KEY_UP),
        VK_DOWN => Some(KEY_DOWN),
        VK_KEYPAD_0 => Some(b'0' as u32),
        VK_KEYPAD_1 => Some(b'1' as u32),
        VK_KEYPAD_2 => Some(b'2' as u32),
        VK_KEYPAD_3 => Some(b'3' as u32),
        VK_KEYPAD_4 => Some(b'4' as u32),
        VK_KEYPAD_5 => Some(b'5' as u32),
        VK_KEYPAD_6 => Some(b'6' as u32),
        VK_KEYPAD_7 => Some(b'7' as u32),
        VK_KEYPAD_8 => Some(b'8' as u32),
        VK_KEYPAD_9 => Some(b'9' as u32),
        _ => None,
    };

    if let Some(key_code) = special {
        return KeyAction::OvKey {
            key_code,
            modifiers: ov_mods,
        };
    }

    // 2. Printable ASCII characters
    // When Ctrl or Option is held, macOS `characters` may be control-char or dead-key unicode;
    // prefer `characters_ignoring_modifiers` so shortcuts like Ctrl+2..6, Ctrl+9, Ctrl+Opt+G work.
    let source = if ctrl || opt {
        characters_ignoring_modifiers
    } else {
        characters
    };

    let mut chars = source.chars();
    let Some(ch) = chars.next() else {
        return KeyAction::PassThrough;
    };
    if chars.next().is_some() {
        return KeyAction::PassThrough;
    }

    let code = ch as u32;
    // Printable ASCII range (0x20..=0x7E)
    if (0x20..=0x7E).contains(&code) {
        return KeyAction::OvKey {
            key_code: code,
            modifiers: ov_mods,
        };
    }

    // Fallback to characters_ignoring_modifiers if shifted/option produced non-ASCII
    if let Some(base_ch) = characters_ignoring_modifiers.chars().next() {
        let base_code = base_ch as u32;
        if (0x20..=0x7E).contains(&base_code) && !opt {
            return KeyAction::OvKey {
                key_code: base_code,
                modifiers: ov_mods,
            };
        }
    }

    KeyAction::PassThrough
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_shortcuts_always_passthrough() {
        assert_eq!(
            translate_key_down(0x08, NS_MOD_COMMAND, "c", "c", true, "s"),
            KeyAction::PassThrough
        );
        assert_eq!(
            translate_key_down(VK_SPACE, NS_MOD_COMMAND, " ", " ", true, "s"),
            KeyAction::PassThrough
        );
    }

    #[test]
    fn test_ctrl_backslash_and_tc2sc_shortcuts() {
        assert_eq!(
            translate_key_down(VK_BACKSLASH, NS_MOD_CONTROL, "\x1c", "\\", true, "s"),
            KeyAction::CycleInputMethod
        );
        assert_eq!(
            translate_key_down(0x01, NS_MOD_CONTROL | NS_MOD_OPTION, "", "s", true, "s"),
            KeyAction::ToggleSimplified
        );
    }

    #[test]
    fn test_special_and_printable_keys() {
        assert_eq!(
            translate_key_down(VK_RETURN, 0, "\r", "\r", true, "s"),
            KeyAction::OvKey {
                key_code: KEY_RETURN,
                modifiers: 0
            }
        );
        assert_eq!(
            translate_key_down(VK_BACKSPACE, 0, "\x7f", "\x7f", true, "s"),
            KeyAction::OvKey {
                key_code: KEY_BACKSPACE,
                modifiers: 0
            }
        );
        assert_eq!(
            translate_key_down(VK_LEFT, NS_MOD_SHIFT, "", "", true, "s"),
            KeyAction::OvKey {
                key_code: KEY_LEFT,
                modifiers: MOD_SHIFT
            }
        );
        assert_eq!(
            translate_key_down(0x00, 0, "a", "a", true, "s"),
            KeyAction::OvKey {
                key_code: b'a' as u32,
                modifiers: 0
            }
        );
        assert_eq!(
            translate_key_down(0x13, NS_MOD_CONTROL, "2", "2", true, "s"),
            KeyAction::OvKey {
                key_code: b'2' as u32,
                modifiers: MOD_CTRL
            }
        );
        assert_eq!(
            translate_key_down(VK_KEYPAD_5, NS_MOD_NUMERIC_PAD, "5", "5", true, "s"),
            KeyAction::OvKey {
                key_code: b'5' as u32,
                modifiers: MOD_NUMLOCK
            }
        );
    }

    #[test]
    fn test_shift_tap_tracker() {
        let mut tracker = ShiftTapTracker::default();
        // Clean tap
        assert!(!tracker.on_flags_changed(NS_MOD_SHIFT));
        assert!(tracker.on_flags_changed(0));

        // Shift + key (e.g. typing 'A') must NOT toggle
        assert!(!tracker.on_flags_changed(NS_MOD_SHIFT));
        tracker.note_key_down();
        assert!(!tracker.on_flags_changed(0));

        // Shift + Cmd must NOT toggle
        assert!(!tracker.on_flags_changed(NS_MOD_SHIFT));
        assert!(!tracker.on_flags_changed(NS_MOD_SHIFT | NS_MOD_COMMAND));
        assert!(!tracker.on_flags_changed(0));
    }
}
