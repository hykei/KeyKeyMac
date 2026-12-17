//! Pure-Rust Cantonese Phonetic Engine (`SmartCantonese` — `智慧粵語`).
//!
//! Single Source of Truth for:
//! - Cantonese romanization parsers: Cantonese Yale (default, with native low-register `-h`
//!   and optional numeric tones `1–6`), LSHK Jyutping, Sidney Lau / HK Habitual, and EduHK / ILE.
//! - Hong Kong lazy-sound fuzzy mergers (`n/l`, `ng/∅`, `gw/g`, `kw/k`, `-n/-ng`, `-t/-k`).
//! - 2–4 syllable initial abbreviations ("簡拼", e.g., `mgs -> 唔該晒`, `gdw -> 廣東話`,
//!   `jhy` / `zhj -> 張學友`).
//! - Yale diacritic & ASCII formatters for offline reverse lookup and `OneKey` `` `y ``.
//! - Continuous multi-syllable character-offset DAG + Viterbi decoder with tone filtering,
//!   cursor editing, `Shift+Arrow` phrase marking, `Ctrl+2..6` quick save, `Tab` `斷詞`,
//!   candidate pinning/learning, and inline exclusions.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::klm::LexiconStore;
use crate::user_db::UserLearningCache;

/// Disjoint Cantonese lexicon namespaces inside `"KKLM2026"` v2/v1 KLM and `KeyKey.db`.
pub const CANTONESE_KEY_PREFIX: &str = "@C:";
pub const CANTONESE_TONED_PREFIX: &str = "@CT:";
pub const CANTONESE_ABBREV_PREFIX: &str = "@CA:";
pub const CANTONESE_REV_PREFIX: &str = "@CR:";
pub const CANTONESE_PHRASE_TONES_PREFIX: &str = "@CP:";

const MAX_PHRASE_LEN: usize = 6;
const MAX_SYLLABLE_BYTES: usize = 9;
const UNK_SYLLABLE_SCORE: f32 = -12.0;
const INCOMPLETE_PREFIX_SCORE: f32 = -8.5;
const UNK_BACKOFF: f32 = -0.35;
const SYLLABLE_STEP_COST: f32 = -0.30;
const PHRASE_LENGTH_BONUS_PER_EXTRA_SLOT: f32 = 0.35;
const ABBREV_SCORE_OFFSET: f32 = -1.20;
const FUZZY_SINGLE_PENALTY: f32 = -0.20;
const FUZZY_DOUBLE_PENALTY: f32 = -0.35;
const USER_OVERRIDE_BONUS: f32 = 6.5;
const PINNED_BONUS: f32 = 25.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CantoneseScheme {
    Yale,
    Jyutping,
    SidneyLau,
    EduHK,
}

impl Default for CantoneseScheme {
    fn default() -> Self {
        Self::Yale
    }
}

impl CantoneseScheme {
    pub fn from_name(name: &str) -> Self {
        let lower = name.trim().to_ascii_lowercase();
        match lower.as_str() {
            "jyutping" | "lshk" | "jp" | "粵拼" => Self::Jyutping,
            "sidneylau" | "sidney lau" | "sidney-lau" | "lau" | "hk" | "劉錫祥" => {
                Self::SidneyLau
            }
            "eduhk" | "ile" | "教院" => Self::EduHK,
            _ => Self::Yale,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Yale => "Yale",
            Self::Jyutping => "Jyutping",
            Self::SidneyLau => "SidneyLau",
            Self::EduHK => "EduHK",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Yale => "耶魯粵語 (Yale)",
            Self::Jyutping => "香港語言學學會粵拼 (Jyutping)",
            Self::SidneyLau => "劉錫祥 / 香港慣用拼音 (Sidney Lau)",
            Self::EduHK => "教育學院拼音 (EduHK / ILE)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToneFilter {
    Any,
    Exact(u8),   // 1..=6
    LowRegister, // Yale `-h`: tones 4, 5, 6
}

impl ToneFilter {
    pub fn matches_tone(self, tone: u8) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(t) => t == tone,
            Self::LowRegister => (4..=6).contains(&tone),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ParsedCantoneseSyllable {
    pub jyutping_base: String,
    pub tone: ToneFilter,
}

/// Canonical Jyutping initials sorted longest-first for deterministic prefix matching.
const JYUTPING_INITIALS: &[&str] = &[
    "ng", "gw", "kw", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "w", "z", "c", "s",
    "j",
];

/// Canonical Jyutping finals (including colloquial Cantonese finals present in `rime-cantonese`).
const JYUTPING_FINALS: &[&str] = &[
    "aa", "aai", "aau", "aam", "aan", "aang", "aap", "aat", "aak", "a", "ai", "au", "am", "an",
    "ang", "ap", "at", "ak", "e", "ei", "eu", "em", "en", "eng", "ep", "et", "ek", "i", "iu",
    "im", "in", "ing", "ip", "it", "ik", "o", "oi", "ou", "om", "on", "ong", "op", "ot", "ok",
    "u", "ui", "um", "un", "ung", "up", "ut", "uk", "oe", "oeng", "oek", "oet", "eoi", "eon",
    "eot", "yu", "yun", "yut",
];

pub fn is_valid_jyutping_final(f: &str) -> bool {
    JYUTPING_FINALS.contains(&f)
}

/// Returns true iff `base` is a valid toneless canonical Jyutping syllable.
pub fn is_valid_jyutping_base(base: &str) -> bool {
    if base.is_empty() || base.len() > 6 || !base.is_ascii() {
        return false;
    }
    if base == "m" || base == "ng" {
        return true;
    }
    if is_valid_jyutping_final(base) {
        return !matches!(base, "yu" | "yun" | "yut");
    }
    for &init in JYUTPING_INITIALS {
        if let Some(rest) = base.strip_prefix(init) {
            if !rest.is_empty() && is_valid_jyutping_final(rest) {
                return true;
            }
        }
    }
    false
}

/// Splits a Jyutping syllable such as `"hoeng1"`, `"m4"`, `"ng5"`, `"aa"` into `(base, Option<tone>)`.
pub fn split_jyutping_syllable(raw: &str) -> Option<(String, Option<u8>)> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || !trimmed.is_ascii() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let (base, tone) = if bytes.len() >= 2 && (b'1'..=b'6').contains(&bytes[bytes.len() - 1]) {
        (&trimmed[..bytes.len() - 1], Some(bytes[bytes.len() - 1] - b'0'))
    } else {
        (trimmed.as_str(), None)
    };
    if is_valid_jyutping_base(base) {
        Some((base.to_string(), tone))
    } else {
        None
    }
}

/// Strips trailing tone marker:
/// - Numeric digits `1..=6` (or `7..=9` -> `1`/`3`/`6` when `allow_entering_789` is true)
/// - Rime/TypeDuck non-numeric letter tone suffixes (`v`=1, `x`=2, `q`=3, `vv`=4, `xx`=5, `qq`=6),
///   which never occur in any valid Cantonese syllable across Yale, Jyutping, Sidney Lau, or EduHK.
fn strip_trailing_tone_digit(s: &str, allow_entering_789: bool) -> Option<(&str, Option<u8>)> {
    if s.is_empty() {
        return None;
    }
    let b = s.as_bytes();
    let last = b[b.len() - 1];
    let (stem, tone) = if last.is_ascii_digit() {
        if b.len() < 2 {
            return None;
        }
        let tone = match last {
            b'1'..=b'6' => last - b'0',
            b'7' if allow_entering_789 => 1,
            b'8' if allow_entering_789 => 3,
            b'9' if allow_entering_789 => 6,
            _ => return None,
        };
        (&s[..b.len() - 1], Some(tone))
    } else if let Some(st) = s.strip_suffix("vv") {
        (st, Some(4))
    } else if let Some(st) = s.strip_suffix("xx") {
        (st, Some(5))
    } else if let Some(st) = s.strip_suffix("qq") {
        (st, Some(6))
    } else if let Some(st) = s.strip_suffix('v') {
        (st, Some(1))
    } else if let Some(st) = s.strip_suffix('x') {
        (st, Some(2))
    } else if let Some(st) = s.strip_suffix('q') {
        (st, Some(3))
    } else {
        (s, None)
    };
    if stem.is_empty()
        || stem
            .bytes()
            .any(|c| !c.is_ascii_lowercase() || matches!(c, b'v' | b'x' | b'q'))
    {
        return None;
    }
    Some((stem, tone))
}

fn push_unique_parsed(
    out: &mut Vec<ParsedCantoneseSyllable>,
    base: String,
    tone: ToneFilter,
) {
    if !is_valid_jyutping_base(&base) {
        return;
    }
    let item = ParsedCantoneseSyllable {
        jyutping_base: base,
        tone,
    };
    if !out.contains(&item) {
        out.push(item);
    }
}

/// Strips optional Yale low-register `-h` marker from a final string.
/// In standard Cantonese Yale, `-h` sits immediately before the final consonant coda
/// (`ng`, `m`, `n`, `p`, `t`, `k`) or at the very end of an open vowel / diphthong / syllabic nasal.
fn strip_yale_low_h(final_str: &str) -> (&str, bool) {
    if final_str.ends_with('h') && final_str.len() >= 2 {
        return (&final_str[..final_str.len() - 1], true);
    }
    (final_str, false)
}

fn split_yale_final_low_h(final_str: &str) -> Option<(String, bool)> {
    if final_str.is_empty() {
        return None;
    }
    for coda in ["ng", "m", "n", "p", "t", "k"] {
        if let Some(before_coda) = final_str.strip_suffix(coda) {
            if let Some(nuc) = before_coda.strip_suffix('h') {
                if !nuc.is_empty() {
                    return Some((format!("{nuc}{coda}"), true));
                }
            }
            return Some((final_str.to_string(), false));
        }
    }
    let (stripped, had_h) = strip_yale_low_h(final_str);
    Some((stripped.to_string(), had_h))
}

fn map_yale_final(init_jp: &str, yale_fin: &str) -> Option<(&'static str, &'static str)> {
    // Returns (effective_jyutping_initial_override_or_empty_flag, jyutping_final)
    // Special case: empty initial + yu/yun/yut -> Jyutping jyu/jyun/jyut.
    let jp_fin = match yale_fin {
        "a" => "aa",
        "aa" => "aa",
        "aai" => "aai",
        "aau" => "aau",
        "aam" => "aam",
        "aan" => "aan",
        "aang" => "aang",
        "aap" => "aap",
        "aat" => "aat",
        "aak" => "aak",
        "ai" => "ai",
        "au" => "au",
        "am" => "am",
        "an" => "an",
        "ang" => "ang",
        "ap" => "ap",
        "at" => "at",
        "ak" => "ak",
        "e" => "e",
        "ei" => "ei",
        "em" => "em",
        "en" => "en",
        "eng" => "eng",
        "ep" => "ep",
        "et" => "et",
        "ek" => "ek",
        "eu" => "oe",
        "eung" => "oeng",
        "euk" => "oek",
        "eui" => "eoi",
        "eun" => "eon",
        "eut" => "eot",
        "i" => "i",
        "iu" => "iu",
        "im" => "im",
        "in" => "in",
        "ing" => "ing",
        "ip" => "ip",
        "it" => "it",
        "ik" => "ik",
        "o" => "o",
        "oi" => "oi",
        "ou" => "ou",
        "om" => "om",
        "on" => "on",
        "ong" => "ong",
        "op" => "op",
        "ot" => "ot",
        "ok" => "ok",
        "u" => "u",
        "ui" => "ui",
        "um" => "um",
        "un" => "un",
        "ung" => "ung",
        "up" => "up",
        "ut" => "ut",
        "uk" => "uk",
        "yu" => "yu",
        "yun" => "yun",
        "yut" => "yut",
        _ => return None,
    };
    if init_jp.is_empty() && matches!(jp_fin, "yu" | "yun" | "yut") {
        return Some(("j", jp_fin));
    }
    Some(("", jp_fin))
}

fn parse_yale(raw: &str) -> Vec<ParsedCantoneseSyllable> {
    let mut out = Vec::new();
    let Some((stem, digit_tone)) = strip_trailing_tone_digit(raw, false) else {
        return out;
    };
    if stem.is_empty() || stem.len() > MAX_SYLLABLE_BYTES {
        return out;
    }

    // Syllabic nasals: m, mh, ng, ngh
    if stem == "m" || stem == "ng" {
        let tf = match digit_tone {
            Some(t) => ToneFilter::Exact(t),
            None => ToneFilter::Any,
        };
        push_unique_parsed(&mut out, stem.to_string(), tf);
        return out;
    }
    if stem == "mh" || stem == "ngh" {
        let base = &stem[..stem.len() - 1];
        let tf = match digit_tone {
            Some(t) if (4..=6).contains(&t) => ToneFilter::Exact(t),
            Some(_) => return out,
            None => ToneFilter::LowRegister,
        };
        push_unique_parsed(&mut out, base.to_string(), tf);
        return out;
    }

    // Yale `yu` / `yun` / `yut` / `yuh` / `yuhn` / `yuht` collapse initial `y` + `yu`.
    if stem.starts_with("yu") && !stem.starts_with("yung") && !stem.starts_with("yuk") && !stem.starts_with("yuhng") && !stem.starts_with("yuhk") {
        if let Some((clean_fin, had_h)) = split_yale_final_low_h(stem) {
            if matches!(clean_fin.as_str(), "yu" | "yun" | "yut") {
                let tf = match (had_h, digit_tone) {
                    (true, Some(t)) if (4..=6).contains(&t) => Some(ToneFilter::Exact(t)),
                    (true, Some(_)) => None,
                    (true, None) => Some(ToneFilter::LowRegister),
                    (false, Some(t)) => Some(ToneFilter::Exact(t)),
                    (false, None) => Some(ToneFilter::Any),
                };
                if let Some(tf) = tf {
                    push_unique_parsed(&mut out, format!("j{clean_fin}"), tf);
                }
            }
        }
    }

    // Initial table for Yale (longest-first).
    const YALE_INITIALS: &[(&str, &str)] = &[
        ("ch", "c"),
        ("ng", "ng"),
        ("gw", "gw"),
        ("kw", "kw"),
        ("b", "b"),
        ("p", "p"),
        ("m", "m"),
        ("f", "f"),
        ("d", "d"),
        ("t", "t"),
        ("n", "n"),
        ("l", "l"),
        ("g", "g"),
        ("k", "k"),
        ("h", "h"),
        ("w", "w"),
        ("j", "z"),
        ("s", "s"),
        ("y", "j"),
        ("", ""),
    ];

    for &(y_init, jp_init) in YALE_INITIALS {
        let Some(rest) = stem.strip_prefix(y_init) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        // Prevent double-y like `yyu` or empty initial matching after valid initial when vowel absent.
        if y_init == "y" && rest.starts_with("yu") {
            continue;
        }
        if let Some((clean_fin, had_h)) = split_yale_final_low_h(rest) {
            if let Some((init_override, jp_fin)) = map_yale_final(jp_init, &clean_fin) {
                let tf = match (had_h, digit_tone) {
                    (true, Some(t)) if (4..=6).contains(&t) => ToneFilter::Exact(t),
                    (true, Some(_)) => continue,
                    (true, None) => ToneFilter::LowRegister,
                    (false, Some(t)) => ToneFilter::Exact(t),
                    (false, None) => ToneFilter::Any,
                };
                let eff_init = if !init_override.is_empty() {
                    init_override
                } else {
                    jp_init
                };
                // Disallow invalid zero-initial `j` collisions (e.g. `yi` handled by y_init="y").
                if y_init.is_empty() && matches!(clean_fin.as_str(), "yu" | "yun" | "yut") {
                    continue;
                }
                let base = format!("{eff_init}{jp_fin}");
                push_unique_parsed(&mut out, base, tf);
                if clean_fin == "a" {
                    push_unique_parsed(&mut out, format!("{eff_init}a"), tf);
                } else if jp_fin == "oe" {
                    push_unique_parsed(&mut out, format!("{eff_init}eu"), tf);
                } else if jp_fin == "eot" {
                    push_unique_parsed(&mut out, format!("{eff_init}oet"), tf);
                }
                if !y_init.is_empty() {
                    break;
                }
            }
        }
    }
    out
}

fn parse_jyutping(raw: &str) -> Vec<ParsedCantoneseSyllable> {
    let mut out = Vec::new();
    let Some((stem, digit_tone)) = strip_trailing_tone_digit(raw, false) else {
        return out;
    };
    if is_valid_jyutping_base(stem) {
        let tf = match digit_tone {
            Some(t) => ToneFilter::Exact(t),
            None => ToneFilter::Any,
        };
        push_unique_parsed(&mut out, stem.to_string(), tf);
    }
    out
}

fn parse_sidney_lau(raw: &str) -> Vec<ParsedCantoneseSyllable> {
    let mut out = Vec::new();
    let Some((stem, digit_tone)) = strip_trailing_tone_digit(raw, true) else {
        return out;
    };
    if stem.is_empty() || stem.len() > MAX_SYLLABLE_BYTES {
        return out;
    }
    let tf = match digit_tone {
        Some(t) => ToneFilter::Exact(t),
        None => ToneFilter::Any,
    };
    if stem == "m" || stem == "ng" {
        push_unique_parsed(&mut out, stem.to_string(), tf);
        return out;
    }
    // Bare `ue` / `uen` / `uet` or `yue` / `yuen` / `yuet` -> `jyu` / `jyun` / `jyut`
    // Note: in Sidney Lau, `yun` is also `jeon` (e.g. 潤 `jeon6` = `yun6`) and `yut` is `jeot`.
    match stem {
        "ue" | "yue" | "yu" => {
            push_unique_parsed(&mut out, "jyu".to_string(), tf);
            return out;
        }
        "uen" | "yuen" => {
            push_unique_parsed(&mut out, "jyun".to_string(), tf);
            return out;
        }
        "yun" => {
            push_unique_parsed(&mut out, "jeon".to_string(), tf);
            push_unique_parsed(&mut out, "jyun".to_string(), tf);
            return out;
        }
        "uet" | "yuet" => {
            push_unique_parsed(&mut out, "jyut".to_string(), tf);
            return out;
        }
        "yut" => {
            push_unique_parsed(&mut out, "jeot".to_string(), tf);
            push_unique_parsed(&mut out, "jyut".to_string(), tf);
            return out;
        }
        _ => {}
    }

    const LAU_INITIALS: &[(&str, &str)] = &[
        ("ch", "c"),
        ("sh", "s"),
        ("ts", "c"),
        ("ng", "ng"),
        ("gw", "gw"),
        ("kw", "kw"),
        ("b", "b"),
        ("p", "p"),
        ("m", "m"),
        ("f", "f"),
        ("d", "d"),
        ("t", "t"),
        ("n", "n"),
        ("l", "l"),
        ("g", "g"),
        ("k", "k"),
        ("h", "h"),
        ("w", "w"),
        ("j", "z"),
        ("s", "s"),
        ("y", "j"),
        ("", ""),
    ];

    for &(l_init, jp_init) in LAU_INITIALS {
        let Some(rest) = stem.strip_prefix(l_init) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let mapped_finals: &[&str] = match rest {
            "a" | "aa" => &["aa", "a"],
            "oh" | "o" => &["o"],
            "oo" | "u" => &["u"],
            "ooi" => &["ui"],
            "oon" => &["un"],
            "oot" => &["ut"],
            "ui" => &["eoi", "ui"],
            "un" => &["eon", "un"],
            "ut" => &["eot", "ut"],
            "ue" | "yu" => &["yu"],
            "uen" | "yun" => &["yun"],
            "uet" | "yut" => &["yut"],
            "eu" => &["oe", "eu"],
            "eung" => &["oeng"],
            "euk" => &["oek"],
            "eui" => &["eoi"],
            "eun" => &["eon"],
            "eut" => &["eot", "oet"],
            _ if is_valid_jyutping_final(rest) => &[rest],
            _ => &[],
        };
        if !mapped_finals.is_empty() {
            for &jf in mapped_finals {
                push_unique_parsed(&mut out, format!("{jp_init}{jf}"), tf);
            }
            if !l_init.is_empty() {
                break;
            }
        }
    }
    out
}

fn parse_eduhk(raw: &str) -> Vec<ParsedCantoneseSyllable> {
    let mut out = Vec::new();
    let Some((stem, digit_tone)) = strip_trailing_tone_digit(raw, true) else {
        return out;
    };
    if stem.is_empty() || stem.len() > MAX_SYLLABLE_BYTES {
        return out;
    }
    let tf = match digit_tone {
        Some(t) => ToneFilter::Exact(t),
        None => ToneFilter::Any,
    };
    if stem == "m" || stem == "ng" {
        push_unique_parsed(&mut out, stem.to_string(), tf);
        return out;
    }
    // Bare `y` / `yu` / `yue` / `yn` / `yun` / `yuen` / `yt` / `yut` / `yuet` -> `jyu` / `jyun` / `jyut`
    match stem {
        "y" | "yu" | "yue" => {
            push_unique_parsed(&mut out, "jyu".to_string(), tf);
            return out;
        }
        "yn" | "yun" | "yuen" => {
            push_unique_parsed(&mut out, "jyun".to_string(), tf);
            return out;
        }
        "yt" | "yut" | "yuet" => {
            push_unique_parsed(&mut out, "jyut".to_string(), tf);
            return out;
        }
        _ => {}
    }

    const EDU_INITIALS: &[(&str, &str)] = &[
        ("dz", "z"),
        ("ts", "c"),
        ("ng", "ng"),
        ("gw", "gw"),
        ("kw", "kw"),
        ("b", "b"),
        ("p", "p"),
        ("m", "m"),
        ("f", "f"),
        ("d", "d"),
        ("t", "t"),
        ("n", "n"),
        ("l", "l"),
        ("g", "g"),
        ("k", "k"),
        ("h", "h"),
        ("w", "w"),
        ("z", "z"),
        ("s", "s"),
        ("j", "j"),
        ("", ""),
    ];

    for &(e_init, jp_init) in EDU_INITIALS {
        let Some(rest) = stem.strip_prefix(e_init) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let jp_fin = match rest {
            "y" | "yu" | "yue" => "yu",
            "yn" | "yun" | "yuen" => "yun",
            "yt" | "yut" | "yuet" => "yut",
            "oey" => "eoi",
            "oen" => "eon",
            "oet" => "eot",
            _ if is_valid_jyutping_final(rest) => rest,
            _ => continue,
        };
        push_unique_parsed(&mut out, format!("{jp_init}{jp_fin}"), tf);
        if jp_fin == "eot" {
            push_unique_parsed(&mut out, format!("{jp_init}oet"), tf);
        }
        if !e_init.is_empty() {
            break;
        }
    }
    out
}

/// Parses a single ASCII romanization token under the active `CantoneseScheme`.
pub fn parse_cantonese_syllable(
    scheme: CantoneseScheme,
    raw: &str,
) -> Vec<ParsedCantoneseSyllable> {
    let lower = raw.to_ascii_lowercase();
    match scheme {
        CantoneseScheme::Yale => parse_yale(&lower),
        CantoneseScheme::Jyutping => parse_jyutping(&lower),
        CantoneseScheme::SidneyLau => parse_sidney_lau(&lower),
        CantoneseScheme::EduHK => parse_eduhk(&lower),
    }
}

/// Returns true iff `raw` is a valid prefix of at least one syllable in `scheme`
/// (used to keep mid-syllable typing like `"h"`, `"heun"`, `"gw"` as clean preview tails).
pub fn is_valid_cantonese_prefix(scheme: CantoneseScheme, raw: &str) -> bool {
    if raw.is_empty() || raw.len() > MAX_SYLLABLE_BYTES || !raw.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    if !parse_cantonese_syllable(scheme, raw).is_empty() {
        return true;
    }
    // Check if appending common continuation letters forms a valid syllable
    // (including `h`+vowel completions for Yale/Sidney Lau `ch...` initials and `z`/`s`/`w`+vowel).
    const CONTINUATIONS: &[&str] = &[
        "a", "aa", "ai", "au", "am", "an", "ang", "ap", "at", "ak", "e", "ei", "eu", "eng", "ek",
        "eung", "euk", "eui", "eun", "eut", "i", "iu", "im", "in", "ing", "ip", "it", "ik", "o",
        "oi", "ou", "on", "ong", "ot", "ok", "oh", "oo", "ooi", "oon", "oot", "oe", "oeng", "oek",
        "oey", "oen", "oet", "eoi", "eon", "eot", "u", "ui", "un", "ung", "ut", "uk", "ue", "uen",
        "uet", "yu", "yun", "yut", "y", "yn", "yt", "g", "h", "n", "m", "p", "t", "k", "ng", "hng",
        "hn", "ht", "hk", "hm", "hp", "ha", "haa", "hai", "hau", "ham", "han", "hang", "hap",
        "hat", "hak", "he", "hei", "heu", "heng", "hek", "heung", "heuk", "heui", "heun", "heut",
        "hi", "him", "hin", "hing", "hip", "hit", "hik", "ho", "hoi", "hou", "hon", "hong", "hot",
        "hok", "hoh", "hoo", "hu", "hung", "huk", "hue", "hyu", "hyun", "hyut", "za", "sa", "wa",
    ];
    for &suf in CONTINUATIONS {
        if raw.len() + suf.len() > MAX_SYLLABLE_BYTES {
            continue;
        }
        let probe = format!("{raw}{suf}");
        if !parse_cantonese_syllable(scheme, &probe).is_empty() {
            return true;
        }
    }
    false
}

/// Splits a canonical Jyutping base into `(initial, final)`.
pub fn split_jyutping_init_final(base: &str) -> (&str, &str) {
    if base == "m" || base == "ng" {
        return ("", base);
    }
    for &init in JYUTPING_INITIALS {
        if let Some(rest) = base.strip_prefix(init) {
            if !rest.is_empty() && is_valid_jyutping_final(rest) {
                return (init, rest);
            }
        }
    }
    ("", base)
}

/// Expands a canonical Jyutping base with Hong Kong lazy-sound fuzzy mergers:
/// `n/l`, `ng/∅`, `gw/g`, `kw/k`, `-n/-ng`, `-t/-k`.
/// Exact base always carries penalty `0.0`; fuzzy variants carry negative penalties so exact wins.
pub fn expand_fuzzy_jyutping_bases(base: &str, fuzzy: bool) -> Vec<(String, f32)> {
    let mut out = vec![(base.to_string(), 0.0f32)];
    if !fuzzy || base == "m" || base == "ng" {
        return out;
    }
    let (init, fin) = split_jyutping_init_final(base);

    let mut init_alts: Vec<&str> = Vec::new();
    match init {
        "n" => init_alts.push("l"),
        "l" => init_alts.push("n"),
        "ng" => init_alts.push(""),
        "" if fin.starts_with('a') || fin.starts_with('o') || fin.starts_with('e') => {
            init_alts.push("ng");
        }
        "gw" if fin.starts_with('o') => init_alts.push("g"),
        "g" if fin.starts_with('o') => init_alts.push("gw"),
        "kw" if fin.starts_with('o') => init_alts.push("k"),
        "k" if fin.starts_with('o') => init_alts.push("kw"),
        _ => {}
    }

    let mut fin_alts: Vec<String> = Vec::new();
    if let Some(stem) = fin.strip_suffix("ng") {
        let cand = format!("{stem}n");
        if is_valid_jyutping_final(&cand) {
            fin_alts.push(cand);
        }
    } else if let Some(stem) = fin.strip_suffix('n') {
        let cand = format!("{stem}ng");
        if is_valid_jyutping_final(&cand) {
            fin_alts.push(cand);
        }
    } else if let Some(stem) = fin.strip_suffix('t') {
        let cand = format!("{stem}k");
        if is_valid_jyutping_final(&cand) {
            fin_alts.push(cand);
        }
    } else if let Some(stem) = fin.strip_suffix('k') {
        let cand = format!("{stem}t");
        if is_valid_jyutping_final(&cand) {
            fin_alts.push(cand);
        }
    }

    let mut push_alt = |cand: String, pen: f32| {
        if is_valid_jyutping_base(&cand) && !out.iter().any(|(b, _)| b == &cand) {
            out.push((cand, pen));
        }
    };

    for &ai in &init_alts {
        push_alt(format!("{ai}{fin}"), FUZZY_SINGLE_PENALTY);
    }
    for af in &fin_alts {
        push_alt(format!("{init}{af}"), FUZZY_SINGLE_PENALTY);
    }
    for &ai in &init_alts {
        for af in &fin_alts {
            push_alt(format!("{ai}{af}"), FUZZY_DOUBLE_PENALTY);
        }
    }
    out.truncate(6);
    out
}

/// Maps a 2..=4 letter scheme initial abbreviation (e.g. Yale `jhy`, Jyutping `zhj`, `mgs`, `gdw`)
/// to canonical `@CA:` Jyutping initial keys with penalties.
pub fn scheme_abbrev_to_jyutping_keys(
    scheme: CantoneseScheme,
    raw: &str,
    fuzzy: bool,
) -> Vec<(String, f32)> {
    let lower = raw.to_ascii_lowercase();
    if !(2..=4).contains(&lower.len()) || !lower.bytes().all(|b| b.is_ascii_lowercase()) {
        return Vec::new();
    }

    let mut acc: Vec<(String, f32)> = vec![(String::with_capacity(lower.len()), 0.0)];
    for ch in lower.chars() {
        let mut choices: Vec<(char, f32)> = match scheme {
            CantoneseScheme::Yale | CantoneseScheme::SidneyLau => match ch {
                'j' => vec![('z', 0.0)],
                'y' => vec![('j', 0.0)],
                _ => vec![(ch, 0.0)],
            },
            CantoneseScheme::EduHK => match ch {
                'd' => vec![('d', 0.0), ('z', -0.05)],
                't' => vec![('t', 0.0), ('c', -0.05)],
                _ => vec![(ch, 0.0)],
            },
            CantoneseScheme::Jyutping => vec![(ch, 0.0)],
        };
        if fuzzy {
            match ch {
                'l' => choices.push(('n', FUZZY_SINGLE_PENALTY)),
                'n' => choices.push(('l', FUZZY_SINGLE_PENALTY)),
                _ => {}
            }
        }
        let mut next = Vec::with_capacity((acc.len() * choices.len()).min(12));
        for (prefix, p_pen) in &acc {
            for &(c, c_pen) in &choices {
                let mut s = prefix.clone();
                s.push(c);
                next.push((s, p_pen + c_pen));
            }
        }
        next.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        next.truncate(8);
        acc = next;
    }

    let mut dedup: Vec<(String, f32)> = Vec::new();
    for (k, pen) in acc {
        if !dedup.iter().any(|(ek, _)| ek == &k) {
            dedup.push((k, pen));
        }
    }
    dedup
}

/// Converts a canonical Jyutping syllable (e.g. `"hoeng1"`, `"ngo5"`, `"hai6"`, `"m4"`, `"jyut6"`)
/// into plain ASCII Cantonese Yale with `-h` for low tones 4–6 and optional trailing tone digit
/// (e.g. `"heung1"`, `"ngoh5"`, `"haih6"`, `"mh4"`, `"yuht6"`).
pub fn jyutping_to_yale_ascii(jp_toned: &str) -> String {
    let Some((base, tone_opt)) = split_jyutping_syllable(jp_toned) else {
        return jp_toned.to_string();
    };
    let low_h = tone_opt.map(|t| (4..=6).contains(&t)).unwrap_or(false);
    let tone_suffix = tone_opt.map(|t| (b'0' + t) as char);

    let yale_stem = jyutping_base_to_yale_stem(&base, low_h);
    let mut out = yale_stem;
    if let Some(tc) = tone_suffix {
        out.push(tc);
    }
    out
}

fn jyutping_base_to_yale_stem(base: &str, low_h: bool) -> String {
    if base == "m" || base == "ng" {
        return if low_h {
            format!("{base}h")
        } else {
            base.to_string()
        };
    }
    let (init, fin) = split_jyutping_init_final(base);
    let y_init = match init {
        "z" => "j",
        "c" => "ch",
        "j" => {
            if matches!(fin, "yu" | "yun" | "yut") {
                ""
            } else {
                "y"
            }
        }
        other => other,
    };
    let y_fin = match fin {
        "aa" => "a",
        "oe" => "eu",
        "oeng" => "eung",
        "oek" => "euk",
        "oet" => "eut",
        "eoi" => "eui",
        "eon" => "eun",
        "eot" => "eut",
        other => other,
    };
    if !low_h {
        return format!("{y_init}{y_fin}");
    }
    for coda in ["ng", "m", "n", "p", "t", "k"] {
        if let Some(nuc) = y_fin.strip_suffix(coda) {
            return format!("{y_init}{nuc}h{coda}");
        }
    }
    format!("{y_init}{y_fin}h")
}

/// Applies Yale tone diacritic (macron for 1, acute for 2/5, grave for 4) to the first vowel
/// (or syllabic `m`/`n`) of a Yale stem.
fn apply_yale_diacritic(stem: &str, tone: u8) -> String {
    if !matches!(tone, 1 | 2 | 4 | 5) {
        return stem.to_string();
    }
    if stem == "m" || stem == "mh" {
        let comb = match tone {
            1 => '\u{0304}',
            2 | 5 => '\u{0301}',
            4 => '\u{0300}',
            _ => '\0',
        };
        let mut out = String::with_capacity(stem.len() + 2);
        out.push('m');
        out.push(comb);
        if stem.ends_with('h') {
            out.push('h');
        }
        return out;
    }
    if stem == "ng" || stem == "ngh" {
        let lead = match tone {
            1 => "n\u{0304}",
            2 | 5 => "ń",
            4 => "ǹ",
            _ => "n",
        };
        let mut out = String::with_capacity(stem.len() + 3);
        out.push_str(lead);
        out.push_str(&stem[1..]);
        return out;
    }

    let mut out = String::with_capacity(stem.len() + 2);
    let mut marked = false;
    for ch in stem.chars() {
        if !marked && matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u') {
            let rep = match (ch, tone) {
                ('a', 1) => 'ā',
                ('a', 2 | 5) => 'á',
                ('a', 4) => 'à',
                ('e', 1) => 'ē',
                ('e', 2 | 5) => 'é',
                ('e', 4) => 'è',
                ('i', 1) => 'ī',
                ('i', 2 | 5) => 'í',
                ('i', 4) => 'ì',
                ('o', 1) => 'ō',
                ('o', 2 | 5) => 'ó',
                ('o', 4) => 'ò',
                ('u', 1) => 'ū',
                ('u', 2 | 5) => 'ú',
                ('u', 4) => 'ù',
                _ => ch,
            };
            out.push(rep);
            marked = true;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Converts a canonical Jyutping syllable (e.g. `"hoeng1"`, `"ngo5"`, `"hai6"`, `"m4"`)
/// into textbook Cantonese Yale with tone diacritics + low-register `-h`
/// (e.g. `"hēung"`, `"ngóh"`, `"haih"`, `"m̀h"`).
pub fn jyutping_to_yale_diacritic(jp_toned: &str) -> String {
    let Some((base, tone_opt)) = split_jyutping_syllable(jp_toned) else {
        return jp_toned.to_string();
    };
    let tone = tone_opt.unwrap_or(3);
    let low_h = (4..=6).contains(&tone);
    let stem = jyutping_base_to_yale_stem(&base, low_h);
    apply_yale_diacritic(&stem, tone)
}

/// Looks up space-joined canonical toned Jyutping readings for a single Chinese character from `@CR:<char>`.
pub fn lookup_cantonese_readings<'a>(lexicon: &'a LexiconStore, single_char: &str) -> Vec<&'a str> {
    let key = format!("{CANTONESE_REV_PREFIX}{single_char}");
    let hits = lexicon.find_unigrams(&key);
    let mut out = Vec::new();
    for hit in hits {
        for tok in hit.value.split_whitespace() {
            if !tok.is_empty() && !out.contains(&tok) {
                out.push(tok);
            }
        }
    }
    out
}

/// Formats reverse-lookup readings for `ReverseLookup-Cantonese-Yale` (`"hēung (heung1), ..."`).
pub fn format_reverse_lookup_yale(readings: &[&str]) -> String {
    let mut parts = Vec::new();
    for &r in readings.iter().take(4) {
        let dia = jyutping_to_yale_diacritic(r);
        let asc = jyutping_to_yale_ascii(r);
        let item = format!("{dia} ({asc})");
        if !parts.contains(&item) {
            parts.push(item);
        }
    }
    parts.join(", ")
}

/// Formats reverse-lookup readings for `ReverseLookup-Cantonese-Jyutping` (`"hoeng1, ..."`).
pub fn format_reverse_lookup_jyutping(readings: &[&str]) -> String {
    readings
        .iter()
        .take(5)
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

/// Converts a canonical Jyutping syllable (e.g. `"hoeng1"`, `"zan1"`, `"hai6"`, `"jyut6"`)
/// into the requested `CantoneseScheme` spelling, optionally including the trailing tone digit.
pub fn jyutping_toned_to_scheme(
    scheme: CantoneseScheme,
    jp_toned: &str,
    include_tone: bool,
) -> String {
    let Some((base, tone_opt)) = split_jyutping_syllable(jp_toned) else {
        return jp_toned.to_string();
    };
    let stem = match scheme {
        CantoneseScheme::Jyutping => base.clone(),
        CantoneseScheme::Yale => {
            let low_h = include_tone && tone_opt.map(|t| (4..=6).contains(&t)).unwrap_or(false);
            jyutping_base_to_yale_stem(&base, low_h)
        }
        CantoneseScheme::SidneyLau => {
            if base == "m" || base == "ng" {
                base.clone()
            } else {
                let (init, fin) = split_jyutping_init_final(&base);
                let l_init = match init {
                    "z" => "j",
                    "c" => "ch",
                    "j" => "y",
                    other => other,
                };
                let l_fin = match fin {
                    "aa" => "a",
                    "o" => "oh",
                    "u" => "oo",
                    "ui" => "ooi",
                    "un" => "oon",
                    "ut" => "oot",
                    "oe" => "eu",
                    "oeng" => "eung",
                    "oek" => "euk",
                    "oet" => "eut",
                    "eoi" => "ui",
                    "eon" => "un",
                    "eot" => "ut",
                    "yu" => "ue",
                    "yun" => "uen",
                    "yut" => "uet",
                    other => other,
                };
                format!("{l_init}{l_fin}")
            }
        }
        CantoneseScheme::EduHK => {
            if base == "m" || base == "ng" {
                base.clone()
            } else {
                let (init, fin) = split_jyutping_init_final(&base);
                let e_init = match init {
                    "z" => "dz",
                    "c" => "ts",
                    other => other,
                };
                let e_fin = match fin {
                    "yu" => "y",
                    "yun" => "yn",
                    "yut" => "yt",
                    "eoi" => "oey",
                    "eon" => "oen",
                    "eot" => "oet",
                    other => other,
                };
                format!("{e_init}{e_fin}")
            }
        }
    };
    if include_tone {
        if let Some(t) = tone_opt {
            return format!("{stem}{t}");
        }
    }
    stem
}

/// Formats reverse-lookup readings in a specific `CantoneseScheme`.
pub fn format_reverse_lookup_for_scheme(scheme: CantoneseScheme, readings: &[&str]) -> String {
    match scheme {
        CantoneseScheme::Yale => format_reverse_lookup_yale(readings),
        CantoneseScheme::Jyutping => format_reverse_lookup_jyutping(readings),
        CantoneseScheme::SidneyLau | CantoneseScheme::EduHK => {
            let mut parts = Vec::new();
            for &r in readings.iter().take(5) {
                let s = jyutping_toned_to_scheme(scheme, r, true);
                if !parts.contains(&s) {
                    parts.push(s);
                }
            }
            parts.join(", ")
        }
    }
}

/// Returns `true` iff `q` belongs to any Cantonese lexicon namespace (`@C:`, `@CT:`, `@CA:`, `@CR:`, `@CP:`).
pub fn is_cantonese_qstring(q: &str) -> bool {
    q.starts_with(CANTONESE_KEY_PREFIX)
        || q.starts_with(CANTONESE_TONED_PREFIX)
        || q.starts_with(CANTONESE_ABBREV_PREFIX)
        || q.starts_with(CANTONESE_REV_PREFIX)
        || q.starts_with(CANTONESE_PHRASE_TONES_PREFIX)
}

/// Formats an internal Cantonese user/exclusion `qstring` for PhraseBridge UI / MJSR export:
/// - `"@C:m-goi-saai"` -> `"粵:m,goi,saai"`
/// - `"@CA:mgs"` -> `"粵簡:mgs"`
/// - `"@CT:jat6"` -> `"粵調:jat6"`
pub fn cantonese_qstring_to_user_reading(q: &str) -> Option<String> {
    if let Some(rest) = q.strip_prefix(CANTONESE_KEY_PREFIX) {
        if rest.is_empty() {
            return None;
        }
        return Some(format!("粵:{}", rest.replace('-', ",")));
    }
    if let Some(rest) = q.strip_prefix(CANTONESE_ABBREV_PREFIX) {
        if rest.is_empty() {
            return None;
        }
        return Some(format!("粵簡:{rest}"));
    }
    if let Some(rest) = q.strip_prefix(CANTONESE_TONED_PREFIX) {
        if rest.is_empty() {
            return None;
        }
        return Some(format!("粵調:{rest}"));
    }
    None
}

/// Parses a user-entered Cantonese reading (e.g., `"粵:m,goi,saai"`, `"粵簡:mgs"`, `"粵調:jat6"`,
/// `"heung,gong"`, `"ngoh haih"`, `"yale:leuhng,go"`, `"hoeng1-gong2"`) into its canonical
/// `"@C:..."`, `"@CA:..."`, or `"@CT:..."` key.
pub fn parse_user_cantonese_qstring(
    reading: &str,
    expected_syllables: usize,
    enforce_count: bool,
) -> Option<String> {
    let trimmed = reading.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed
        .strip_prefix("粵簡:")
        .or_else(|| trimmed.strip_prefix("粵簡："))
    {
        let code = rest.trim().to_ascii_lowercase();
        if (2..=4).contains(&code.len())
            && code.bytes().all(|b| b.is_ascii_lowercase())
            && (!enforce_count || code.len() == expected_syllables)
        {
            return Some(format!("{CANTONESE_ABBREV_PREFIX}{code}"));
        }
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("粵調:")
        .or_else(|| trimmed.strip_prefix("粵調："))
    {
        if enforce_count && expected_syllables != 1 {
            return None;
        }
        let (base, tone) = split_jyutping_syllable(rest)?;
        let t = tone?;
        return Some(format!("{CANTONESE_TONED_PREFIX}{base}{t}"));
    }

    let (forced_scheme, body) = if let Some(rest) = trimmed
        .strip_prefix("粵:")
        .or_else(|| trimmed.strip_prefix("粵："))
    {
        (None, rest.trim())
    } else if let Some((pfx, rest)) = trimmed.split_once(':') {
        let lp = pfx.trim().to_ascii_lowercase();
        match lp.as_str() {
            "ca" | "yue-abbrev" => {
                let code = rest.trim().to_ascii_lowercase();
                if (2..=4).contains(&code.len())
                    && code.bytes().all(|b| b.is_ascii_lowercase())
                    && (!enforce_count || code.len() == expected_syllables)
                {
                    return Some(format!("{CANTONESE_ABBREV_PREFIX}{code}"));
                }
                return None;
            }
            "yale" => (Some(CantoneseScheme::Yale), rest.trim()),
            "jp" | "jyutping" => (Some(CantoneseScheme::Jyutping), rest.trim()),
            "lau" | "sidneylau" => (Some(CantoneseScheme::SidneyLau), rest.trim()),
            "eduhk" | "ile" => (Some(CantoneseScheme::EduHK), rest.trim()),
            "yue" | "c" | "cantonese" => (None, rest.trim()),
            _ => return None,
        }
    } else {
        // Must contain ASCII letters to be parsed as Cantonese romanization (never hijack Bopomofo).
        if !trimmed.bytes().any(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        (None, trimmed)
    };

    if body.is_empty() {
        return None;
    }
    let raw_tokens: Vec<&str> = body
        .split(|c: char| c == ',' || c == '-' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if raw_tokens.is_empty() {
        return None;
    }
    if enforce_count && raw_tokens.len() != expected_syllables {
        return None;
    }

    let mut bases = Vec::with_capacity(raw_tokens.len());
    for tok in raw_tokens {
        let parsed = if let Some(sc) = forced_scheme {
            parse_cantonese_syllable(sc, tok)
        } else {
            // Try Jyutping first (preserves lossless round-trip of exported `"粵:..."` strings),
            // then Yale, then Sidney Lau, then EduHK.
            let mut p = parse_cantonese_syllable(CantoneseScheme::Jyutping, tok);
            if p.is_empty() {
                p = parse_cantonese_syllable(CantoneseScheme::Yale, tok);
            }
            if p.is_empty() {
                p = parse_cantonese_syllable(CantoneseScheme::SidneyLau, tok);
            }
            if p.is_empty() {
                p = parse_cantonese_syllable(CantoneseScheme::EduHK, tok);
            }
            p
        };
        let first = parsed.into_iter().next()?;
        bases.push(first.jyutping_base);
    }

    if bases.is_empty() {
        None
    } else {
        Some(format!("{CANTONESE_KEY_PREFIX}{}", bases.join("-")))
    }
}

/// Checks whether a single Chinese character `ch` has a Cantonese reading matching `(base, tone_filter)`.
fn char_matches_cantonese_tone(
    lexicon: &LexiconStore,
    ch: char,
    expected_base: &str,
    filter: ToneFilter,
) -> bool {
    if filter == ToneFilter::Any {
        return true;
    }
    let mut buf = [0u8; 4];
    let ch_str = ch.encode_utf8(&mut buf);
    let readings = lookup_cantonese_readings(lexicon, ch_str);
    if readings.is_empty() {
        // Unknown character (e.g., user-defined rare CJK) — don't falsely drop user phrases.
        return true;
    }
    for r in readings {
        if let Some((r_base, Some(r_tone))) = split_jyutping_syllable(r) {
            if r_base == expected_base && filter.matches_tone(r_tone) {
                return true;
            }
        }
    }
    false
}

/// Checks whether all characters of `phrase` satisfy non-`Any` tone filters in `specs`.
/// When `use_phrase_tone_table` is true and `specs.len() >= 2`, consults the exact-equivalence
/// `@CP:<bases>` phrase-tone delta table first so compound changed-tone (`pinjam`, e.g. `阿爸` `aa3 baa4`)
/// and polyphonic-character phrases match their dictionary tone sequences exactly.
fn phrase_matches_tone_filters(
    lexicon: &LexiconStore,
    phrase: &str,
    specs: &[(&str, ToneFilter)],
    use_phrase_tone_table: bool,
) -> bool {
    if specs.iter().all(|(_, f)| *f == ToneFilter::Any) {
        return true;
    }
    let chars: Vec<char> = phrase.chars().collect();
    if chars.len() != specs.len() {
        return false;
    }
    if use_phrase_tone_table && specs.len() >= 2 {
        let mut cp_key = String::from(CANTONESE_PHRASE_TONES_PREFIX);
        for (i, &(base, _)) in specs.iter().enumerate() {
            if i > 0 {
                cp_key.push('-');
            }
            cp_key.push_str(base);
        }
        for hit in lexicon.find_unigrams(&cp_key) {
            for tok in hit.value.split(' ') {
                if let Some(tones_part) = tok.strip_prefix(phrase).and_then(|r| r.strip_prefix(':')) {
                    return tones_part.split('/').any(|ts| {
                        let tb = ts.as_bytes();
                        tb.len() == specs.len()
                            && tb.iter().zip(specs.iter()).all(|(&b, &(_, filter))| {
                                (b'1'..=b'6').contains(&b) && filter.matches_tone(b - b'0')
                            })
                    });
                }
            }
        }
    }
    for (i, &ch) in chars.iter().enumerate() {
        let (base, filter) = specs[i];
        if filter != ToneFilter::Any && !char_matches_cantonese_tone(lexicon, ch, base, filter) {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Continuous Multi-Syllable Cantonese Composer (Character-Offset DAG + Viterbi)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum CantoneseEntry {
    Phonetic(String),
    Literal {
        qstring: String,
        text: String,
        raw_text: String,
        is_punctuation: bool,
    },
}

#[derive(Debug, Clone)]
struct CantonesePin {
    entry_idx: usize,
    raw_start: usize,
    raw_end: usize,
    text: String,
}

#[derive(Debug, Clone)]
pub struct DecodedCantoneseSegment {
    pub entry_idx: usize,
    pub raw_start: usize,
    pub raw_end: usize,
    pub start_slot: usize,
    pub end_slot: usize,
    pub qstring: String,
    pub text: String,
    pub backoff: f32,
    pub is_incomplete: bool,
    pub is_literal: bool,
    pub is_punctuation: bool,
    /// Per-slot canonical Jyutping bases (parallel to `start_slot..end_slot` when known).
    pub slot_bases: Vec<String>,
    /// Per-slot raw byte spans `(raw_start, raw_end)` within `entries[entry_idx]`.
    pub slot_raw_spans: Vec<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct CantoneseCandidateChoice {
    pub text: String,
    pub entry_idx: usize,
    pub raw_start: usize,
    pub raw_end: usize,
    pub start_slot: usize,
    pub span_len: usize,
    pub qstring: String,
    /// Optional exact source storage key (e.g. `"@CT:jat6"`) when distinct from base decoding `qstring`.
    pub delete_qstring: Option<String>,
    pub is_punctuation: bool,
    pub score: f32,
}

#[derive(Debug, Clone)]
struct SylEdge {
    start: usize,
    end: usize,
    base: String,
    tone: ToneFilter,
    fuzzy_penalty: f32,
}

#[derive(Debug, Clone)]
pub struct SmartCantoneseComposer {
    pub scheme: CantoneseScheme,
    pub fuzzy_lazy_sounds: bool,
    pub enable_initial_abbreviations: bool,
    pub max_buffer_len: usize,
    pub cursor_at_end_of_target_block: bool,
    pub use_dynamic_frequency: bool,
    pub allow_numeric_tone_input: bool,
    entries: Vec<CantoneseEntry>,
    pins: Vec<CantonesePin>,
    /// Forced breaks stored as `(entry_idx, raw_byte_offset)` inside `Phonetic` entries.
    forced_breaks: HashSet<(usize, usize)>,
    segments: Vec<DecodedCantoneseSegment>,
    total_slots: usize,
    cursor: usize,
    mark_anchor: Option<usize>,
}

impl Default for SmartCantoneseComposer {
    fn default() -> Self {
        Self::new(CantoneseScheme::Yale, true, true, 15, false)
    }
}

impl SmartCantoneseComposer {
    pub fn new(
        scheme: CantoneseScheme,
        fuzzy_lazy_sounds: bool,
        enable_initial_abbreviations: bool,
        max_buffer_len: usize,
        cursor_at_end_of_target_block: bool,
    ) -> Self {
        Self {
            scheme,
            fuzzy_lazy_sounds,
            enable_initial_abbreviations,
            max_buffer_len: max_buffer_len.clamp(4, 40),
            cursor_at_end_of_target_block,
            use_dynamic_frequency: true,
            allow_numeric_tone_input: false,
            entries: Vec::new(),
            pins: Vec::new(),
            forced_breaks: HashSet::new(),
            segments: Vec::new(),
            total_slots: 0,
            cursor: 0,
            mark_anchor: None,
        }
    }

    pub fn set_config(
        &mut self,
        scheme: CantoneseScheme,
        fuzzy_lazy_sounds: bool,
        enable_initial_abbreviations: bool,
        max_buffer_len: usize,
        cursor_at_end_of_target_block: bool,
    ) {
        self.scheme = scheme;
        self.fuzzy_lazy_sounds = fuzzy_lazy_sounds;
        self.enable_initial_abbreviations = enable_initial_abbreviations;
        self.max_buffer_len = max_buffer_len.clamp(4, 40);
        self.cursor_at_end_of_target_block = cursor_at_end_of_target_block;
    }

    pub fn set_frequency_and_tone_options(
        &mut self,
        use_dynamic_frequency: bool,
        allow_numeric_tone_input: bool,
    ) {
        self.use_dynamic_frequency = use_dynamic_frequency;
        self.allow_numeric_tone_input = allow_numeric_tone_input;
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.pins.clear();
        self.forced_breaks.clear();
        self.segments.clear();
        self.total_slots = 0;
        self.cursor = 0;
        self.mark_anchor = None;
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.total_slots
    }

    pub fn cursor_slot(&self) -> usize {
        self.cursor
    }

    pub fn is_marking(&self) -> bool {
        self.mark_anchor.is_some()
    }

    pub fn cancel_mark(&mut self) {
        self.mark_anchor = None;
    }

    pub fn segments(&self) -> &[DecodedCantoneseSegment] {
        &self.segments
    }

    pub fn has_incomplete_tail(&self) -> bool {
        self.segments.iter().any(|s| s.is_incomplete)
    }

    pub fn full_text(&self) -> String {
        let mut out = String::new();
        for seg in &self.segments {
            out.push_str(&seg.text);
        }
        out
    }

    /// Returns the raw ASCII text typed across all composing entries (for `Shift + Enter` raw commit).
    pub fn raw_ascii_text(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            match entry {
                CantoneseEntry::Phonetic(run) => out.push_str(run),
                CantoneseEntry::Literal { raw_text, .. } => out.push_str(raw_text),
            }
        }
        out
    }

    /// Returns `true` when the user moved the cursor left inside the composing buffer (`cursor < total_slots`).
    pub fn is_cursor_before_end(&self) -> bool {
        self.total_slots > 0 && self.cursor < self.total_slots
    }

    /// Returns `true` if `seg` is a literal or completely covered by an explicit candidate pin.
    fn is_segment_pinned(&self, seg: &DecodedCantoneseSegment) -> bool {
        if seg.is_literal {
            return true;
        }
        self.pins.iter().any(|p| {
            p.entry_idx == seg.entry_idx && p.raw_start <= seg.raw_start && p.raw_end >= seg.raw_end
        })
    }

    /// Returns the first slot index of the active trailing phonetic clause (after the last literal
    /// segment if phonetic segments follow it; otherwise `0`).
    fn active_clause_start_slot(&self) -> usize {
        if let Some(last_lit) = self.segments.iter().rev().find(|s| s.is_literal) {
            if self
                .segments
                .iter()
                .any(|s| !s.is_literal && s.start_slot >= last_lit.end_slot)
            {
                return last_lit.end_slot;
            }
        }
        0
    }

    /// Returns the first unpinned phonetic slot in the active clause for progressive left-to-right selection.
    pub fn first_unpinned_slot(&self) -> Option<usize> {
        let clause_start = self.active_clause_start_slot();
        self.segments
            .iter()
            .find(|s| s.start_slot >= clause_start && !s.is_literal && !self.is_segment_pinned(s))
            .map(|s| s.start_slot)
    }

    /// Returns the last unpinned phonetic slot in the active clause for end-of-block selection mode.
    pub fn last_unpinned_slot(&self) -> Option<usize> {
        let clause_start = self.active_clause_start_slot();
        self.segments
            .iter()
            .rev()
            .find(|s| s.start_slot >= clause_start && !s.is_literal && !self.is_segment_pinned(s))
            .map(|s| s.end_slot.saturating_sub(1))
    }

    /// Returns `true` when every non-apostrophe byte in phonetic entries belonging to the active
    /// clause (`start_slot >= active_clause_start_slot()`) is covered by a pin.
    pub fn is_active_clause_all_pinned(&self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        let clause_start = self.active_clause_start_slot();
        let mut active_entry_indices: Vec<usize> = self
            .segments
            .iter()
            .filter(|s| s.start_slot >= clause_start && !s.is_literal)
            .map(|s| s.entry_idx)
            .collect();
        active_entry_indices.sort_unstable();
        active_entry_indices.dedup();
        if active_entry_indices.is_empty() {
            return false;
        }
        for eidx in active_entry_indices {
            if let Some(CantoneseEntry::Phonetic(run)) = self.entries.get(eidx) {
                for (b, &ch) in run.as_bytes().iter().enumerate() {
                    if ch == b'\'' {
                        continue;
                    }
                    let covered = self
                        .pins
                        .iter()
                        .any(|p| p.entry_idx == eidx && p.raw_start <= b && b < p.raw_end);
                    if !covered {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Returns `true` when every non-apostrophe byte across all phonetic entries is covered by a pin.
    pub fn is_all_phonetic_pinned(&self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        for (eidx, entry) in self.entries.iter().enumerate() {
            if let CantoneseEntry::Phonetic(run) = entry {
                for (b, &ch) in run.as_bytes().iter().enumerate() {
                    if ch == b'\'' {
                        continue;
                    }
                    let covered = self
                        .pins
                        .iter()
                        .any(|p| p.entry_idx == eidx && p.raw_start <= b && b < p.raw_end);
                    if !covered {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn candidate_freq_stats(
        &self,
        user_cache: &UserLearningCache,
        qstring: &str,
        text: &str,
    ) -> (i64, i64) {
        if !self.use_dynamic_frequency || qstring.is_empty() {
            return (0, 0);
        }
        user_cache
            .candidate_freqs
            .get(qstring)
            .and_then(|m| m.get(text))
            .copied()
            .unwrap_or((0, 0))
    }

    fn top_user_freq_candidate<'a>(
        &self,
        user_cache: &'a UserLearningCache,
        qstring: &str,
    ) -> Option<&'a str> {
        if !self.use_dynamic_frequency || qstring.is_empty() {
            return None;
        }
        user_cache.candidate_freqs.get(qstring).and_then(|m| {
            m.iter()
                .max_by(|(ca, &(cnt_a, seq_a)), (cb, &(cnt_b, seq_b))| {
                    cnt_a
                        .cmp(&cnt_b)
                        .then_with(|| seq_a.cmp(&seq_b))
                        .then_with(|| cb.cmp(ca))
                })
                .map(|(k, _)| k.as_str())
        })
    }

    /// Returns whether the immediately preceding keystroke is a lowercase letter
    /// (used to decide if `1..=6` / `7..=9` acts as a tone digit when `allow_numeric_tone_input` is enabled).
    pub fn can_accept_tone_digit(&self, digit: char) -> bool {
        if !self.allow_numeric_tone_input {
            return false;
        }
        let valid_digit = match self.scheme {
            CantoneseScheme::SidneyLau | CantoneseScheme::EduHK => ('1'..='9').contains(&digit),
            CantoneseScheme::Yale | CantoneseScheme::Jyutping => ('1'..='6').contains(&digit),
        };
        if !valid_digit || self.entries.is_empty() {
            return false;
        }
        if self.cursor == self.total_slots {
            if let Some(CantoneseEntry::Phonetic(run)) = self.entries.last() {
                return run
                    .bytes()
                    .last()
                    .map(|b| b.is_ascii_lowercase())
                    .unwrap_or(false);
            }
            return false;
        }
        if let Some((eidx, byte_pos)) = self.cursor_phonetic_insert_point() {
            if let Some(CantoneseEntry::Phonetic(run)) = self.entries.get(eidx) {
                if byte_pos > 0 && byte_pos <= run.len() {
                    return run.as_bytes()[byte_pos - 1].is_ascii_lowercase();
                }
            }
        }
        false
    }

    /// Inserts an ASCII phonetic character (`a..=z`, `'`, or tone digit) at the current cursor.
    /// Returns any leftmost text auto-committed due to buffer overflow.
    pub fn insert_key_char(
        &mut self,
        ch: char,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> String {
        self.mark_anchor = None;
        let lc = ch.to_ascii_lowercase();

        if self.cursor >= self.total_slots {
            match self.entries.last_mut() {
                Some(CantoneseEntry::Phonetic(run)) => {
                    run.push(lc);
                }
                _ => {
                    self.entries.push(CantoneseEntry::Phonetic(lc.to_string()));
                }
            }
            self.redecode(lexicon, user_cache);
            self.cursor = self.total_slots;
        } else if let Some((eidx, byte_pos)) = self.cursor_phonetic_insert_point() {
            if let Some(CantoneseEntry::Phonetic(run)) = self.entries.get_mut(eidx) {
                let bp = byte_pos.min(run.len());
                run.insert(bp, lc);
                self.shift_pins_and_breaks_in_entry_insert(eidx, bp, 1);
                let target_byte = bp + 1;
                self.redecode(lexicon, user_cache);
                self.cursor = self.slot_at_entry_byte(eidx, target_byte);
            }
        } else {
            // Insert a new Phonetic entry before the entry containing `cursor`.
            let insert_eidx = self.entry_index_at_slot(self.cursor).unwrap_or(self.entries.len());
            self.entries
                .insert(insert_eidx, CantoneseEntry::Phonetic(lc.to_string()));
            self.shift_entry_indices_insert(insert_eidx);
            self.redecode(lexicon, user_cache);
            self.cursor = self.slot_at_entry_byte(insert_eidx, 1);
        }

        self.enforce_overflow(lexicon, user_cache)
    }

    /// Inserts a punctuation or ASCII literal passthrough slot at the current cursor.
    pub fn insert_literal_slot(
        &mut self,
        qstring: String,
        text: String,
        raw_text: String,
        is_punctuation: bool,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> String {
        self.mark_anchor = None;
        if self.cursor >= self.total_slots {
            self.entries.push(CantoneseEntry::Literal {
                qstring,
                text,
                raw_text,
                is_punctuation,
            });
            self.redecode(lexicon, user_cache);
            self.cursor = self.total_slots;
        } else {
            let insert_eidx = self.split_entry_at_cursor_for_literal();
            self.entries.insert(
                insert_eidx,
                CantoneseEntry::Literal {
                    qstring,
                    text,
                    raw_text,
                    is_punctuation,
                },
            );
            self.shift_entry_indices_insert(insert_eidx);
            let old_cursor = self.cursor;
            self.redecode(lexicon, user_cache);
            self.cursor = (old_cursor + 1).min(self.total_slots);
        }
        self.enforce_overflow(lexicon, user_cache)
    }

    pub fn can_backspace(&self) -> bool {
        if self.cursor == 0 || self.entries.is_empty() {
            return false;
        }
        if self.cursor >= self.total_slots {
            return match self.entries.last() {
                Some(CantoneseEntry::Phonetic(run)) => !run.is_empty(),
                Some(CantoneseEntry::Literal { .. }) => true,
                None => false,
            };
        }
        self.locate_slot(self.cursor - 1).is_some()
    }

    pub fn can_delete_forward(&self) -> bool {
        if self.cursor >= self.total_slots || self.entries.is_empty() {
            return false;
        }
        self.locate_slot(self.cursor).is_some()
    }

    pub fn backspace(&mut self, lexicon: &LexiconStore, user_cache: &UserLearningCache) -> bool {
        self.mark_anchor = None;
        if self.cursor == 0 || self.entries.is_empty() {
            return false;
        }
        if self.cursor >= self.total_slots {
            let last_idx = self.entries.len() - 1;
            match &mut self.entries[last_idx] {
                CantoneseEntry::Phonetic(run) => {
                    if run.pop().is_some() {
                        let new_len = run.len();
                        self.pins.retain(|p| !(p.entry_idx == last_idx && p.raw_end > new_len));
                        self.forced_breaks
                            .retain(|&(ei, b)| !(ei == last_idx && b >= new_len));
                        if run.is_empty() {
                            self.entries.pop();
                            self.shift_entry_indices_remove(last_idx);
                        }
                        self.redecode(lexicon, user_cache);
                        self.cursor = self.total_slots;
                        return true;
                    }
                }
                CantoneseEntry::Literal { .. } => {
                    self.entries.pop();
                    self.shift_entry_indices_remove(last_idx);
                    self.redecode(lexicon, user_cache);
                    self.cursor = self.total_slots;
                    return true;
                }
            }
            return false;
        }

        // Mid-buffer backspace deletes the slot immediately before `cursor`.
        let target_slot = self.cursor - 1;
        self.delete_slot_at(target_slot, lexicon, user_cache)
    }

    pub fn delete_forward(
        &mut self,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> bool {
        self.mark_anchor = None;
        if self.cursor >= self.total_slots || self.entries.is_empty() {
            return false;
        }
        self.delete_slot_at(self.cursor, lexicon, user_cache)
    }

    fn delete_slot_at(
        &mut self,
        slot_idx: usize,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> bool {
        let Some((eidx, rs, re, is_lit)) = self.locate_slot(slot_idx) else {
            return false;
        };
        if is_lit {
            self.entries.remove(eidx);
            self.shift_entry_indices_remove(eidx);
            self.redecode(lexicon, user_cache);
            self.cursor = slot_idx.min(self.total_slots);
            return true;
        }
        let mut empty_after = false;
        let mut deleted_range: Option<(usize, usize)> = None;
        if let Some(CantoneseEntry::Phonetic(run)) = self.entries.get_mut(eidx) {
            let s = rs.min(run.len());
            let e = re.min(run.len());
            if e > s {
                run.replace_range(s..e, "");
                deleted_range = Some((s, e));
            }
            empty_after = run.is_empty();
        }
        if let Some((s, e)) = deleted_range {
            self.shift_pins_and_breaks_in_entry_delete(eidx, s, e);
        }
        if empty_after {
            self.entries.remove(eidx);
            self.shift_entry_indices_remove(eidx);
            self.redecode(lexicon, user_cache);
            self.cursor = slot_idx.min(self.total_slots);
        } else {
            self.redecode(lexicon, user_cache);
            self.cursor = self.slot_at_entry_byte(eidx, rs).min(self.total_slots);
        }
        true
    }

    pub fn move_left(&mut self, shift: bool) -> bool {
        if shift {
            let anchor = *self.mark_anchor.get_or_insert(self.cursor);
            if self.cursor > 0 {
                let next = self.cursor - 1;
                if anchor.abs_diff(next) <= MAX_PHRASE_LEN {
                    self.cursor = next;
                }
            }
            if self.mark_anchor == Some(self.cursor) {
                self.mark_anchor = None;
            }
            return true;
        }
        self.mark_anchor = None;
        if self.cursor > 0 {
            self.cursor -= 1;
            true
        } else {
            false
        }
    }

    pub fn move_right(&mut self, shift: bool) -> bool {
        if shift {
            let anchor = *self.mark_anchor.get_or_insert(self.cursor);
            if self.cursor < self.total_slots {
                let next = self.cursor + 1;
                if anchor.abs_diff(next) <= MAX_PHRASE_LEN {
                    self.cursor = next;
                }
            }
            if self.mark_anchor == Some(self.cursor) {
                self.mark_anchor = None;
            }
            return true;
        }
        self.mark_anchor = None;
        if self.cursor < self.total_slots {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    pub fn move_home(&mut self) -> bool {
        self.mark_anchor = None;
        self.cursor = 0;
        true
    }

    pub fn move_end(&mut self) -> bool {
        self.mark_anchor = None;
        self.cursor = self.total_slots;
        true
    }

    /// Toggles a `Tab 斷詞` forced boundary at the cursor (or splits the rightmost multi-slot segment).
    pub fn toggle_forced_break_at_cursor(
        &mut self,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> Option<bool> {
        self.mark_anchor = None;
        if self.total_slots < 2 {
            return None;
        }
        if self.cursor > 0 && self.cursor < self.total_slots {
            if let Some((eidx, byte_pos)) = self.cursor_phonetic_insert_point() {
                let run_len = match self.entries.get(eidx) {
                    Some(CantoneseEntry::Phonetic(r)) => r.len(),
                    _ => 0,
                };
                if byte_pos > 0 && byte_pos < run_len {
                    let key = (eidx, byte_pos);
                    if self.forced_breaks.remove(&key) {
                        self.redecode(lexicon, user_cache);
                        return Some(false);
                    }
                    self.forced_breaks.insert(key);
                    self.pins.retain(|p| {
                        !(p.entry_idx == eidx && p.raw_start < byte_pos && byte_pos < p.raw_end)
                    });
                    self.redecode(lexicon, user_cache);
                    return Some(true);
                }
            }
        }
        if self.cursor == self.total_slots {
            // Split rightmost multi-syllable decoded phonetic segment after its first syllable.
            if let Some(seg) = self
                .segments
                .iter()
                .rev()
                .find(|s| !s.is_literal && !s.is_incomplete && s.slot_raw_spans.len() >= 2)
                .cloned()
            {
                let b = seg.slot_raw_spans[0].1;
                if b > seg.raw_start && b < seg.raw_end {
                    let key = (seg.entry_idx, b);
                    self.forced_breaks.insert(key);
                    self.pins.retain(|p| {
                        !(p.entry_idx == seg.entry_idx && p.raw_start < b && b < p.raw_end)
                    });
                    self.redecode(lexicon, user_cache);
                    return Some(true);
                }
            }
            if let Some(&max_key) = self.forced_breaks.iter().max() {
                self.forced_breaks.remove(&max_key);
                self.redecode(lexicon, user_cache);
                return Some(false);
            }
        }
        None
    }

    pub fn unpin_matching(&mut self, entry_idx: usize, raw_start: usize, raw_end: usize, text: &str) {
        self.pins.retain(|p| {
            !(p.entry_idx == entry_idx
                && p.raw_start == raw_start
                && p.raw_end == raw_end
                && p.text == text)
        });
    }

    pub fn marked_preview_text(&self) -> Option<(usize, String)> {
        let anchor = self.mark_anchor?;
        let lo = anchor.min(self.cursor);
        let hi = anchor.max(self.cursor);
        let span = hi.saturating_sub(lo);
        if span == 0 || hi > self.total_slots {
            return None;
        }
        Some((span, self.slice_text_for_slots(lo, hi)))
    }

    /// Returns `("@C:<b1>-<b2>-...", phrase)` for the active Shift+Arrow marked range (2..=6 slots).
    pub fn marked_phrase_and_qstring(&self, lexicon: &LexiconStore) -> Option<(String, String)> {
        let anchor = self.mark_anchor?;
        let lo = anchor.min(self.cursor);
        let hi = anchor.max(self.cursor);
        let span = hi.saturating_sub(lo);
        if !(2..=MAX_PHRASE_LEN).contains(&span) || hi > self.total_slots {
            return None;
        }
        self.extract_phrase_and_qstring(lo, hi, lexicon)
    }

    /// Extracts `("@C:<b1>-<b2>-...", phrase)` for the `span` (2..=6) Cantonese syllables
    /// immediately preceding `cursor` (`Ctrl+2..6`) without mutating pins until persistence succeeds.
    pub fn quick_phrase_before_cursor(
        &self,
        span: usize,
        lexicon: &LexiconStore,
    ) -> Option<(String, String)> {
        if !(2..=MAX_PHRASE_LEN).contains(&span) || self.total_slots < span || self.cursor < span {
            return None;
        }
        let end = self.cursor.min(self.total_slots);
        if end < span {
            return None;
        }
        let start = end - span;
        self.extract_phrase_and_qstring(start, end, lexicon)
    }

    /// Pins the `span` Cantonese syllables immediately preceding `cursor` after quick-save succeeds.
    pub fn pin_quick_phrase_before_cursor(&mut self, span: usize, phrase: &str) {
        if !(2..=MAX_PHRASE_LEN).contains(&span) || self.total_slots < span || self.cursor < span {
            return;
        }
        let end = self.cursor.min(self.total_slots);
        if end < span {
            return;
        }
        let start = end - span;
        self.mark_anchor = None;
        if let (Some((e0, rs0, _, false)), Some((e1, _, re1, false))) =
            (self.locate_slot(start), self.locate_slot(end - 1))
        {
            if e0 == e1 && re1 > rs0 {
                self.pins
                    .retain(|p| p.entry_idx != e0 || p.raw_end <= rs0 || p.raw_start >= re1);
                self.pins.push(CantonesePin {
                    entry_idx: e0,
                    raw_start: rs0,
                    raw_end: re1,
                    text: phrase.to_string(),
                });
                self.forced_breaks
                    .retain(|&(ei, b)| !(ei == e0 && b > rs0 && b < re1));
            }
        }
    }

    fn extract_phrase_and_qstring(
        &self,
        lo: usize,
        hi: usize,
        lexicon: &LexiconStore,
    ) -> Option<(String, String)> {
        let span = hi.saturating_sub(lo);
        let mut bases = Vec::with_capacity(span);
        let mut phrase = String::new();
        for slot in lo..hi {
            let seg = self
                .segments
                .iter()
                .find(|s| slot >= s.start_slot && slot < s.end_slot)?;
            if seg.is_literal || seg.is_punctuation || seg.is_incomplete {
                return None;
            }
            let rel = slot - seg.start_slot;
            let ch = seg.text.chars().nth(rel)?;
            let base = seg
                .slot_bases
                .get(rel)
                .filter(|b| !b.is_empty())
                .cloned()
                .or_else(|| {
                    let mut buf = [0u8; 4];
                    let cs = ch.encode_utf8(&mut buf);
                    let rds = lookup_cantonese_readings(lexicon, cs);
                    rds.first()
                        .and_then(|r| split_jyutping_syllable(r))
                        .map(|(b, _)| b)
                })?;
            bases.push(base);
            phrase.push(ch);
        }
        if phrase.chars().count() == span && bases.len() == span {
            Some((format!("{CANTONESE_KEY_PREFIX}{}", bases.join("-")), phrase))
        } else {
            None
        }
    }

    fn slice_text_for_slots(&self, lo: usize, hi: usize) -> String {
        let mut chars: Vec<char> = Vec::new();
        for seg in &self.segments {
            if seg.end_slot <= lo || seg.start_slot >= hi {
                continue;
            }
            let seg_chars: Vec<char> = seg.text.chars().collect();
            let seg_slots = seg.end_slot - seg.start_slot;
            if seg_chars.len() == seg_slots {
                let s0 = lo.saturating_sub(seg.start_slot);
                let s1 = hi.min(seg.end_slot) - seg.start_slot;
                chars.extend_from_slice(&seg_chars[s0..s1]);
            } else if seg.start_slot >= lo && seg.end_slot <= hi {
                chars.extend_from_slice(&seg_chars);
            }
        }
        chars.into_iter().collect()
    }

    /// Re-runs character-offset DAG + Viterbi decoding across all entries.
    pub fn redecode(&mut self, lexicon: &LexiconStore, user_cache: &UserLearningCache) {
        self.segments.clear();
        let mut next_slot = 0usize;
        let mut prev_text = "!".to_string();
        let mut prev_backoff = 0.0f32;

        for (eidx, entry) in self.entries.iter().enumerate() {
            match entry {
                CantoneseEntry::Literal {
                    qstring,
                    text,
                    is_punctuation,
                    ..
                } => {
                    let seg = DecodedCantoneseSegment {
                        entry_idx: eidx,
                        raw_start: 0,
                        raw_end: 0,
                        start_slot: next_slot,
                        end_slot: next_slot + 1,
                        qstring: qstring.clone(),
                        text: text.clone(),
                        backoff: 0.0,
                        is_incomplete: false,
                        is_literal: true,
                        is_punctuation: *is_punctuation,
                        slot_bases: Vec::new(),
                        slot_raw_spans: vec![(0, 0)],
                    };
                    prev_text = text.clone();
                    prev_backoff = 0.0;
                    next_slot += 1;
                    self.segments.push(seg);
                }
                CantoneseEntry::Phonetic(run) => {
                    let decoded = self.decode_phonetic_run(
                        eidx,
                        run,
                        &prev_text,
                        prev_backoff,
                        lexicon,
                        user_cache,
                    );
                    for mut seg in decoded {
                        let span_slots = if seg.is_incomplete {
                            1
                        } else {
                            seg.text.chars().count().max(1)
                        };
                        seg.start_slot = next_slot;
                        seg.end_slot = next_slot + span_slots;
                        next_slot += span_slots;
                        if !seg.is_incomplete {
                            prev_text = seg.text.clone();
                            prev_backoff = seg.backoff;
                        }
                        self.segments.push(seg);
                    }
                }
            }
        }
        self.total_slots = next_slot;
        if self.cursor > self.total_slots {
            self.cursor = self.total_slots;
        }
    }

    fn build_syllable_dag(&self, eidx: usize, run: &str) -> Vec<Vec<SylEdge>> {
        let n = run.len();
        let bytes = run.as_bytes();
        let mut edges = vec![Vec::new(); n];
        for i in 0..n {
            if bytes[i] == b'\'' {
                continue;
            }
            let max_end = (i + MAX_SYLLABLE_BYTES).min(n);
            for j in (i + 1)..=max_end {
                if bytes[j - 1] == b'\'' {
                    break;
                }
                // Reject any single-syllable edge that strictly crosses a forced `Tab` break
                // (`i < b < j`), while keeping edges that start or end exactly at `b`.
                if j > i + 1 && self.forced_breaks.contains(&(eidx, j - 1)) {
                    break;
                }
                let slice = &run[i..j];
                let parsed = parse_cantonese_syllable(self.scheme, slice);
                for p in parsed {
                    let expanded =
                        expand_fuzzy_jyutping_bases(&p.jyutping_base, self.fuzzy_lazy_sounds);
                    for (fb, pen) in expanded {
                        if let Some(existing) = edges[i]
                            .iter_mut()
                            .find(|e: &&mut SylEdge| e.end == j && e.base == fb && e.tone == p.tone)
                        {
                            if pen > existing.fuzzy_penalty {
                                existing.fuzzy_penalty = pen;
                            }
                        } else {
                            edges[i].push(SylEdge {
                                start: i,
                                end: j,
                                base: fb,
                                tone: p.tone,
                                fuzzy_penalty: pen,
                            });
                        }
                    }
                }
            }
        }
        edges
    }

    fn decode_phonetic_run(
        &self,
        eidx: usize,
        run: &str,
        bos_prev_text: &str,
        bos_prev_backoff: f32,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> Vec<DecodedCantoneseSegment> {
        let n = run.len();
        if n == 0 {
            return Vec::new();
        }
        let bytes = run.as_bytes();
        let syl_edges = self.build_syllable_dag(eidx, run);

        #[derive(Clone)]
        struct DagNode {
            start: usize,
            end: usize,
            qstring: String,
            text: String,
            log_prob: f32,
            backoff: f32,
            bonus: f32,
            is_incomplete: bool,
            slot_bases: Vec<String>,
            slot_raw_spans: Vec<(usize, usize)>,
        }

        let mut nodes_by_end: Vec<Vec<DagNode>> = vec![Vec::new(); n + 1];

        // 1. Apostrophe skip edges (`'`) cost 0 and emit empty text.
        for i in 0..n {
            if bytes[i] == b'\'' {
                nodes_by_end[i + 1].push(DagNode {
                    start: i,
                    end: i + 1,
                    qstring: String::new(),
                    text: String::new(),
                    log_prob: 0.0,
                    backoff: 0.0,
                    bonus: 0.0,
                    is_incomplete: false,
                    slot_bases: Vec::new(),
                    slot_raw_spans: Vec::new(),
                });
            }
        }

        // Helper: collect phrase paths of length 1..=MAX_PHRASE_LEN starting at byte offset `start`.
        for start in 0..n {
            if bytes[start] == b'\'' {
                continue;
            }

            // 2a. Enumerate 1..=MAX_PHRASE_LEN consecutive syllable paths from `start` using
            // dual FIFO queues so zero-penalty exact paths are always explored through span 6
            // without being pruned at span 3 or starved by fuzzy-expanded branches.
            let mut exact_queue: VecDeque<(usize, Vec<SylEdge>)> = VecDeque::new();
            let mut fuzzy_queue: VecDeque<(usize, Vec<SylEdge>)> = VecDeque::new();
            for e in &syl_edges[start] {
                if e.fuzzy_penalty == 0.0 {
                    exact_queue.push_back((e.end, vec![e.clone()]));
                } else {
                    fuzzy_queue.push_back((e.end, vec![e.clone()]));
                }
            }

            let mut expanded_paths = 0usize;
            const MAX_PATHS_PER_START: usize = 128;

            while let Some((cur_end, path)) = exact_queue
                .pop_front()
                .or_else(|| fuzzy_queue.pop_front())
            {
                expanded_paths += 1;
                if expanded_paths > MAX_PATHS_PER_START {
                    break;
                }
                let span = path.len();
                let mut qstring = String::from(CANTONESE_KEY_PREFIX);
                let mut fuzzy_sum = 0.0f32;
                let mut specs: Vec<(&str, ToneFilter)> = Vec::with_capacity(span);
                let mut slot_bases: Vec<String> = Vec::with_capacity(span);
                let mut slot_raw_spans: Vec<(usize, usize)> = Vec::with_capacity(span);

                for (idx, e) in path.iter().enumerate() {
                    if idx > 0 {
                        qstring.push('-');
                    }
                    qstring.push_str(&e.base);
                    fuzzy_sum += e.fuzzy_penalty;
                    specs.push((e.base.as_str(), e.tone));
                    slot_bases.push(e.base.clone());
                    slot_raw_spans.push((e.start, e.end));
                }

                let pin_match = self.pins.iter().find(|p| {
                    p.entry_idx == eidx && p.raw_start == start && p.raw_end == cur_end
                });

                let cands = self.query_cantonese_span(
                    &qstring,
                    &specs,
                    span,
                    pin_match.map(|p| p.text.as_str()),
                    lexicon,
                    user_cache,
                    if span == 1 { 12 } else { 6 },
                );

                let has_phrase_hit = !cands.is_empty();
                let top_freq = self.top_user_freq_candidate(user_cache, &qstring);
                let user_override = if self.use_dynamic_frequency {
                    top_freq.or_else(|| user_cache.overrides.get(&qstring).map(|s| s.as_str()))
                } else {
                    None
                };

                for (text, log_prob, backoff, _) in cands {
                    let mut bonus = fuzzy_sum + SYLLABLE_STEP_COST;
                    if span > 1 {
                        bonus += PHRASE_LENGTH_BONUS_PER_EXTRA_SLOT * ((span - 1) as f32);
                    }
                    if let Some(pin) = pin_match {
                        if pin.text == text {
                            bonus += PINNED_BONUS;
                        }
                    }
                    if self.use_dynamic_frequency {
                        let (use_count, _) =
                            self.candidate_freq_stats(user_cache, &qstring, &text);
                        let is_standalone_single = span == 1 && start == 0 && cur_end == n;
                        if use_count > 0 {
                            let scale = if span == 1 && !is_standalone_single {
                                0.55
                            } else {
                                0.75
                            };
                            let cap_b = if span == 1 && !is_standalone_single {
                                1.8
                            } else {
                                3.0
                            };
                            bonus += (scale * (1.0 + use_count as f32).ln()).min(cap_b);
                        }
                        if let Some(ov) = user_override {
                            if ov == text.as_str() {
                                if span > 1 || is_standalone_single {
                                    bonus += USER_OVERRIDE_BONUS;
                                } else {
                                    bonus += 1.0;
                                }
                            }
                        }
                    }
                    nodes_by_end[cur_end].push(DagNode {
                        start,
                        end: cur_end,
                        qstring: qstring.clone(),
                        text,
                        log_prob,
                        backoff,
                        bonus,
                        is_incomplete: false,
                        slot_bases: slot_bases.clone(),
                        slot_raw_spans: slot_raw_spans.clone(),
                    });
                }

                // Extend path to span + 1 if within bounds and not crossing a forced break.
                // Exact paths (`fuzzy_sum == 0.0`) always extend through `MAX_PHRASE_LEN` (6)
                // so 4–6 syllable idioms and `Ctrl+4..6` user phrases whose 3-char prefix is not
                // a standalone phrase are always reachable.
                if span < MAX_PHRASE_LEN && cur_end < n {
                    let mut next_start = cur_end;
                    if bytes[next_start] == b'\'' {
                        next_start += 1;
                    }
                    let blocked = self.forced_breaks.contains(&(eidx, cur_end))
                        || self.forced_breaks.contains(&(eidx, next_start));
                    let is_exact = fuzzy_sum == 0.0;
                    if !blocked && next_start < n && (is_exact || span <= 3 || has_phrase_hit) {
                        for ne in &syl_edges[next_start] {
                            // Keep fuzzy budget tight on long paths to stay sub-millisecond.
                            let next_fuzzy = fuzzy_sum + ne.fuzzy_penalty;
                            if next_fuzzy < -0.45 {
                                continue;
                            }
                            let mut next_path = path.clone();
                            next_path.push(ne.clone());
                            if next_fuzzy == 0.0 {
                                exact_queue.push_back((ne.end, next_path));
                            } else {
                                fuzzy_queue.push_back((ne.end, next_path));
                            }
                        }
                    }
                }
            }

            // 2b. Initial abbreviations (`@CA:`) for 2..=4 lowercase letter spans that are NOT
            // themselves a single valid lexicon syllable.
            if self.enable_initial_abbreviations {
                for len in 2..=4usize {
                    let end = start + len;
                    if end > n {
                        break;
                    }
                    // Must not cross forced break or contain apostrophe/digits.
                    if ((start + 1)..end).any(|b| self.forced_breaks.contains(&(eidx, b))) {
                        break;
                    }
                    let slice = &run[start..end];
                    if !slice.bytes().all(|b| b.is_ascii_lowercase()) {
                        break;
                    }
                    // Never hijack a real single syllable (e.g. `gam`, `ng`, `hai`, `yat`).
                    let is_real_single = syl_edges[start].iter().any(|e| {
                        e.end == end
                            && e.fuzzy_penalty == 0.0
                            && lexicon.has_unigrams(&format!("{CANTONESE_KEY_PREFIX}{}", e.base))
                    });
                    if is_real_single {
                        continue;
                    }
                    let pin_match = self.pins.iter().find(|p| {
                        p.entry_idx == eidx && p.raw_start == start && p.raw_end == end
                    });
                    let abbrev_keys =
                        scheme_abbrev_to_jyutping_keys(self.scheme, slice, self.fuzzy_lazy_sounds);
                    for (ak, pen) in abbrev_keys {
                        let qk = format!("{CANTONESE_ABBREV_PREFIX}{ak}");
                        let merged = self.query_cantonese_abbrev(
                            &qk,
                            pin_match.map(|p| p.text.as_str()),
                            lexicon,
                            user_cache,
                            8,
                        );
                        let top_freq = self.top_user_freq_candidate(user_cache, &qk);
                        let ov = if self.use_dynamic_frequency {
                            top_freq.or_else(|| user_cache.overrides.get(&qk).map(|s| s.as_str()))
                        } else {
                            None
                        };
                        for (val, log_prob, backoff) in merged {
                            let mut bonus = ABBREV_SCORE_OFFSET + pen + SYLLABLE_STEP_COST;
                            if let Some(pin) = pin_match {
                                if pin.text == val {
                                    bonus += PINNED_BONUS;
                                }
                            }
                            if self.use_dynamic_frequency {
                                let (use_count, _) =
                                    self.candidate_freq_stats(user_cache, &qk, &val);
                                if use_count > 0 {
                                    bonus += (0.75 * (1.0 + use_count as f32).ln()).min(3.0);
                                }
                                if let Some(o) = ov {
                                    if o == val.as_str() {
                                        bonus += USER_OVERRIDE_BONUS;
                                    }
                                }
                            }
                            let ch_cnt = val.chars().count().max(1);
                            let slot_raw_spans = (0..ch_cnt)
                                .map(|k| (start + k.min(len - 1), start + (k + 1).min(len)))
                                .collect();
                            nodes_by_end[end].push(DagNode {
                                start,
                                end,
                                qstring: qk.clone(),
                                text: val,
                                log_prob,
                                backoff,
                                bonus,
                                is_incomplete: false,
                                slot_bases: vec![String::new(); ch_cnt],
                                slot_raw_spans,
                            });
                        }
                    }
                }
            }

            // 2c. Trailing incomplete syllable preview at end of run (`start..n`), e.g. `"h"`, `"heun"`, `"g"`.
            let tail = &run[start..n];
            let has_interior_break =
                ((start + 1)..n).any(|b| self.forced_breaks.contains(&(eidx, b)));
            if !has_interior_break && !tail.contains('\'') && tail.len() <= MAX_SYLLABLE_BYTES {
                if is_valid_cantonese_prefix(self.scheme, tail) {
                    nodes_by_end[n].push(DagNode {
                        start,
                        end: n,
                        qstring: String::new(),
                        text: tail.to_string(),
                        log_prob: INCOMPLETE_PREFIX_SCORE,
                        backoff: UNK_BACKOFF,
                        bonus: 0.0,
                        is_incomplete: true,
                        slot_bases: vec![String::new()],
                        slot_raw_spans: vec![(start, n)],
                    });
                }
            }

            // 2d. Fallback single-byte raw escape so the DP graph is ALWAYS connected even on nonsense letters like `q`/`v`/`x`.
            nodes_by_end[start + 1].push(DagNode {
                start,
                end: start + 1,
                qstring: String::new(),
                text: run[start..start + 1].to_string(),
                log_prob: UNK_SYLLABLE_SCORE,
                backoff: UNK_BACKOFF,
                bonus: -4.0,
                is_incomplete: true,
                slot_bases: vec![String::new()],
                slot_raw_spans: vec![(start, start + 1)],
            });
        }

        // Ensure every explicit user pin (including incomplete prefix completions like `h` -> `香`
        // or rare homophones below the unpinned shortlist cap) has a dedicated Viterbi node.
        for pin in &self.pins {
            if pin.entry_idx != eidx || pin.raw_start >= pin.raw_end || pin.raw_end > n {
                continue;
            }
            let already = nodes_by_end[pin.raw_end].iter().any(|nd| {
                nd.start == pin.raw_start && nd.end == pin.raw_end && nd.text == pin.text
            });
            if !already {
                let ch_cnt = pin.text.chars().count().max(1);
                let len = pin.raw_end - pin.raw_start;
                let slot_raw_spans = (0..ch_cnt)
                    .map(|k| {
                        (
                            pin.raw_start + (k * len) / ch_cnt,
                            pin.raw_start + ((k + 1) * len) / ch_cnt,
                        )
                    })
                    .collect();
                nodes_by_end[pin.raw_end].push(DagNode {
                    start: pin.raw_start,
                    end: pin.raw_end,
                    qstring: String::new(),
                    text: pin.text.clone(),
                    log_prob: -0.01,
                    backoff: 0.0,
                    bonus: PINNED_BONUS,
                    is_incomplete: false,
                    slot_bases: vec![String::new(); ch_cnt],
                    slot_raw_spans,
                });
            }
        }

        // Prune nodes per `end` position to keep Viterbi sub-millisecond.
        for end_nodes in nodes_by_end.iter_mut().skip(1) {
            end_nodes.sort_by(|a, b| {
                (b.log_prob + b.bonus)
                    .partial_cmp(&(a.log_prob + a.bonus))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.text.cmp(&b.text))
            });
            // Deduplicate identical (start, end, text) keeping best score.
            let mut kept: Vec<DagNode> = Vec::with_capacity(end_nodes.len().min(28));
            for node in end_nodes.drain(..) {
                if !kept
                    .iter()
                    .any(|k| k.start == node.start && k.end == node.end && k.text == node.text)
                {
                    kept.push(node);
                    if kept.len() >= 28 {
                        break;
                    }
                }
            }
            *end_nodes = kept;
        }

        // 3. Viterbi DP over byte positions `0..=n`.
        let mut dp: Vec<Vec<(f32, usize, usize)>> = Vec::with_capacity(n + 1);
        dp.push(vec![(0.0, 0, 0)]);

        for end in 1..=n {
            let cur_nodes = &nodes_by_end[end];
            let mut row = Vec::with_capacity(cur_nodes.len());
            for node in cur_nodes {
                let mut best_score = f32::NEG_INFINITY;
                let mut best_prev_end = 0usize;
                let mut best_prev_idx = 0usize;

                if node.start == 0 {
                    let trans = if node.is_incomplete || node.qstring.is_empty() {
                        node.log_prob
                    } else {
                        lookup_cantonese_transition(
                            bos_prev_text,
                            bos_prev_backoff,
                            &node.qstring,
                            &node.text,
                            node.log_prob,
                            lexicon,
                            user_cache,
                        )
                    };
                    best_score = trans + node.bonus;
                } else {
                    let prev_nodes = &nodes_by_end[node.start];
                    let prev_dp = &dp[node.start];
                    for (pi, pnode) in prev_nodes.iter().enumerate() {
                        let base = prev_dp[pi].0;
                        if !base.is_finite() {
                            continue;
                        }
                        let trans = if node.is_incomplete || node.qstring.is_empty() {
                            node.log_prob
                        } else if pnode.text.is_empty() {
                            node.log_prob
                        } else {
                            lookup_cantonese_transition(
                                &pnode.text,
                                pnode.backoff,
                                &node.qstring,
                                &node.text,
                                node.log_prob,
                                lexicon,
                                user_cache,
                            )
                        };
                        let cand = base + trans + node.bonus;
                        if cand > best_score {
                            best_score = cand;
                            best_prev_end = node.start;
                            best_prev_idx = pi;
                        }
                    }
                }
                row.push((best_score, best_prev_end, best_prev_idx));
            }
            dp.push(row);
        }

        // 4. Backtrack best path from `n`.
        let last_dp = &dp[n];
        if last_dp.is_empty() {
            return Vec::new();
        }
        let mut best_idx = 0usize;
        let mut best_total = f32::NEG_INFINITY;
        for (i, &(sc, _, _)) in last_dp.iter().enumerate() {
            if sc > best_total {
                best_total = sc;
                best_idx = i;
            }
        }

        let mut rev = Vec::new();
        let mut cur_end = n;
        let mut cur_idx = best_idx;
        while cur_end > 0 {
            let node = &nodes_by_end[cur_end][cur_idx];
            if !node.text.is_empty() {
                rev.push(DecodedCantoneseSegment {
                    entry_idx: eidx,
                    raw_start: node.start,
                    raw_end: node.end,
                    start_slot: 0,
                    end_slot: 0,
                    qstring: node.qstring.clone(),
                    text: node.text.clone(),
                    backoff: node.backoff,
                    is_incomplete: node.is_incomplete,
                    is_literal: false,
                    is_punctuation: false,
                    slot_bases: node.slot_bases.clone(),
                    slot_raw_spans: node.slot_raw_spans.clone(),
                });
            }
            let (_, pe, pi) = dp[cur_end][cur_idx];
            cur_end = pe;
            cur_idx = pi;
        }
        rev.reverse();
        rev
    }

    fn query_cantonese_abbrev(
        &self,
        qk: &str,
        pinned_text: Option<&str>,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
        cap: usize,
    ) -> Vec<(String, f32, f32)> {
        let mut seen: HashMap<String, (f32, f32)> = HashMap::new();
        if let Some(u_list) = user_cache.unigrams.get(qk) {
            for (val, prob, back) in u_list {
                if user_cache
                    .exclusions
                    .contains(&(qk.to_string(), val.clone()))
                {
                    continue;
                }
                let boosted = prob.max(-0.05);
                seen.entry(val.clone())
                    .and_modify(|e| {
                        if boosted > e.0 {
                            *e = (boosted, *back);
                        }
                    })
                    .or_insert((boosted, *back));
            }
        }
        for hit in lexicon.find_unigrams(qk).into_iter().take(cap * 2) {
            if user_cache
                .exclusions
                .contains(&(qk.to_string(), hit.value.to_string()))
            {
                continue;
            }
            seen.entry(hit.value.to_string())
                .and_modify(|e| {
                    if hit.log_prob > e.0 {
                        *e = (hit.log_prob, hit.backoff);
                    }
                })
                .or_insert((hit.log_prob, hit.backoff));
        }
        if let Some(pt) = pinned_text {
            seen.entry(pt.to_string()).or_insert((-0.01, 0.0));
        }
        let mut list: Vec<(String, f32, f32)> =
            seen.into_iter().map(|(t, (p, b))| (t, p, b)).collect();
        if self.use_dynamic_frequency {
            list.sort_by(|a, b| {
                let pin_a = pinned_text.map(|pt| pt == a.0.as_str()).unwrap_or(false);
                let pin_b = pinned_text.map(|pt| pt == b.0.as_str()).unwrap_or(false);
                let (cnt_a, seq_a) = self.candidate_freq_stats(user_cache, qk, &a.0);
                let (cnt_b, seq_b) = self.candidate_freq_stats(user_cache, qk, &b.0);
                pin_b
                    .cmp(&pin_a)
                    .then_with(|| (cnt_b > 0).cmp(&(cnt_a > 0)))
                    .then_with(|| cnt_b.cmp(&cnt_a))
                    .then_with(|| seq_b.cmp(&seq_a))
                    .then_with(|| {
                        b.1.partial_cmp(&a.1)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.0.cmp(&b.0))
            });
        } else {
            list.sort_by(|a, b| {
                let pin_a = pinned_text.map(|pt| pt == a.0.as_str()).unwrap_or(false);
                let pin_b = pinned_text.map(|pt| pt == b.0.as_str()).unwrap_or(false);
                pin_b
                    .cmp(&pin_a)
                    .then_with(|| {
                        b.1.partial_cmp(&a.1)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.0.cmp(&b.0))
            });
        }
        list.truncate(cap);
        list
    }

    #[allow(clippy::too_many_arguments)]
    fn query_cantonese_span(
        &self,
        qstring: &str,
        specs: &[(&str, ToneFilter)],
        span: usize,
        pinned_text: Option<&str>,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
        cap: usize,
    ) -> Vec<(String, f32, f32, Option<String>)> {
        let mut seen: HashMap<String, (f32, f32, Option<String>)> = HashMap::new();
        let active_single_tones: &[u8] = if span == 1 {
            match specs[0].1 {
                ToneFilter::Exact(1) => &[1],
                ToneFilter::Exact(2) => &[2],
                ToneFilter::Exact(3) => &[3],
                ToneFilter::Exact(4) => &[4],
                ToneFilter::Exact(5) => &[5],
                ToneFilter::Exact(6) => &[6],
                ToneFilter::LowRegister => &[4, 5, 6],
                ToneFilter::Any => &[1, 2, 3, 4, 5, 6],
                ToneFilter::Exact(_) => &[],
            }
        } else {
            &[]
        };

        // 1. User unigrams under base `@C:` key (boosted so user phrases beat system splits).
        if let Some(u_list) = user_cache.unigrams.get(qstring) {
            for (val, prob, back) in u_list {
                if user_cache
                    .exclusions
                    .contains(&(qstring.to_string(), val.clone()))
                {
                    continue;
                }
                if span == 1 && specs[0].1 != ToneFilter::Any {
                    let base = specs[0].0;
                    let all_tones_excluded = !active_single_tones.is_empty()
                        && active_single_tones.iter().all(|&t| {
                            let tk = format!("{CANTONESE_TONED_PREFIX}{base}{t}");
                            user_cache.exclusions.contains(&(tk, val.clone()))
                        });
                    if all_tones_excluded {
                        continue;
                    }
                }
                if !phrase_matches_tone_filters(lexicon, val, specs, false) {
                    continue;
                }
                let boosted = prob.max(-0.05);
                seen.entry(val.clone())
                    .and_modify(|e| {
                        if boosted > e.0 {
                            *e = (boosted, *back, None);
                        }
                    })
                    .or_insert((boosted, *back, None));
            }
        }

        // 1b. Single-syllable user unigrams saved directly under exact-tone `@CT:<base><tone>`.
        if span == 1 {
            let base = specs[0].0;
            for &t in active_single_tones {
                let tk = format!("{CANTONESE_TONED_PREFIX}{base}{t}");
                if let Some(u_list) = user_cache.unigrams.get(&tk) {
                    for (val, prob, back) in u_list {
                        if user_cache
                            .exclusions
                            .contains(&(qstring.to_string(), val.clone()))
                            || user_cache
                                .exclusions
                                .contains(&(tk.clone(), val.clone()))
                        {
                            continue;
                        }
                        let boosted = prob.max(-0.05);
                        seen.entry(val.clone())
                            .and_modify(|e| {
                                if boosted > e.0 {
                                    *e = (boosted, *back, Some(tk.clone()));
                                }
                            })
                            .or_insert_with(|| (boosted, *back, Some(tk.clone())));
                    }
                }
            }
        }

        // 2. Single-syllable toned lookup (`@CT:<base><tone>`) when ToneFilter is Exact or LowRegister.
        if span == 1 && specs[0].1 != ToneFilter::Any {
            let base = specs[0].0;
            for &t in active_single_tones {
                let tk = format!("{CANTONESE_TONED_PREFIX}{base}{t}");
                for hit in lexicon.find_unigrams(&tk) {
                    if user_cache
                        .exclusions
                        .contains(&(qstring.to_string(), hit.value.to_string()))
                        || user_cache
                            .exclusions
                            .contains(&(tk.clone(), hit.value.to_string()))
                    {
                        continue;
                    }
                    seen.entry(hit.value.to_string())
                        .and_modify(|e| {
                            if hit.log_prob > e.0 {
                                *e = (hit.log_prob, hit.backoff, Some(tk.clone()));
                            }
                        })
                        .or_insert_with(|| (hit.log_prob, hit.backoff, Some(tk.clone())));
                }
            }
        } else {
            // 3. Toneless `@C:` lookup (with `@CP:` / `@CR:` tone filter when any slot specifies tone/`-h`).
            let sys_hits = lexicon.find_unigrams(qstring);
            let filter_exclusions = if span >= 2 {
                true
            } else {
                let has_u = user_cache
                    .unigrams
                    .get(qstring)
                    .map(|l| {
                        l.iter()
                            .any(|(v, _, _)| !user_cache.exclusions.contains(&(qstring.to_string(), v.clone())))
                    })
                    .unwrap_or(false)
                    || !seen.is_empty();
                let has_s = sys_hits
                    .iter()
                    .any(|h| !user_cache.exclusions.contains(&(qstring.to_string(), h.value.to_string())));
                has_u || has_s
            };
            let mut added = 0usize;
            for hit in sys_hits {
                if filter_exclusions
                    && user_cache
                        .exclusions
                        .contains(&(qstring.to_string(), hit.value.to_string()))
                {
                    continue;
                }
                if !phrase_matches_tone_filters(lexicon, hit.value, specs, true) {
                    continue;
                }
                seen.entry(hit.value.to_string())
                    .and_modify(|e| {
                        if hit.log_prob > e.0 {
                            *e = (hit.log_prob, hit.backoff, None);
                        }
                    })
                    .or_insert((hit.log_prob, hit.backoff, None));
                added += 1;
                if added >= cap * 2 {
                    break;
                }
            }
        }

        if let Some(pt) = pinned_text {
            seen.entry(pt.to_string()).or_insert((-0.01, 0.0, None));
        }

        let mut list: Vec<(String, f32, f32, Option<String>)> = seen
            .into_iter()
            .map(|(t, (p, b, src_q))| (t, p, b, src_q))
            .collect();
        if self.use_dynamic_frequency {
            list.sort_by(|a, b| {
                let pin_a = pinned_text.map(|pt| pt == a.0.as_str()).unwrap_or(false);
                let pin_b = pinned_text.map(|pt| pt == b.0.as_str()).unwrap_or(false);
                let (cnt_a, seq_a) = self.candidate_freq_stats(user_cache, qstring, &a.0);
                let (cnt_b, seq_b) = self.candidate_freq_stats(user_cache, qstring, &b.0);
                pin_b
                    .cmp(&pin_a)
                    .then_with(|| (cnt_b > 0).cmp(&(cnt_a > 0)))
                    .then_with(|| cnt_b.cmp(&cnt_a))
                    .then_with(|| seq_b.cmp(&seq_a))
                    .then_with(|| {
                        b.1.partial_cmp(&a.1)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.0.cmp(&b.0))
            });
        } else {
            list.sort_by(|a, b| {
                let pin_a = pinned_text.map(|pt| pt == a.0.as_str()).unwrap_or(false);
                let pin_b = pinned_text.map(|pt| pt == b.0.as_str()).unwrap_or(false);
                pin_b
                    .cmp(&pin_a)
                    .then_with(|| {
                        b.1.partial_cmp(&a.1)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.0.cmp(&b.0))
            });
        }
        list.truncate(cap);
        list
    }

    /// Completes an incomplete lowercase scheme prefix (e.g. `"h"`, `"gw"`, `"heun"`) to valid
    /// lexicon Jyutping bases so live candidate lists never flicker empty mid-syllable.
    fn complete_scheme_prefix_to_jyutping_bases(
        &self,
        prefix: &str,
        lexicon: &LexiconStore,
        max_bases: usize,
    ) -> Vec<String> {
        let mut bases = Vec::new();
        if prefix.is_empty()
            || prefix.len() > MAX_SYLLABLE_BYTES
            || !prefix.bytes().all(|b| b.is_ascii_lowercase())
            || prefix.bytes().any(|b| matches!(b, b'v' | b'x' | b'q'))
        {
            return bases;
        }
        let first = prefix.as_bytes()[0];
        let cand_initials: &[&str] = match first {
            b'a' | b'e' | b'i' | b'o' | b'u' => &[""],
            b'b' => &["b"],
            b'p' => &["p"],
            b'm' => &["m"],
            b'f' => &["f"],
            b'd' => &["d", "z"],
            b't' => &["t", "c"],
            b'n' => &["n", "ng"],
            b'l' => &["l"],
            b'g' => &["g", "gw"],
            b'k' => &["k", "kw"],
            b'h' => &["h"],
            b'w' => &["w"],
            b'z' => &["z"],
            b'c' => &["c"],
            b's' => &["s"],
            b'j' => &["z", "j"],
            b'y' => &["j", ""],
            _ => &[],
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut try_base = |base: &str| -> bool {
            if bases.len() >= max_bases {
                return true;
            }
            if !is_valid_jyutping_base(base) {
                return false;
            }
            let sp = jyutping_toned_to_scheme(self.scheme, base, false);
            let matches_prefix = sp.starts_with(prefix)
                || (self.scheme == CantoneseScheme::Yale
                    && jyutping_base_to_yale_stem(base, true).starts_with(prefix))
                || (self.scheme == CantoneseScheme::SidneyLau
                    && ((sp.starts_with('s')
                        && prefix.starts_with("sh")
                        && format!("sh{}", &sp[1..]).starts_with(prefix))
                        || (sp.starts_with("ch")
                            && prefix.starts_with("ts")
                            && format!("ts{}", &sp[2..]).starts_with(prefix))))
                || (self.scheme == CantoneseScheme::EduHK
                    && base.starts_with('z')
                    && prefix.starts_with('z')
                    && base.starts_with(prefix));
            if !matches_prefix {
                return false;
            }
            let q = format!("{CANTONESE_KEY_PREFIX}{base}");
            if lexicon.has_unigrams(&q) && seen.insert(base.to_string()) {
                bases.push(base.to_string());
            }
            bases.len() >= max_bases
        };
        if first == b'm' {
            let _ = try_base("m");
        } else if first == b'n' {
            let _ = try_base("ng");
        }
        'outer: for &init in cand_initials {
            for &fin in JYUTPING_FINALS {
                let b = format!("{init}{fin}");
                if try_base(&b) {
                    break 'outer;
                }
            }
        }
        bases
    }

    fn candidate_anchor(&self) -> (bool, usize) {
        let trailing_punct = self.cursor >= self.total_slots
            && self
                .segments
                .last()
                .map(|s| s.is_literal && s.is_punctuation)
                .unwrap_or(false);
        let use_ending = self.cursor_at_end_of_target_block || trailing_punct;
        let anchor_slot = if use_ending {
            if self.cursor == 0 {
                0
            } else if !trailing_punct && self.cursor >= self.total_slots {
                self.last_unpinned_slot()
                    .unwrap_or_else(|| (self.cursor - 1).min(self.total_slots - 1))
            } else {
                (self.cursor - 1).min(self.total_slots - 1)
            }
        } else if self.cursor >= self.total_slots {
            self.first_unpinned_slot()
                .unwrap_or_else(|| self.active_clause_start_slot().min(self.total_slots - 1))
        } else {
            self.cursor.min(self.total_slots - 1)
        };
        (use_ending, anchor_slot)
    }

    /// Collects ranked Cantonese candidates anchored for authentic live left-to-right progressive
    /// selection (when cursor is at end) or cursor-anchored editing (when cursor is mid-buffer).
    pub fn collect_candidates(
        &self,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> Vec<CantoneseCandidateChoice> {
        if self.total_slots == 0 || self.segments.is_empty() {
            return Vec::new();
        }
        let (use_ending, anchor_slot) = self.candidate_anchor();

        let Some(anchor_seg) = self
            .segments
            .iter()
            .find(|s| anchor_slot >= s.start_slot && anchor_slot < s.end_slot)
        else {
            return Vec::new();
        };
        if anchor_seg.is_literal {
            if !anchor_seg.is_punctuation {
                return Vec::new();
            }
            let mut punct_choices: Vec<CantoneseCandidateChoice> = Vec::new();
            let mut seen_p: HashSet<String> = HashSet::new();
            let mut push_p = |text: &str, score: f32| {
                if !text.is_empty() && seen_p.insert(text.to_string()) {
                    punct_choices.push(CantoneseCandidateChoice {
                        text: text.to_string(),
                        entry_idx: anchor_seg.entry_idx,
                        raw_start: 0,
                        raw_end: 0,
                        start_slot: anchor_seg.start_slot,
                        span_len: 1,
                        qstring: String::new(),
                        delete_qstring: None,
                        is_punctuation: true,
                        score,
                    });
                }
            };
            push_p(&anchor_seg.text, 0.0);
            if !anchor_seg.qstring.is_empty() {
                for hit in lexicon.find_unigrams(&anchor_seg.qstring) {
                    push_p(hit.value, hit.log_prob);
                }
            }
            const PUNCT_GROUPS: &[&[&str]] = &[
                &["，", "、", ",", "﹐"],
                &["。", "．", ".", "……", "⋯"],
                &["《", "〈", "＜", "<", "「", "『"],
                &["》", "〉", "＞", ">", "」", "』"],
                &["「", "『", "【", "〔", "《", "［", "["],
                &["」", "』", "】", "〕", "》", "］", "]"],
                &["『", "「", "《", "〈", "【", "｛", "{"],
                &["』", "」", "》", "〉", "】", "｝", "}"],
                &["（", "【", "〔", "｛", "("],
                &["）", "】", "〕", "｝", ")"],
                &["？", "?", "﹖"],
                &["！", "!", "﹗"],
                &["：", "；", ":", "﹕"],
                &["；", "：", ";", "﹔"],
                &["、", "，", "＼", "／", "\\"],
            ];
            let alts: &[&str] = match anchor_seg.text.as_str() {
                "，" => PUNCT_GROUPS[0],
                "。" => PUNCT_GROUPS[1],
                "《" => PUNCT_GROUPS[2],
                "》" => PUNCT_GROUPS[3],
                "「" => PUNCT_GROUPS[4],
                "」" => PUNCT_GROUPS[5],
                "『" => PUNCT_GROUPS[6],
                "』" => PUNCT_GROUPS[7],
                "（" => PUNCT_GROUPS[8],
                "）" => PUNCT_GROUPS[9],
                "？" => PUNCT_GROUPS[10],
                "！" => PUNCT_GROUPS[11],
                "：" => PUNCT_GROUPS[12],
                "；" => PUNCT_GROUPS[13],
                "、" => PUNCT_GROUPS[14],
                other => PUNCT_GROUPS
                    .iter()
                    .copied()
                    .find(|grp| grp.contains(&other))
                    .unwrap_or(&[]),
            };
            for (i, &alt) in alts.iter().enumerate() {
                push_p(alt, -1.0 - 0.05 * (i as f32));
            }
            return punct_choices;
        }

        let eidx = anchor_seg.entry_idx;
        let CantoneseEntry::Phonetic(run) = &self.entries[eidx] else {
            return Vec::new();
        };

        let mut out: Vec<CantoneseCandidateChoice> = Vec::new();
        let mut seen_texts: HashSet<String> = HashSet::new();

        // Gather all slots belonging to this phonetic run.
        let run_slots: Vec<(usize, usize, usize)> = self
            .segments
            .iter()
            .filter(|s| s.entry_idx == eidx && !s.is_literal)
            .flat_map(|s| {
                s.slot_raw_spans
                    .iter()
                    .enumerate()
                    .map(move |(i, &(rs, re))| (s.start_slot + i, rs, re))
            })
            .collect();
        if run_slots.is_empty() {
            return Vec::new();
        }
        let Some(anchor_pos_in_run) = run_slots.iter().position(|&(sl, _, _)| sl == anchor_slot)
        else {
            return Vec::new();
        };

        let syl_edges = self.build_syllable_dag(eidx, run);

        // First: if cursor is at end in progressive forward mode and >= 2 contiguous decoded
        // complete segments remain unpinned starting at `anchor_seg`, prepend the full Viterbi
        // sentence prediction at #1 (stopping before any intervening pin so pins are never erased).
        if !use_ending && self.cursor >= self.total_slots {
            let rem_segs: Vec<&DecodedCantoneseSegment> = self
                .segments
                .iter()
                .skip_while(|s| s.start_slot < anchor_seg.start_slot)
                .take_while(|s| s.entry_idx == eidx && !s.is_literal && !self.is_segment_pinned(s))
                .collect();
            if rem_segs.len() >= 2 && rem_segs.iter().all(|s| !s.is_incomplete) {
                let mut sent_text = String::new();
                for s in &rem_segs {
                    sent_text.push_str(&s.text);
                }
                let sent_raw_start = rem_segs.first().unwrap().raw_start;
                let sent_raw_end = rem_segs.last().unwrap().raw_end;
                let sent_span_len =
                    rem_segs.last().unwrap().end_slot - rem_segs.first().unwrap().start_slot;
                if !sent_text.is_empty() && seen_texts.insert(sent_text.clone()) {
                    out.push(CantoneseCandidateChoice {
                        text: sent_text,
                        entry_idx: eidx,
                        raw_start: sent_raw_start,
                        raw_end: sent_raw_end,
                        start_slot: anchor_seg.start_slot,
                        span_len: sent_span_len,
                        qstring: String::new(),
                        delete_qstring: None,
                        is_punctuation: false,
                        score: 100.0,
                    });
                }
            }
        }

        // Second: if anchor segment is an `@CA:` abbreviation match (or a 2..=4 lowercase letter span
        // with saved/system `@CA:` candidates), surface merged user + system abbreviation candidates.
        let abbrev_slice = if anchor_seg.raw_end > anchor_seg.raw_start
            && anchor_seg.raw_end <= run.len()
        {
            &run[anchor_seg.raw_start..anchor_seg.raw_end]
        } else {
            ""
        };
        let is_eligible_abbrev_span = anchor_seg.qstring.starts_with(CANTONESE_ABBREV_PREFIX)
            || (self.enable_initial_abbreviations
                && (2..=4).contains(&abbrev_slice.len())
                && abbrev_slice.bytes().all(|b| b.is_ascii_lowercase())
                && !((anchor_seg.raw_start + 1)..anchor_seg.raw_end)
                    .any(|b| self.forced_breaks.contains(&(eidx, b)))
                && !syl_edges[anchor_seg.raw_start].iter().any(|e| {
                    e.end == anchor_seg.raw_end
                        && e.fuzzy_penalty == 0.0
                        && lexicon.has_unigrams(&format!("{CANTONESE_KEY_PREFIX}{}", e.base))
                }));
        if is_eligible_abbrev_span && !abbrev_slice.is_empty() {
            let abbrev_keys =
                scheme_abbrev_to_jyutping_keys(self.scheme, abbrev_slice, self.fuzzy_lazy_sounds);
            let mut local: Vec<(CantoneseCandidateChoice, i64, bool, i64)> = Vec::new();
            for (ak, pen) in abbrev_keys {
                let qk = format!("{CANTONESE_ABBREV_PREFIX}{ak}");
                let top_freq = self.top_user_freq_candidate(user_cache, &qk);
                let ov = if self.use_dynamic_frequency {
                    top_freq.or_else(|| user_cache.overrides.get(&qk).map(|s| s.as_str()))
                } else {
                    None
                };
                for (val, log_prob, _) in
                    self.query_cantonese_abbrev(&qk, None, lexicon, user_cache, 36)
                {
                    let (use_count, last_seq) =
                        self.candidate_freq_stats(user_cache, &qk, &val);
                    let boost = if self.use_dynamic_frequency
                        && ov.map(|s| s == val.as_str()).unwrap_or(false)
                    {
                        USER_OVERRIDE_BONUS
                    } else {
                        0.0
                    };
                    local.push((
                        CantoneseCandidateChoice {
                            text: val,
                            entry_idx: eidx,
                            raw_start: anchor_seg.raw_start,
                            raw_end: anchor_seg.raw_end,
                            start_slot: anchor_seg.start_slot,
                            span_len: anchor_seg.end_slot - anchor_seg.start_slot,
                            qstring: qk.clone(),
                            delete_qstring: None,
                            is_punctuation: false,
                            score: log_prob + pen + boost,
                        },
                        use_count,
                        pen == 0.0,
                        last_seq,
                    ));
                }
            }
            if self.use_dynamic_frequency {
                local.sort_by(|a, b| {
                    (b.1 > 0)
                        .cmp(&(a.1 > 0))
                        .then_with(|| b.1.cmp(&a.1))
                        .then_with(|| b.2.cmp(&a.2))
                        .then_with(|| b.3.cmp(&a.3))
                        .then_with(|| {
                            b.0.score
                                .partial_cmp(&a.0.score)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| a.0.text.cmp(&b.0.text))
                });
            } else {
                local.sort_by(|a, b| {
                    b.0.score
                        .partial_cmp(&a.0.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.0.text.cmp(&b.0.text))
                });
            }
            for (item, _, _, _) in local {
                if seen_texts.insert(item.text.clone()) {
                    out.push(item);
                }
            }
        }

        // Next: enumerate longest-first phonetic spans anchored at `anchor_pos_in_run`.
        if use_ending {
            let end_idx = anchor_pos_in_run + 1;
            let target_raw_end = run_slots[anchor_pos_in_run].2;
            let max_span = MAX_PHRASE_LEN.min(end_idx);
            for span in (1..=max_span).rev() {
                let start_idx = end_idx - span;
                let target_raw_start = run_slots[start_idx].1;
                if span > 1
                    && ((target_raw_start + 1)..target_raw_end)
                        .any(|b| self.forced_breaks.contains(&(eidx, b)))
                {
                    continue;
                }
                self.push_cantonese_span_candidates(
                    eidx,
                    run,
                    &syl_edges,
                    target_raw_start,
                    target_raw_end,
                    run_slots[start_idx].0,
                    span,
                    lexicon,
                    user_cache,
                    &mut seen_texts,
                    &mut out,
                );
            }
        } else {
            let start_idx = anchor_pos_in_run;
            let target_raw_start = run_slots[start_idx].1;
            let max_span = MAX_PHRASE_LEN.min(run_slots.len() - start_idx);
            for span in (1..=max_span).rev() {
                let end_idx = start_idx + span;
                let target_raw_end = run_slots[end_idx - 1].2;
                if span > 1
                    && ((target_raw_start + 1)..target_raw_end)
                        .any(|b| self.forced_breaks.contains(&(eidx, b)))
                {
                    continue;
                }
                self.push_cantonese_span_candidates(
                    eidx,
                    run,
                    &syl_edges,
                    target_raw_start,
                    target_raw_end,
                    run_slots[start_idx].0,
                    span,
                    lexicon,
                    user_cache,
                    &mut seen_texts,
                    &mut out,
                );
            }
        }

        // Zero-flicker incomplete prefix completion: when typing a partial syllable like `"h"`,
        // `"gw"`, or `"heun"`, surface top completion candidates from matching scheme syllables.
        if out.is_empty()
            && anchor_seg.is_incomplete
            && anchor_seg.raw_end > anchor_seg.raw_start
            && anchor_seg.raw_end <= run.len()
        {
            let prefix = &run[anchor_seg.raw_start..anchor_seg.raw_end];
            let matching_bases =
                self.complete_scheme_prefix_to_jyutping_bases(prefix, lexicon, 18);
            let mut pref_local: Vec<(CantoneseCandidateChoice, i64, i64)> = Vec::new();
            for base in matching_bases {
                let qk = format!("{CANTONESE_KEY_PREFIX}{base}");
                let specs = [(base.as_str(), ToneFilter::Any)];
                for (text, log_prob, _, src_q) in
                    self.query_cantonese_span(&qk, &specs, 1, None, lexicon, user_cache, 4)
                {
                    let (use_count, last_seq) =
                        self.candidate_freq_stats(user_cache, &qk, &text);
                    pref_local.push((
                        CantoneseCandidateChoice {
                            text,
                            entry_idx: eidx,
                            raw_start: anchor_seg.raw_start,
                            raw_end: anchor_seg.raw_end,
                            start_slot: anchor_seg.start_slot,
                            span_len: 1,
                            qstring: qk.clone(),
                            delete_qstring: src_q,
                            is_punctuation: false,
                            score: log_prob,
                        },
                        use_count,
                        last_seq,
                    ));
                }
            }
            if self.use_dynamic_frequency {
                pref_local.sort_by(|a, b| {
                    (b.1 > 0)
                        .cmp(&(a.1 > 0))
                        .then_with(|| b.1.cmp(&a.1))
                        .then_with(|| b.2.cmp(&a.2))
                        .then_with(|| {
                            b.0.score
                                .partial_cmp(&a.0.score)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| a.0.text.cmp(&b.0.text))
                });
            } else {
                pref_local.sort_by(|a, b| {
                    b.0.score
                        .partial_cmp(&a.0.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.0.text.cmp(&b.0.text))
                });
            }
            for (item, _, _) in pref_local {
                if seen_texts.insert(item.text.clone()) {
                    out.push(item);
                    if out.len() >= 18 {
                        break;
                    }
                }
            }
        }

        out
    }

    #[allow(clippy::too_many_arguments)]
    fn push_cantonese_span_candidates(
        &self,
        eidx: usize,
        run: &str,
        syl_edges: &[Vec<SylEdge>],
        raw_start: usize,
        raw_end: usize,
        start_slot: usize,
        span: usize,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
        seen_texts: &mut HashSet<String>,
        out: &mut Vec<CantoneseCandidateChoice>,
    ) {
        if raw_end <= raw_start || raw_end > run.len() {
            return;
        }
        let bytes = run.as_bytes();
        // Find syllable paths from `raw_start` to `raw_end` of length `span`, exploring
        // zero-penalty exact paths first via dual FIFO queues so fuzzy branches cannot starve them.
        let mut paths: Vec<Vec<SylEdge>> = Vec::new();
        let mut exact_queue: VecDeque<(usize, Vec<SylEdge>, f32)> = VecDeque::new();
        let mut fuzzy_queue: VecDeque<(usize, Vec<SylEdge>, f32)> = VecDeque::new();
        for e in &syl_edges[raw_start] {
            if e.end <= raw_end {
                if e.fuzzy_penalty == 0.0 {
                    exact_queue.push_back((e.end, vec![e.clone()], 0.0));
                } else {
                    fuzzy_queue.push_back((e.end, vec![e.clone()], e.fuzzy_penalty));
                }
            }
        }
        while let Some((cur, path, fsum)) = exact_queue
            .pop_front()
            .or_else(|| fuzzy_queue.pop_front())
        {
            if path.len() == span {
                if cur == raw_end {
                    paths.push(path);
                    if paths.len() >= 16 {
                        break;
                    }
                }
                continue;
            }
            if cur >= raw_end {
                continue;
            }
            let mut next = cur;
            if bytes[next] == b'\'' {
                next += 1;
            }
            if next < raw_end {
                for ne in &syl_edges[next] {
                    if ne.end <= raw_end {
                        let next_fuzzy = fsum + ne.fuzzy_penalty;
                        if next_fuzzy < -0.45 {
                            continue;
                        }
                        let mut np = path.clone();
                        np.push(ne.clone());
                        if next_fuzzy == 0.0 {
                            exact_queue.push_back((ne.end, np, 0.0));
                        } else {
                            fuzzy_queue.push_back((ne.end, np, next_fuzzy));
                        }
                    }
                }
            }
        }

        let mut local: Vec<(CantoneseCandidateChoice, i64, bool, i64)> = Vec::new();
        for path in paths {
            let mut qstring = String::from(CANTONESE_KEY_PREFIX);
            let mut fuzzy_sum = 0.0f32;
            let mut specs: Vec<(&str, ToneFilter)> = Vec::with_capacity(span);
            for (i, e) in path.iter().enumerate() {
                if i > 0 {
                    qstring.push('-');
                }
                qstring.push_str(&e.base);
                fuzzy_sum += e.fuzzy_penalty;
                specs.push((e.base.as_str(), e.tone));
            }
            let top_freq = self.top_user_freq_candidate(user_cache, &qstring);
            let ov = if self.use_dynamic_frequency {
                top_freq.or_else(|| user_cache.overrides.get(&qstring).map(|s| s.as_str()))
            } else {
                None
            };
            let hits = self.query_cantonese_span(
                &qstring,
                &specs,
                span,
                None,
                lexicon,
                user_cache,
                if span == 1 { 256 } else { 32 },
            );
            let is_exact = fuzzy_sum == 0.0;
            for (text, log_prob, _, src_q) in hits {
                let (use_count, last_seq) =
                    self.candidate_freq_stats(user_cache, &qstring, &text);
                let boost = if self.use_dynamic_frequency
                    && ov.map(|s| s == text.as_str()).unwrap_or(false)
                {
                    USER_OVERRIDE_BONUS
                } else {
                    0.0
                };
                local.push((
                    CantoneseCandidateChoice {
                        text,
                        entry_idx: eidx,
                        raw_start,
                        raw_end,
                        start_slot,
                        span_len: span,
                        qstring: qstring.clone(),
                        delete_qstring: src_q,
                        is_punctuation: false,
                        score: log_prob + fuzzy_sum + boost,
                    },
                    use_count,
                    is_exact,
                    last_seq,
                ));
            }
        }

        if self.use_dynamic_frequency {
            local.sort_by(|a, b| {
                (b.1 > 0)
                    .cmp(&(a.1 > 0))
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| b.3.cmp(&a.3))
                    .then_with(|| {
                        b.0.score
                            .partial_cmp(&a.0.score)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.0.text.cmp(&b.0.text))
            });
        } else {
            local.sort_by(|a, b| {
                b.0.score
                    .partial_cmp(&a.0.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.0.text.cmp(&b.0.text))
            });
        }

        for (item, _, _, _) in local {
            if seen_texts.insert(item.text.clone()) {
                out.push(item);
            }
        }
    }

    /// Pins a chosen Cantonese candidate, learns override + bigram delta, and re-decodes.
    pub fn apply_candidate_choice(
        &mut self,
        choice: &CantoneseCandidateChoice,
        move_cursor_after: bool,
        lexicon: &LexiconStore,
        user_cache: &mut UserLearningCache,
    ) {
        self.mark_anchor = None;
        if let Some(CantoneseEntry::Literal { text, .. }) = self.entries.get_mut(choice.entry_idx) {
            *text = choice.text.clone();
            self.redecode(lexicon, user_cache);
            if move_cursor_after {
                self.cursor = (choice.start_slot + 1).min(self.total_slots);
            }
            return;
        }
        self.pins.retain(|p| {
            p.entry_idx != choice.entry_idx
                || p.raw_end <= choice.raw_start
                || p.raw_start >= choice.raw_end
        });
        self.pins.push(CantonesePin {
            entry_idx: choice.entry_idx,
            raw_start: choice.raw_start,
            raw_end: choice.raw_end,
            text: choice.text.clone(),
        });

        if self.use_dynamic_frequency
            && !choice.qstring.is_empty()
            && !user_cache.candidate_freqs.contains_key(&choice.qstring)
        {
            user_cache
                .overrides
                .insert(choice.qstring.clone(), choice.text.clone());
            user_cache
                .dirty_overrides
                .push((choice.qstring.clone(), choice.text.clone()));
        }

        self.redecode(lexicon, user_cache);

        if choice.qstring.starts_with(CANTONESE_KEY_PREFIX) {
            if let Some(prev_seg) = self.segments.iter().find(|s| {
                s.end_slot == choice.start_slot
                    && !s.is_literal
                    && !s.is_incomplete
                    && s.qstring.starts_with(CANTONESE_KEY_PREFIX)
            }) {
                let key = (
                    prev_seg.text.clone(),
                    choice.qstring.clone(),
                    choice.text.clone(),
                );
                let learned_prob = -0.15f32;
                user_cache.bigrams.insert(key.clone(), learned_prob);
                user_cache
                    .dirty_bigrams
                    .push((key.0, key.1, key.2, learned_prob));
            }
        }

        if move_cursor_after {
            self.cursor = self
                .slot_at_entry_byte(choice.entry_idx, choice.raw_end)
                .min(self.total_slots);
        }
    }

    /// Computes combined UTF-16 composition string, UTF-16 cursor offset, and solid underline ranges.
    pub fn build_utf16_view(&self) -> (String, usize, Vec<(usize, usize)>) {
        let mut slot_utf16 = vec![0usize; self.total_slots + 1];
        let mut full = String::new();
        let mut cur_u16 = 0usize;
        let mut seg_u16_ranges: Vec<(usize, usize, bool)> = Vec::with_capacity(self.segments.len());

        for seg in &self.segments {
            let start_u16 = cur_u16;
            let seg_len_u16: usize = seg.text.encode_utf16().count();
            let seg_slots = (seg.end_slot - seg.start_slot).max(1);
            let seg_chars: Vec<char> = seg.text.chars().collect();
            if !seg.is_incomplete && seg_chars.len() == seg_slots {
                let mut acc = start_u16;
                for (i, ch) in seg_chars.iter().enumerate() {
                    slot_utf16[seg.start_slot + i] = acc;
                    acc += ch.len_utf16();
                }
                slot_utf16[seg.end_slot] = acc;
            } else {
                for s in seg.start_slot..seg.end_slot {
                    slot_utf16[s] = start_u16;
                }
                slot_utf16[seg.end_slot] = start_u16 + seg_len_u16;
            }
            full.push_str(&seg.text);
            cur_u16 += seg_len_u16;
            seg_u16_ranges.push((start_u16, seg_len_u16, seg.is_incomplete));
        }

        let cursor_u16 = slot_utf16[self.cursor.min(self.total_slots)];
        let mut highlights = Vec::new();
        if let Some(anchor) = self.mark_anchor {
            let lo = anchor.min(self.cursor).min(self.total_slots);
            let hi = anchor.max(self.cursor).min(self.total_slots);
            let u0 = slot_utf16[lo];
            let u1 = slot_utf16[hi];
            if u1 > u0 {
                highlights.push((u0, u1 - u0));
            }
        }
        if highlights.is_empty() && !self.pins.is_empty() && self.cursor >= self.total_slots {
            let (_, target_slot) = self.candidate_anchor();
            if let Some((idx, _)) = self
                .segments
                .iter()
                .enumerate()
                .find(|(_, s)| target_slot >= s.start_slot && target_slot < s.end_slot)
            {
                let (start, len, _) = seg_u16_ranges[idx];
                if len > 0 {
                    highlights.push((start, len));
                }
            }
        }
        if highlights.is_empty() {
            for &(start, len, is_inc) in &seg_u16_ranges {
                if is_inc && len > 0 {
                    highlights.push((start, len));
                }
            }
        }
        if highlights.is_empty() {
            for &(start, len, _) in &seg_u16_ranges {
                if len == 0 {
                    continue;
                }
                let end = start + len;
                if (cursor_u16 >= start && cursor_u16 < end)
                    || (cursor_u16 == cur_u16 && end == cur_u16)
                {
                    highlights.push((start, len));
                    break;
                }
            }
        }
        (full, cursor_u16, highlights)
    }

    // --- Internal slot <-> entry/raw-byte mapping helpers ---

    fn locate_slot(&self, slot_idx: usize) -> Option<(usize, usize, usize, bool)> {
        for seg in &self.segments {
            if slot_idx >= seg.start_slot && slot_idx < seg.end_slot {
                if seg.is_literal {
                    return Some((seg.entry_idx, 0, 0, true));
                }
                let rel = slot_idx - seg.start_slot;
                let (rs, re) = seg
                    .slot_raw_spans
                    .get(rel)
                    .copied()
                    .unwrap_or((seg.raw_start, seg.raw_end));
                return Some((seg.entry_idx, rs, re, false));
            }
        }
        None
    }

    fn cursor_phonetic_insert_point(&self) -> Option<(usize, usize)> {
        if let Some((eidx, rs, _, false)) = self.locate_slot(self.cursor) {
            return Some((eidx, rs));
        }
        if self.cursor > 0 {
            if let Some((eidx, _, re, false)) = self.locate_slot(self.cursor - 1) {
                return Some((eidx, re));
            }
        }
        None
    }

    fn entry_index_at_slot(&self, slot_idx: usize) -> Option<usize> {
        self.segments
            .iter()
            .find(|s| slot_idx >= s.start_slot && slot_idx < s.end_slot)
            .map(|s| s.entry_idx)
    }

    fn slot_at_entry_byte(&self, eidx: usize, byte_pos: usize) -> usize {
        for seg in &self.segments {
            if seg.entry_idx != eidx {
                continue;
            }
            if byte_pos <= seg.raw_start {
                return seg.start_slot;
            }
            if byte_pos >= seg.raw_end {
                continue;
            }
            for (i, &(rs, re)) in seg.slot_raw_spans.iter().enumerate() {
                if byte_pos <= rs {
                    return seg.start_slot + i;
                }
                if byte_pos <= re {
                    return seg.start_slot + i + 1;
                }
            }
            return seg.end_slot;
        }
        self.segments
            .iter()
            .rfind(|s| s.entry_idx <= eidx)
            .map(|s| s.end_slot)
            .unwrap_or(self.total_slots)
    }

    fn split_entry_at_cursor_for_literal(&mut self) -> usize {
        let Some((eidx, rs, _, is_lit)) = self.locate_slot(self.cursor) else {
            return self.entries.len();
        };
        if is_lit || rs == 0 {
            return eidx;
        }
        if let Some(CantoneseEntry::Phonetic(run)) = self.entries.get_mut(eidx) {
            if rs < run.len() {
                let tail = run.split_off(rs);
                self.entries.insert(eidx + 1, CantoneseEntry::Phonetic(tail));
                self.pins.retain_mut(|p| {
                    if p.entry_idx > eidx {
                        p.entry_idx += 1;
                        true
                    } else if p.entry_idx == eidx {
                        if p.raw_end <= rs {
                            true
                        } else if p.raw_start >= rs {
                            p.entry_idx += 1;
                            p.raw_start -= rs;
                            p.raw_end -= rs;
                            true
                        } else {
                            false
                        }
                    } else {
                        true
                    }
                });
                let mut next_breaks = HashSet::new();
                for &(ei, b) in &self.forced_breaks {
                    if ei > eidx {
                        next_breaks.insert((ei + 1, b));
                    } else if ei == eidx {
                        if b < rs {
                            next_breaks.insert((ei, b));
                        } else if b > rs {
                            next_breaks.insert((ei + 1, b - rs));
                        }
                    } else {
                        next_breaks.insert((ei, b));
                    }
                }
                self.forced_breaks = next_breaks;
                return eidx + 1;
            }
        }
        eidx + 1
    }

    fn shift_entry_indices_insert(&mut self, inserted_at: usize) {
        for p in &mut self.pins {
            if p.entry_idx >= inserted_at {
                p.entry_idx += 1;
            }
        }
        self.forced_breaks = self
            .forced_breaks
            .iter()
            .map(|&(ei, b)| (if ei >= inserted_at { ei + 1 } else { ei }, b))
            .collect();
    }

    fn shift_entry_indices_remove(&mut self, removed_at: usize) {
        self.pins.retain_mut(|p| {
            if p.entry_idx == removed_at {
                false
            } else {
                if p.entry_idx > removed_at {
                    p.entry_idx -= 1;
                }
                true
            }
        });
        self.forced_breaks = self
            .forced_breaks
            .iter()
            .filter_map(|&(ei, b)| {
                if ei == removed_at {
                    None
                } else if ei > removed_at {
                    Some((ei - 1, b))
                } else {
                    Some((ei, b))
                }
            })
            .collect();
    }

    fn shift_pins_and_breaks_in_entry_insert(&mut self, eidx: usize, bp: usize, delta: usize) {
        self.pins.retain_mut(|p| {
            if p.entry_idx != eidx {
                return true;
            }
            if bp <= p.raw_start {
                p.raw_start += delta;
                p.raw_end += delta;
                true
            } else if bp >= p.raw_end {
                true
            } else {
                false
            }
        });
        self.forced_breaks = self
            .forced_breaks
            .iter()
            .map(|&(ei, b)| {
                if ei == eidx && b > bp {
                    (ei, b + delta)
                } else {
                    (ei, b)
                }
            })
            .collect();
    }

    fn shift_pins_and_breaks_in_entry_delete(&mut self, eidx: usize, s: usize, e: usize) {
        let len = e - s;
        self.pins.retain_mut(|p| {
            if p.entry_idx != eidx {
                return true;
            }
            if e <= p.raw_start {
                p.raw_start -= len;
                p.raw_end -= len;
                true
            } else if s >= p.raw_end {
                true
            } else {
                false
            }
        });
        self.forced_breaks = self
            .forced_breaks
            .iter()
            .filter_map(|&(ei, b)| {
                if ei != eidx {
                    Some((ei, b))
                } else if b <= s {
                    Some((ei, b))
                } else if b >= e {
                    Some((ei, b - len))
                } else {
                    None
                }
            })
            .collect();
    }

    fn enforce_overflow(
        &mut self,
        lexicon: &LexiconStore,
        user_cache: &UserLearningCache,
    ) -> String {
        let mut overflow = String::new();
        while self.total_slots > self.max_buffer_len && !self.segments.is_empty() {
            let first = self.segments[0].clone();
            let drop_slots = (first.end_slot - first.start_slot).max(1);
            overflow.push_str(&first.text);
            if first.is_literal {
                self.entries.remove(first.entry_idx);
                self.shift_entry_indices_remove(first.entry_idx);
            } else {
                let mut empty_after = false;
                let mut dropped_bytes = 0usize;
                if let Some(CantoneseEntry::Phonetic(run)) = self.entries.get_mut(first.entry_idx) {
                    let mut drop_bytes = first.raw_end.min(run.len());
                    run.drain(0..drop_bytes);
                    while run.starts_with('\'') {
                        run.remove(0);
                        drop_bytes += 1;
                    }
                    dropped_bytes = drop_bytes;
                    empty_after = run.is_empty();
                }
                if dropped_bytes > 0 {
                    self.shift_pins_and_breaks_in_entry_delete(first.entry_idx, 0, dropped_bytes);
                }
                if empty_after {
                    self.entries.remove(first.entry_idx);
                    self.shift_entry_indices_remove(first.entry_idx);
                }
            }
            self.cursor = self.cursor.saturating_sub(drop_slots);
            self.redecode(lexicon, user_cache);
        }
        overflow
    }
}

fn lookup_cantonese_transition(
    prev_text: &str,
    prev_backoff: f32,
    curr_qstring: &str,
    curr_text: &str,
    curr_unigram_prob: f32,
    lexicon: &LexiconStore,
    user_cache: &UserLearningCache,
) -> f32 {
    if let Some(&bi) = user_cache.bigrams.get(&(
        prev_text.to_string(),
        curr_qstring.to_string(),
        curr_text.to_string(),
    )) {
        return bi;
    }
    if let Some(bi) = lexicon.find_bigram(prev_text, curr_qstring, curr_text) {
        return bi;
    }
    prev_backoff + curr_unigram_prob
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::klm::{build_klm_bytes, KlmBuildInput};
    use std::collections::BTreeMap;

    #[test]
    fn test_all_four_cantonese_schemes_and_yale_low_h() {
        // Yale low-register `-h`
        let yaht = parse_cantonese_syllable(CantoneseScheme::Yale, "yaht");
        assert_eq!(yaht.len(), 1);
        assert_eq!(yaht[0].jyutping_base, "jat");
        assert_eq!(yaht[0].tone, ToneFilter::LowRegister);

        let mh = parse_cantonese_syllable(CantoneseScheme::Yale, "mh");
        assert_eq!(mh[0].jyutping_base, "m");
        assert_eq!(mh[0].tone, ToneFilter::LowRegister);

        let leuhng = parse_cantonese_syllable(CantoneseScheme::Yale, "leuhng");
        assert_eq!(leuhng[0].jyutping_base, "loeng");
        assert_eq!(leuhng[0].tone, ToneFilter::LowRegister);

        let haih = parse_cantonese_syllable(CantoneseScheme::Yale, "haih");
        assert_eq!(haih[0].jyutping_base, "hai");
        assert_eq!(haih[0].tone, ToneFilter::LowRegister);

        let yuht = parse_cantonese_syllable(CantoneseScheme::Yale, "yuht");
        assert_eq!(yuht[0].jyutping_base, "jyut");
        assert_eq!(yuht[0].tone, ToneFilter::LowRegister);

        let keuih = parse_cantonese_syllable(CantoneseScheme::Yale, "keuih");
        assert_eq!(keuih[0].jyutping_base, "keoi");
        assert_eq!(keuih[0].tone, ToneFilter::LowRegister);

        // Yale open `a` -> `aa`, `j` -> `z`, `ch` -> `c`, `y` -> `j`
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::Yale, "ba")[0].jyutping_base,
            "baa"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::Yale, "jeung")[0].jyutping_base,
            "zoeng"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::Yale, "cheut")[0].jyutping_base,
            "ceot"
        );

        // Contradictory Yale low-h + high tone 1 must be rejected
        assert!(parse_cantonese_syllable(CantoneseScheme::Yale, "yaht1").is_empty());
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::Yale, "yaht6")[0].tone,
            ToneFilter::Exact(6)
        );

        // Jyutping
        let jp = parse_cantonese_syllable(CantoneseScheme::Jyutping, "hoeng1");
        assert_eq!(jp[0].jyutping_base, "hoeng");
        assert_eq!(jp[0].tone, ToneFilter::Exact(1));

        // Sidney Lau
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::SidneyLau, "ngoh")[0].jyutping_base,
            "ngo"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::SidneyLau, "ngoh")[0].tone,
            ToneFilter::Any
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::SidneyLau, "yuet")[0].jyutping_base,
            "jyut"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::SidneyLau, "booi")[0].jyutping_base,
            "bui"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::SidneyLau, "sui")[0].jyutping_base,
            "seoi"
        );

        // EduHK / ILE
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::EduHK, "dzoeng")[0].jyutping_base,
            "zoeng"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::EduHK, "tsoet7")[0],
            ParsedCantoneseSyllable {
                jyutping_base: "ceot".to_string(),
                tone: ToneFilter::Exact(1),
            }
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::EduHK, "koey")[0].jyutping_base,
            "keoi"
        );
        assert_eq!(
            parse_cantonese_syllable(CantoneseScheme::EduHK, "jyt9")[0],
            ParsedCantoneseSyllable {
                jyutping_base: "jyut".to_string(),
                tone: ToneFilter::Exact(6),
            }
        );
    }

    #[test]
    fn test_yale_diacritic_and_ascii_formatting() {
        assert_eq!(jyutping_to_yale_diacritic("hoeng1"), "hēung");
        assert_eq!(jyutping_to_yale_ascii("hoeng1"), "heung1");
        assert_eq!(jyutping_to_yale_diacritic("gong2"), "góng");
        assert_eq!(jyutping_to_yale_diacritic("ngo5"), "ngóh");
        assert_eq!(jyutping_to_yale_ascii("ngo5"), "ngoh5");
        assert_eq!(jyutping_to_yale_diacritic("hai6"), "haih");
        assert_eq!(jyutping_to_yale_ascii("hai6"), "haih6");
        assert_eq!(jyutping_to_yale_diacritic("jyut6"), "yuht");
        assert_eq!(jyutping_to_yale_diacritic("jat6"), "yaht");
        assert_eq!(jyutping_to_yale_diacritic("m4"), "m\u{0300}h");
        assert_eq!(jyutping_to_yale_ascii("m4"), "mh4");
    }

    #[test]
    fn test_user_cantonese_qstring_roundtrip() {
        let q1 = parse_user_cantonese_qstring("粵:m,goi,saai", 3, true).unwrap();
        assert_eq!(q1, "@C:m-goi-saai");
        assert_eq!(
            cantonese_qstring_to_user_reading(&q1).as_deref(),
            Some("粵:m,goi,saai")
        );
        let q2 = parse_user_cantonese_qstring("heung,gong", 2, true).unwrap();
        assert_eq!(q2, "@C:hoeng-gong");
        let q3 = parse_user_cantonese_qstring("yale:ngoh,haih", 2, true).unwrap();
        assert_eq!(q3, "@C:ngo-hai");
        // Initial abbreviation (`@CA:`) round-trip for 2-letter and 3-letter exclusions
        assert_eq!(
            cantonese_qstring_to_user_reading("@CA:hk").as_deref(),
            Some("粵簡:hk")
        );
        assert_eq!(
            parse_user_cantonese_qstring("粵簡:hk", 2, true).as_deref(),
            Some("@CA:hk")
        );
        assert_eq!(
            cantonese_qstring_to_user_reading("@CA:mgs").as_deref(),
            Some("粵簡:mgs")
        );
        assert_eq!(
            parse_user_cantonese_qstring("粵簡:mgs", 0, false).as_deref(),
            Some("@CA:mgs")
        );
        assert!(parse_user_cantonese_qstring("ㄘㄜˋ,ㄕˋ", 2, true).is_none());
    }

    fn build_mini_cantonese_store() -> LexiconStore {
        let mut unigrams = BTreeMap::new();
        unigrams.insert("@C:ngo".to_string(), vec![("我".to_string(), -1.5, -0.2)]);
        unigrams.insert("@C:hai".to_string(), vec![("係".to_string(), -1.6, -0.2)]);
        unigrams.insert("@C:nei".to_string(), vec![("你".to_string(), -1.5, -0.2)]);
        unigrams.insert("@C:hoeng".to_string(), vec![("香".to_string(), -2.0, -0.2)]);
        unigrams.insert("@C:gong".to_string(), vec![("港".to_string(), -2.0, -0.2), ("講".to_string(), -2.2, -0.2)]);
        unigrams.insert("@C:jan".to_string(), vec![("人".to_string(), -1.8, -0.2)]);
        unigrams.insert("@C:m".to_string(), vec![("唔".to_string(), -1.7, -0.2)]);
        unigrams.insert("@C:goi".to_string(), vec![("該".to_string(), -2.3, -0.2)]);
        unigrams.insert("@C:saai".to_string(), vec![("晒".to_string(), -2.4, -0.2)]);
        unigrams.insert("@C:jat".to_string(), vec![("一".to_string(), -1.4, -0.2), ("日".to_string(), -2.1, -0.2)]);
        unigrams.insert("@C:loeng".to_string(), vec![("兩".to_string(), -2.0, -0.2)]);
        unigrams.insert("@C:go".to_string(), vec![("個".to_string(), -1.8, -0.2)]);
        unigrams.insert("@C:keoi".to_string(), vec![("佢".to_string(), -0.5, -0.2), ("區".to_string(), -1.5, -0.2)]);
        unigrams.insert("@C:geoi".to_string(), vec![("句".to_string(), -0.6, -0.2), ("居".to_string(), -0.9, -0.2)]);

        unigrams.insert("@C:ngo-hai".to_string(), vec![("我係".to_string(), -1.1, -0.1)]);
        unigrams.insert("@C:hoeng-gong".to_string(), vec![("香港".to_string(), -1.0, -0.1)]);
        unigrams.insert("@C:hoeng-gong-jan".to_string(), vec![("香港人".to_string(), -0.9, -0.1)]);
        unigrams.insert("@C:m-goi-saai".to_string(), vec![("唔該晒".to_string(), -0.9, -0.1)]);
        unigrams.insert("@C:gwong-dung-waa".to_string(), vec![("廣東話".to_string(), -0.9, -0.1)]);
        unigrams.insert("@C:loeng-go".to_string(), vec![("兩個".to_string(), -1.2, -0.1)]);
        // 4-syllable idiom whose 3-syllable prefix `@C:gung-hei-faat` is intentionally absent,
        // plus fuzzy neighbor syllables to verify BFS exact priority over fuzzy branches.
        unigrams.insert("@C:gung".to_string(), vec![("公".to_string(), -1.6, -0.2), ("恭".to_string(), -2.4, -0.2)]);
        unigrams.insert("@C:gun".to_string(), vec![("官".to_string(), -1.7, -0.2)]);
        unigrams.insert("@C:hei".to_string(), vec![("起".to_string(), -1.5, -0.2), ("喜".to_string(), -2.3, -0.2)]);
        unigrams.insert("@C:faat".to_string(), vec![("發".to_string(), -1.8, -0.2)]);
        unigrams.insert("@C:faak".to_string(), vec![("發".to_string(), -2.5, -0.2)]);
        unigrams.insert("@C:coi".to_string(), vec![("才".to_string(), -1.7, -0.2), ("財".to_string(), -2.2, -0.2)]);
        unigrams.insert("@C:gung-hei-faat-coi".to_string(), vec![("恭喜發財".to_string(), -0.9, -0.1)]);
        unigrams.insert("@C:maa".to_string(), vec![("媽".to_string(), -1.2, -0.2)]);
        unigrams.insert("@C:aa".to_string(), vec![("吖".to_string(), -1.9, -0.2), ("阿".to_string(), -1.8, -0.2)]);
        unigrams.insert("@C:baa".to_string(), vec![("爸".to_string(), -2.0, -0.2)]);
        unigrams.insert("@C:aa-baa".to_string(), vec![("阿爸".to_string(), -1.1, -0.1)]);
        // `@CP:` exact phrase-tone delta entry (`阿爸` = `aa3 baa4`) while `@CR:爸` only lists `baa1`
        unigrams.insert("@CP:aa-baa".to_string(), vec![("阿爸:34".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:阿".to_string(), vec![("aa3".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:爸".to_string(), vec![("baa1".to_string(), 0.0, 0.0)]);

        unigrams.insert("@CT:jat1".to_string(), vec![("一".to_string(), -1.4, -0.2)]);
        unigrams.insert("@CT:jat6".to_string(), vec![("日".to_string(), -2.1, -0.2), ("逸".to_string(), -3.0, -0.2)]);
        unigrams.insert("@CT:m4".to_string(), vec![("唔".to_string(), -1.7, -0.2)]);
        unigrams.insert("@CT:loeng5".to_string(), vec![("兩".to_string(), -2.0, -0.2)]);

        unigrams.insert("@CA:mgs".to_string(), vec![("唔該晒".to_string(), -1.0, -0.1)]);
        unigrams.insert("@CA:gdw".to_string(), vec![("廣東話".to_string(), -1.0, -0.1)]);
        unigrams.insert("@CA:zhj".to_string(), vec![("張學友".to_string(), -1.0, -0.1)]);

        unigrams.insert("@CR:一".to_string(), vec![("jat1".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:日".to_string(), vec![("jat6".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:我".to_string(), vec![("ngo5".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:係".to_string(), vec![("hai6".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:唔".to_string(), vec![("m4".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:兩".to_string(), vec![("loeng5".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:香".to_string(), vec![("hoeng1".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:港".to_string(), vec![("gong2".to_string(), 0.0, 0.0)]);
        unigrams.insert("@CR:人".to_string(), vec![("jan4".to_string(), 0.0, 0.0)]);

        let bytes = build_klm_bytes(&KlmBuildInput {
            version: "test-canto".to_string(),
            unigrams,
            bigrams: vec![("我係".to_string(), "@C:hoeng-gong-jan".to_string(), "香港人".to_string(), -0.3)],
            bpmf_fwd: BTreeMap::new(),
            bpmf_rev: BTreeMap::new(),
            assoc: BTreeMap::new(),
            tc2sc_stage0: BTreeMap::new(),
            tc2sc_stage1: BTreeMap::new(),
            system_cins: Vec::new(),
            canned_messages_xml: String::new(),
        })
        .unwrap();
        LexiconStore::from_owned_bytes(bytes).unwrap()
    }

    #[test]
    fn test_smart_cantonese_yale_continuous_viterbi_fuzzy_and_abbrev() {
        let store = build_mini_cantonese_store();
        let cache = UserLearningCache::default();
        let mut comp = SmartCantoneseComposer::default(); // Yale + fuzzy + abbrev

        // Continuous sentence in Yale (toneless + low-h)
        for ch in "ngohaiheunggongyan".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "我係香港人");

        // Yale low-register `-h` separates `yaht` (日) from `yat` (一)
        comp.clear();
        for ch in "yat".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "一");

        comp.clear();
        for ch in "yaht".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "日");

        // Initial abbreviations (`mgs`, `gdw`, Yale `jhy` -> `張學友`)
        for (seq, expected) in [("mgs", "唔該晒"), ("gdw", "廣東話"), ("jhy", "張學友")] {
            comp.clear();
            for ch in seq.chars() {
                comp.insert_key_char(ch, &store, &cache);
            }
            assert_eq!(comp.full_text(), expected, "abbrev {seq}");
        }

        // HK lazy sound fuzzy (`lei` -> `你`)
        comp.clear();
        for ch in "lei".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "你");

        // `Shift+Arrow` phrase marking + `Ctrl+3` quick phrase
        comp.clear();
        for ch in "ngohaiheunggongyan".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        let qp = comp.quick_phrase_before_cursor(3, &store).expect("last 3 chars");
        assert_eq!(qp, ("@C:hoeng-gong-jan".to_string(), "香港人".to_string()));

        // 4-syllable idiom without 3-syllable prefix (`gungheifaatchoi` -> `恭喜發財`) + candidate list
        comp.clear();
        for ch in "gungheifaatchoi".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "恭喜發財");
        comp.move_home();
        let cands4 = comp.collect_candidates(&store, &cache);
        assert!(
            cands4.iter().any(|c| c.text == "恭喜發財" && c.span_len == 4),
            "4-syllable exact idiom must appear in candidate list"
        );

        // 4-syllable user-saved (`Ctrl+4`) phrase whose 3-char prefix is absent from system lexicon
        let mut user_cache = UserLearningCache::default();
        user_cache.unigrams.insert(
            "@C:ngo-hai-loeng-go".to_string(),
            vec![("我係兩個".to_string(), -0.4, -0.1)],
        );
        comp.clear();
        for ch in "ngohaileuhnggo".chars() {
            comp.insert_key_char(ch, &store, &user_cache);
        }
        assert_eq!(comp.full_text(), "我係兩個");

        // 1. Forced `Tab` break strictly inside `maa` (`m | aa`) must reject single-syllable `maa -> 媽`.
        comp.clear();
        for ch in "maa".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "媽");
        comp.forced_breaks.insert((0, 1));
        comp.redecode(&store, &cache);
        assert_eq!(comp.full_text(), "唔阿");
        comp.move_home();
        let maa_cands = comp.collect_candidates(&store, &cache);
        assert!(
            !maa_cands.iter().any(|c| c.text == "媽"),
            "Forced break at byte 1 must also block `maa -> 媽` in candidate list"
        );

        // 1b. Trailing incomplete-prefix edge (`2c`) must also respect interior forced breaks:
        //     `m | h` (Yale) -> `唔h` and `m | a` (Jyutping) -> `唔a` (never merging across the break).
        comp.clear();
        comp.set_config(CantoneseScheme::Yale, true, true, 15, false);
        for ch in "mh".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        comp.forced_breaks.insert((0, 1));
        comp.redecode(&store, &cache);
        assert_eq!(comp.full_text(), "唔h");

        comp.clear();
        comp.set_config(CantoneseScheme::Jyutping, true, true, 15, false);
        for ch in "ma".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        comp.forced_breaks.insert((0, 1));
        comp.redecode(&store, &cache);
        assert_eq!(comp.full_text(), "唔a");

        // 2. `@CP:` phrase-tone delta matches `阿爸` on `aa3baa4` (Jyutping) & `abaah` (Yale)
        //    even though `@CR:爸` only lists `baa1`.
        comp.clear();
        comp.set_config(CantoneseScheme::Jyutping, true, true, 15, false);
        for ch in "aa3baa4".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "阿爸");
        comp.clear();
        comp.set_config(CantoneseScheme::Yale, true, true, 15, false);
        for ch in "abaah".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "阿爸");

        // 3. User-saved `@CA:` abbreviation (`粵簡:mh -> 唔好`) surfaces in Jyutping decoder & candidates.
        let mut ab_cache = UserLearningCache::default();
        ab_cache.unigrams.insert(
            "@CA:mh".to_string(),
            vec![("唔好".to_string(), -0.001, 0.0)],
        );
        comp.clear();
        comp.set_config(CantoneseScheme::Jyutping, true, true, 15, false);
        for ch in "mh".chars() {
            comp.insert_key_char(ch, &store, &ab_cache);
        }
        assert_eq!(comp.full_text(), "唔好");
        let mh_cands = comp.collect_candidates(&store, &ab_cache);
        assert!(mh_cands.iter().any(|c| c.text == "唔好" && c.qstring == "@CA:mh"));

        // 4. Exact-tone `@CT:` user phrases and exclusions (`粵調:jat6`).
        let mut ct_cache = UserLearningCache::default();
        ct_cache.unigrams.insert(
            "@CT:jat6".to_string(),
            vec![("晵".to_string(), -0.001, 0.0)],
        );
        ct_cache
            .exclusions
            .insert(("@CT:jat6".to_string(), "日".to_string()));
        comp.clear();
        comp.set_config(CantoneseScheme::Jyutping, true, true, 15, false);
        for ch in "jat6".chars() {
            comp.insert_key_char(ch, &store, &ct_cache);
        }
        assert_eq!(comp.full_text(), "晵");
        let jat6_cands = comp.collect_candidates(&store, &ct_cache);
        let q_cand = jat6_cands
            .iter()
            .find(|c| c.text == "晵")
            .expect("user @CT:jat6 candidate present");
        assert_eq!(q_cand.qstring, "@C:jat");
        assert_eq!(q_cand.delete_qstring.as_deref(), Some("@CT:jat6"));
        assert!(!jat6_cands.iter().any(|c| c.text == "日"));
    }

    #[test]
    fn test_sidney_lau_eduhk_extensions_and_raw_ascii_punct_helpers() {
        // Sidney Lau `sh` -> `s` and `ts` -> `c`
        let sh = parse_cantonese_syllable(CantoneseScheme::SidneyLau, "shing");
        assert!(sh.iter().any(|p| p.jyutping_base == "sing"), "Sidney Lau shing -> sing: {sh:?}");
        let ts = parse_cantonese_syllable(CantoneseScheme::SidneyLau, "tsin");
        assert!(ts.iter().any(|p| p.jyutping_base == "cin"), "Sidney Lau tsin -> cin: {ts:?}");

        // EduHK `z` alias + bare `y` / `yu` / `yue` / `yun` / `yut`
        let ez = parse_cantonese_syllable(CantoneseScheme::EduHK, "zan");
        assert!(ez.iter().any(|p| p.jyutping_base == "zan"), "EduHK zan -> zan: {ez:?}");
        for (inp, expect) in [
            ("y", "jyu"),
            ("yu", "jyu"),
            ("yue", "jyu"),
            ("yun", "jyun"),
            ("yuen", "jyun"),
            ("yut", "jyut"),
            ("yuet", "jyut"),
        ] {
            let p = parse_cantonese_syllable(CantoneseScheme::EduHK, inp);
            assert!(
                p.iter().any(|x| x.jyutping_base == expect),
                "EduHK '{inp}' should parse as '{expect}', got {p:?}"
            );
        }

        // Scheme-formatted single-syllable conversion for Phrase Editor & Reverse Lookup
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::Yale, "zan1", false), "jan");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::Jyutping, "zan1", false), "zan");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "ho2", false), "hoh");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::EduHK, "zan1", false), "dzan");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::EduHK, "zyu1", false), "dzy");
        assert!(format_reverse_lookup_for_scheme(CantoneseScheme::SidneyLau, &["ho2"]).contains("hoh2"));
        assert!(format_reverse_lookup_for_scheme(CantoneseScheme::EduHK, &["zan1"]).contains("dzan1"));

        // Raw ASCII text and punctuation candidate cycling
        let store = build_mini_cantonese_store();
        let mut cache = UserLearningCache::default();
        let mut comp = SmartCantoneseComposer::new(CantoneseScheme::Yale, true, true, 15, false);
        for ch in "heunggong".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        comp.insert_literal_slot(
            "_punctuation_,".to_string(),
            "，".to_string(),
            ",".to_string(),
            true,
            &store,
            &cache,
        );
        assert_eq!(comp.raw_ascii_text(), "heunggong,");
        assert!(!comp.is_cursor_before_end());
        assert!(comp.move_left(false));
        assert!(comp.is_cursor_before_end());

        // Move back to end over the punctuation literal and verify candidates include `，` and `、`
        comp.move_right(false);
        let p_cands = comp.collect_candidates(&store, &cache);
        assert!(p_cands.iter().all(|c| c.is_punctuation && c.qstring.is_empty()));
        assert!(p_cands.iter().any(|c| c.text == "，"));
        assert!(p_cands.iter().any(|c| c.text == "、"));
        if let Some(alt) = p_cands.iter().find(|c| c.text == "、").cloned() {
            comp.apply_candidate_choice(&alt, false, &store, &mut cache);
            assert!(comp.full_text().ends_with('、'));
        }
        // Selecting `……` after `。` and re-opening candidates still surfaces sibling alternatives (`。`, `.`, `⋯`)
        comp.insert_literal_slot(
            "_punctuation_>".to_string(),
            "。".to_string(),
            ".".to_string(),
            true,
            &store,
            &cache,
        );
        let dot_cands = comp.collect_candidates(&store, &cache);
        let ellipsis_choice = dot_cands
            .iter()
            .find(|c| c.text == "……")
            .expect("period alternatives should include ……")
            .clone();
        comp.apply_candidate_choice(&ellipsis_choice, false, &store, &mut cache);
        assert!(comp.full_text().ends_with("……"));
        let reopened = comp.collect_candidates(&store, &cache);
        assert_eq!(reopened[0].text, "……");
        assert!(reopened.iter().any(|c| c.text == "。"), "re-opened …… must still offer 。");
        assert!(reopened.iter().any(|c| c.text == "⋯"), "re-opened …… must still offer ⋯");
    }

    #[test]
    fn test_authentic_sidney_lau_and_all_syllable_four_scheme_bijection() {
        // Authentic Sidney Lau `kui` -> `keoi` (佢), `gui` -> `geoi` (句/居), `gooi` -> `gui` (攰), `wooi` -> `wui` (會)
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "keoi5", true), "kui5");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "geoi3", true), "gui3");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "gui6", true), "gooi6");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "wui6", true), "wooi6");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "bun2", true), "boon2");
        assert_eq!(jyutping_toned_to_scheme(CantoneseScheme::SidneyLau, "fu1", true), "foo1");

        let parsed_kui5 = parse_cantonese_syllable(CantoneseScheme::SidneyLau, "kui5");
        assert!(
            parsed_kui5.iter().any(|p| p.jyutping_base == "keoi" && p.tone == ToneFilter::Exact(5)),
            "Sidney Lau kui5 must parse to keoi5 (佢): {parsed_kui5:?}"
        );
        let parsed_gui3 = parse_cantonese_syllable(CantoneseScheme::SidneyLau, "gui3");
        assert!(
            parsed_gui3.iter().any(|p| p.jyutping_base == "geoi" && p.tone == ToneFilter::Exact(3)),
            "Sidney Lau gui3 must parse to geoi3 (句/據): {parsed_gui3:?}"
        );
        let parsed_gooi6 = parse_cantonese_syllable(CantoneseScheme::SidneyLau, "gooi6");
        assert!(
            parsed_gooi6.iter().any(|p| p.jyutping_base == "gui" && p.tone == ToneFilter::Exact(6)),
            "Sidney Lau gooi6 must parse to gui6 (攰): {parsed_gooi6:?}"
        );

        // End-to-end composer verification: typing `kui` in Sidney Lau decodes `佢` and `gui` decodes `句`/`居`
        let store = build_mini_cantonese_store();
        let cache = UserLearningCache::default();
        let mut comp = SmartCantoneseComposer::new(CantoneseScheme::SidneyLau, true, true, 15, false);
        for ch in "kui".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        assert_eq!(comp.full_text(), "佢", "Sidney Lau `kui` must decode 佢");
        comp.clear();
        for ch in "gui".chars() {
            comp.insert_key_char(ch, &store, &cache);
        }
        let gui_cands = comp.collect_candidates(&store, &cache);
        assert!(gui_cands.iter().any(|c| c.text == "句"), "Sidney Lau `gui` must offer 句");
        assert!(gui_cands.iter().any(|c| c.text == "居"), "Sidney Lau `gui` must offer 居");

        // Exhaustive 4-scheme bijection check across all canonical syllables in cooked `KeyKeyLexicon.klm`
        // (when present on disk) plus a comprehensive built-in fallback inventory covering every final class.
        let mut toned_syllables: Vec<String> = vec![
            "m4", "ng5", "aa1", "hoeng1", "gong2", "zan1", "hai6", "keoi5", "geoi3", "geoi1",
            "gui6", "wui6", "bui1", "bun2", "gun1", "mut6", "fu1", "jyu1", "jyun4", "jyut6",
            "zyu1", "cyu5", "syu1", "zeoi1", "ceoi1", "seoi2", "deoi3", "neoi5", "leoi5",
            "ceon1", "seon3", "ceot1", "seot6", "goet4", "gwo3", "kwaa1", "gwai3", "kwai1",
            "ngo5", "ngoi3", "nei5", "hou2", "ji1", "jing1", "jit6", "juk6", "jung6", "waa6",
            "wan4", "wat6", "bing1", "ping4", "ming4", "fung1", "dung1", "tung4", "nung4",
            "lung4", "gok3", "kok3", "hok6", "soeng2", "coeng4", "zoeng1", "joeng4", "loek6",
        ]
        .into_iter()
        .map(|s| s.to_string())
        .collect();

        let klm_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("build")
            .join("data")
            .join("Databases")
            .join("KeyKeyLexicon.klm");
        if klm_path.exists() {
            if let Ok(klm) = LexiconStore::open_mmap_lightweight(&klm_path) {
                let mut seen: HashSet<String> = toned_syllables.iter().cloned().collect();
                for k in klm.unigram_keys_with_prefix(CANTONESE_TONED_PREFIX) {
                    if let Some(syl) = k.strip_prefix(CANTONESE_TONED_PREFIX) {
                        if seen.insert(syl.to_string()) {
                            toned_syllables.push(syl.to_string());
                        }
                    }
                }
                assert!(
                    toned_syllables.len() >= 500,
                    "Expected >= 500 @CT:* toned syllables from cooked KeyKeyLexicon.klm, got {}",
                    toned_syllables.len()
                );
            }
        }

        let schemes = [
            CantoneseScheme::Yale,
            CantoneseScheme::Jyutping,
            CantoneseScheme::SidneyLau,
            CantoneseScheme::EduHK,
        ];
        let mut failures: Vec<String> = Vec::new();
        for syl in &toned_syllables {
            let Some((base, Some(tone))) = split_jyutping_syllable(syl) else {
                continue;
            };
            for &scheme in &schemes {
                let formatted = jyutping_toned_to_scheme(scheme, syl, true);
                let parsed = parse_cantonese_syllable(scheme, &formatted);
                if !parsed
                    .iter()
                    .any(|p| p.jyutping_base == base && p.tone == ToneFilter::Exact(tone))
                {
                    failures.push(format!(
                        "{scheme:?}: '{syl}' -> '{formatted}' -> {parsed:?}"
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "Bijection failures ({}):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn test_wave2a_all_scheme_prefixes_and_zero_initial_yu() {
        // A-10: Bare "c" in Yale & Sidney Lau (`ch...` initials) must be a valid Cantonese prefix.
        assert!(is_valid_cantonese_prefix(CantoneseScheme::Yale, "c"));
        assert!(is_valid_cantonese_prefix(CantoneseScheme::SidneyLau, "c"));
        assert!(is_valid_cantonese_prefix(CantoneseScheme::Yale, "ch"));
        assert!(is_valid_cantonese_prefix(CantoneseScheme::SidneyLau, "ch"));

        // A-15: Bare zero-initial "yu"/"yun"/"yut" are NOT canonical Jyutping bases so unprefixed
        // Yale `"yu,gwok"` resolves to `@C:jyu-gwok` (not nonexistent `@C:yu-gwok`).
        assert!(!is_valid_jyutping_base("yu"));
        assert!(!is_valid_jyutping_base("yun"));
        assert!(!is_valid_jyutping_base("yut"));
        assert!(is_valid_jyutping_base("jyu"));
        assert!(is_valid_jyutping_base("jyun"));
        assert!(is_valid_jyutping_base("jyut"));
        assert_eq!(
            parse_user_cantonese_qstring("yu,gwok", 2, true),
            Some("@C:jyu-gwok".to_string())
        );

        // Exhaustive all-syllables x 4-schemes x all-prefixes check over canonical syllables.
        let mut bases: Vec<String> = vec!["m".to_string(), "ng".to_string()];
        for &fin in JYUTPING_FINALS {
            if is_valid_jyutping_base(fin) {
                bases.push(fin.to_string());
            }
            for &init in JYUTPING_INITIALS {
                let b = format!("{init}{fin}");
                if is_valid_jyutping_base(&b) {
                    bases.push(b);
                }
            }
        }
        let schemes = [
            CantoneseScheme::Yale,
            CantoneseScheme::Jyutping,
            CantoneseScheme::SidneyLau,
            CantoneseScheme::EduHK,
        ];
        let mut prefix_failures = Vec::new();
        for base in &bases {
            let toned = format!("{base}1");
            for &scheme in &schemes {
                let surface = jyutping_toned_to_scheme(scheme, &toned, false);
                if surface.is_empty() || !surface.bytes().all(|b| b.is_ascii_lowercase()) {
                    continue;
                }
                for k in 1..=surface.len() {
                    let pfx = &surface[..k];
                    if !is_valid_cantonese_prefix(scheme, pfx) {
                        prefix_failures.push(format!("{scheme:?}: '{base}' -> '{surface}' failed at prefix '{pfx}'"));
                    }
                }
            }
        }
        assert!(
            prefix_failures.is_empty(),
            "Exhaustive 4-scheme prefix failures ({}):\n{}",
            prefix_failures.len(),
            prefix_failures.iter().take(20).cloned().collect::<Vec<_>>().join("\n")
        );
    }
}
