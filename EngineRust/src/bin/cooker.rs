//! Pure-Rust reproducible lexicon cooker (`KeyKeyDbCooker.exe`, MIT License).
//!
//! Merges strictly permissive 2026 Traditional Chinese & Cantonese sources (OpenVanilla MIT
//! `.cin` tables, McBopomofo MIT `BPMFBase.txt`/`BPMFMappings.txt`/`phrase.occ`/`exclusion.txt`,
//! OpenFormosa CC0-1.0 `bigrams.tsv`, OpenCC Apache-2.0 `t2s`, YuetYam CC0-1.0 Cantonese/Stroke,
//! Rime Cantonese CC-BY-4.0, and Jackchows Cangjie5 HK MIT) into BOTH:
//!   1. `KeyKey.db` (via Windows 11 inbox `winsqlite3.dll`, compatible with all tools/tests)
//!   2. `KeyKeyLexicon.klm` (`"KKLM2026"` zero-copy `MapViewOfFile` binary lexicon).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use keykey_engine::cantonese::{
    split_jyutping_syllable, CANTONESE_ABBREV_PREFIX, CANTONESE_KEY_PREFIX,
    CANTONESE_PHRASE_TONES_PREFIX, CANTONESE_REV_PREFIX, CANTONESE_TONED_PREFIX,
};
use keykey_engine::cin::CinTable;
use keykey_engine::klm::{write_klm_file, KlmBuildInput, LexiconStore};
use keykey_engine::mandarin::{
    is_single_syllable_key, is_special_lexicon_key, parse_validated_reading_qstring,
    BopomofoSyllable, KeyboardLayout,
};
use keykey_engine::tc2sc;
use keykey_engine::platform::{normalize_nfc, SqliteDb, StepResult};

struct CookerArgs {
    output_db: PathBuf,
    version: String,
    klm_out: PathBuf,
    openvanilla_dir: Option<PathBuf>,
    mcbopomofo_dir: Option<PathBuf>,
    openformosa_bigrams: Option<PathBuf>,
    opencc_dir: Option<PathBuf>,
    cantonese_dir: Option<PathBuf>,
}

fn parse_args() -> Result<CookerArgs, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut positional: Vec<String> = Vec::new();
    let mut klm_out: Option<PathBuf> = None;
    let mut openvanilla_dir: Option<PathBuf> = None;
    let mut mcbopomofo_dir: Option<PathBuf> = None;
    let mut openformosa_bigrams: Option<PathBuf> = None;
    let mut opencc_dir: Option<PathBuf> = None;
    let mut cantonese_dir: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--klm-out" => {
                i += 1;
                klm_out = Some(PathBuf::from(args.get(i).ok_or("missing --klm-out value")?));
            }
            "--openvanilla-dir" => {
                i += 1;
                openvanilla_dir = Some(PathBuf::from(
                    args.get(i).ok_or("missing --openvanilla-dir value")?,
                ));
            }
            "--mcbopomofo-dir" => {
                i += 1;
                mcbopomofo_dir = Some(PathBuf::from(
                    args.get(i).ok_or("missing --mcbopomofo-dir value")?,
                ));
            }
            "--openformosa-bigrams" => {
                i += 1;
                openformosa_bigrams = Some(PathBuf::from(
                    args.get(i).ok_or("missing --openformosa-bigrams value")?,
                ));
            }
            "--opencc-dir" => {
                i += 1;
                opencc_dir = Some(PathBuf::from(
                    args.get(i).ok_or("missing --opencc-dir value")?,
                ));
            }
            "--cantonese-dir" => {
                i += 1;
                cantonese_dir = Some(PathBuf::from(
                    args.get(i).ok_or("missing --cantonese-dir value")?,
                ));
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    if positional.is_empty() {
        return Err(
            "Usage: KeyKeyDbCooker <output_db> [version] [--klm-out <klm>] [--openvanilla-dir <dir>] [--mcbopomofo-dir <dir>] [--openformosa-bigrams <tsv>] [--opencc-dir <dir>] [--cantonese-dir <dir>]"
                .to_string(),
        );
    }

    let output_db = PathBuf::from(&positional[0]);
    let version = positional
        .get(1)
        .cloned()
        .unwrap_or_else(|| "1.0.8-win11-2026".to_string());
    let klm_out = klm_out.unwrap_or_else(|| {
        output_db
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("KeyKeyLexicon.klm")
    });

    Ok(CookerArgs {
        output_db,
        version,
        klm_out,
        openvanilla_dir,
        mcbopomofo_dir,
        openformosa_bigrams,
        opencc_dir,
        cantonese_dir,
    })
}

fn is_cjk_char(ch: char) -> bool {
    let u = ch as u32;
    (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0x20000..=0x2A6DF).contains(&u)
}

fn contains_legacy_brand(s: &str) -> bool {
    s.contains("奇摩") || s.to_ascii_lowercase().contains("yahoo")
}

fn insert_unigram_max(
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    qstring: &str,
    current: &str,
    prob: f32,
    backoff: f32,
) {
    if qstring.is_empty() {
        return;
    }
    let entry = unigrams.entry(qstring.to_string()).or_default();
    entry
        .entry(current.to_string())
        .and_modify(|e| {
            if prob > e.0 {
                e.0 = prob;
                e.1 = backoff;
            }
        })
        .or_insert((prob, backoff));
}

fn insert_unigram_floor(
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    qstring: &str,
    current: &str,
    min_prob: f32,
    backoff: f32,
) {
    if qstring.is_empty() {
        return;
    }
    let entry = unigrams.entry(qstring.to_string()).or_default();
    entry
        .entry(current.to_string())
        .and_modify(|e| {
            if e.0 < min_prob {
                e.0 = min_prob;
                if e.1 == 0.0 {
                    e.1 = backoff;
                }
            }
        })
        .or_insert((min_prob, backoff));
}

fn insert_bigram_max(
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
    full_q: &str,
    prev: &str,
    curr_q: &str,
    curr: &str,
    prob: f32,
) {
    if prev.is_empty() || curr_q.is_empty() || curr.is_empty() {
        return;
    }
    let key = (prev.to_string(), curr_q.to_string(), curr.to_string());
    bigrams
        .entry(key)
        .and_modify(|e| {
            if prob > e.1 {
                e.0 = full_q.to_string();
                e.1 = prob;
            }
        })
        .or_insert_with(|| (full_q.to_string(), prob));
}

fn merge_mcbopomofo_corpus(
    dir: &Path,
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
) -> Result<(), String> {
    let base_path = dir.join("BPMFBase.txt");
    let map_path = dir.join("BPMFMappings.txt");
    let occ_path = dir.join("phrase.occ");
    let excl_path = dir.join("exclusion.txt");
    if !base_path.is_file() || !map_path.is_file() || !occ_path.is_file() {
        println!(
            "[KeyKeyDbCooker] Notice: McBopomofo directory {} missing core files; skipping MIT enrichment",
            dir.display()
        );
        return Ok(());
    }

    // 1. Parse phrase.occ
    let occ_text = fs::read_to_string(&occ_path).map_err(|e| format!("read phrase.occ: {e}"))?;
    let mut occ_map: HashMap<String, i64> = HashMap::with_capacity(200_000);
    for line in occ_text.lines() {
        let trimmed = line.trim_start_matches('\u{FEFF}').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let (Some(phrase), Some(cnt_s)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let Ok(cnt) = cnt_s.parse::<i64>() {
            *occ_map.entry(phrase.to_string()).or_insert(0) += cnt;
        }
    }

    // 2. Subtract exclusion.txt pairs
    if excl_path.is_file() {
        if let Ok(excl_text) = fs::read_to_string(&excl_path) {
            for line in excl_text.lines() {
                let trimmed = line.trim_start_matches('\u{FEFF}').trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let mut parts = trimmed.split('\t');
                let (Some(target), Some(sub)) = (parts.next(), parts.next()) else {
                    continue;
                };
                let sub_cnt = occ_map.get(sub.trim()).copied().unwrap_or(0);
                if sub_cnt > 0 {
                    if let Some(t) = occ_map.get_mut(target.trim()) {
                        *t = (*t - sub_cnt).max(0);
                    }
                }
            }
        }
    }

    // 3. McBopomofo frequency_builder.py normalization: fscale = 2.7
    let mut norm: f64 = 0.0;
    for (phrase, &cnt) in &occ_map {
        if cnt <= 0 {
            continue;
        }
        let clen = phrase.chars().count().clamp(1, 8) as i32;
        norm += 2.7f64.powi(clen - 1) * (cnt as f64);
    }
    if norm < 1.0 {
        norm = 1.0;
    }

    let score_for = |phrase: &str, char_len: usize| -> f32 {
        let occ = occ_map.get(phrase).copied().unwrap_or(0);
        let eff = if occ > 0 { occ as f64 } else { 0.5 };
        let clen = char_len.clamp(1, 8) as i32;
        let scaled = 2.7f64.powi(clen - 1) * eff;
        (scaled / norm).log10().clamp(-9.5, -0.05) as f32
    };

    // 4. Ingest BPMFBase.txt (single characters)
    let base_text = fs::read_to_string(&base_path).map_err(|e| format!("read BPMFBase.txt: {e}"))?;
    let mut added_chars = 0usize;
    for line in base_text.lines() {
        let trimmed = line.trim_start_matches('\u{FEFF}').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let ch = parts[0];
        let syl = BopomofoSyllable::from_composed_string(parts[1]);
        if syl.is_empty() {
            continue;
        }
        let q = syl.absolute_order_string();
        let sc = score_for(ch, 1);
        insert_unigram_max(unigrams, &q, ch, sc, -0.30);
        added_chars += 1;
    }

    // 5. Ingest BPMFMappings.txt (multi-syllable phrases) + extract high-confidence compound bigrams
    let map_text =
        fs::read_to_string(&map_path).map_err(|e| format!("read BPMFMappings.txt: {e}"))?;
    let mut added_phrases = 0usize;
    let mut derived_bigrams: Vec<(i64, String, String, String, String, f32)> = Vec::new();

    for line in map_text.lines() {
        let trimmed = line.trim_start_matches('\u{FEFF}').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let phrase = parts[0];
        if contains_legacy_brand(phrase) {
            continue;
        }
        let chars: Vec<char> = phrase.chars().collect();
        let syl_tokens = &parts[1..];
        if chars.len() < 2 || chars.len() > 6 || syl_tokens.len() != chars.len() {
            continue;
        }
        let mut q_parts: Vec<String> = Vec::with_capacity(syl_tokens.len());
        let mut ok = true;
        for &tok in syl_tokens {
            let syl = BopomofoSyllable::from_composed_string(tok);
            if syl.is_empty() {
                ok = false;
                break;
            }
            q_parts.push(syl.absolute_order_string());
        }
        if !ok {
            continue;
        }
        let full_q: String = q_parts.concat();
        let sc = score_for(phrase, chars.len());
        insert_unigram_max(unigrams, &full_q, phrase, sc, -0.25);
        added_phrases += 1;

        // Compound-derived contextual bigrams (noise floor: occ >= 15, pure CJK, 3..=4 chars)
        let phrase_occ = occ_map.get(phrase).copied().unwrap_or(0);
        if phrase_occ >= 15
            && (chars.len() == 3 || chars.len() == 4)
            && chars.iter().all(|&c| is_cjk_char(c))
        {
            let splits: &[(usize, usize)] = if chars.len() == 3 {
                &[(2, 1), (1, 2)]
            } else {
                &[(2, 2)]
            };
            for &(l1, _l2) in splits {
                let w1: String = chars[..l1].iter().collect();
                let w2: String = chars[l1..].iter().collect();
                let c_w1 = occ_map.get(&w1).copied().unwrap_or(0);
                if c_w1 < 15 {
                    continue;
                }
                let q1: String = q_parts[..l1].concat();
                let q2: String = q_parts[l1..].concat();
                let cond_prob = ((phrase_occ as f64) / (c_w1.max(phrase_occ) as f64))
                    .log10()
                    .clamp(-3.5, -0.15) as f32;
                derived_bigrams.push((phrase_occ, format!("{q1} {q2}"), w1, q2, w2, cond_prob));
            }
        }
    }

    // Keep top 45,000 highest-occurrence compound bigrams to maintain compact KLM size & crisp precision.
    derived_bigrams.sort_by(|a, b| b.0.cmp(&a.0));
    derived_bigrams.truncate(45_000);
    let mut added_bigrams = 0usize;
    for (_, full_q, w1, q2, w2, prob) in derived_bigrams {
        insert_bigram_max(bigrams, &full_q, &w1, &q2, &w2, prob);
        added_bigrams += 1;
    }

    println!(
        "[KeyKeyDbCooker] Merged McBopomofo (MIT): {added_chars} base chars, {added_phrases} phrases, {added_bigrams} compound bigrams"
    );
    Ok(())
}

/// Pass 1 (and Post-Cantonese Pass): Region-neutral archaic & Simplified-leakage glyph guard.
/// Caps unambiguous archaic/Simplified corpus leaks (`喫`, `个`, `爲`, `僞`, `衆`) strictly
/// below standard Traditional counterparts (`吃`, `個`, `為`, `偽`, `眾`) within the same
/// `qstring` bucket (margin = -1.25 log10 = 17.8x), while preserving all Hong Kong
/// Traditional Chinese standard forms (`裏`, `着`, `羣`, `啓`, `峯`, `污`, `衞`, `綫`, `邨`,
/// `滙`, `恒`, `麪`, `菓`, `鈎`) completely untouched.
fn apply_archaic_variant_guard(
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    only_cantonese: bool,
) {
    const ARCHAIC_PAIRS: &[(char, char)] = &[
        ('喫', '吃'),
        ('个', '個'),
        ('爲', '為'),
        ('僞', '偽'),
        ('衆', '眾'),
    ];
    let mut archaic_to_std: HashMap<char, char> = HashMap::new();
    for &(src, dst) in ARCHAIC_PAIRS {
        archaic_to_std.insert(src, dst);
    }

    let mut demoted = 0usize;
    for (q, vals) in unigrams.iter_mut() {
        let is_canto =
            q.starts_with(CANTONESE_KEY_PREFIX) || q.starts_with(CANTONESE_TONED_PREFIX);
        if only_cantonese {
            if !is_canto || vals.len() < 2 {
                continue;
            }
        } else if is_special_lexicon_key(q) || vals.len() < 2 {
            continue;
        }
        let mut caps: Vec<(String, f32)> = Vec::new();
        for (cand, &(prob, _)) in vals.iter() {
            let mapped: String = cand
                .chars()
                .map(|c| archaic_to_std.get(&c).copied().unwrap_or(c))
                .collect();
            if mapped != *cand {
                if let Some(&(std_prob, _)) = vals.get(&mapped) {
                    let cap = (std_prob - 1.25).max(-9.5);
                    if prob > cap {
                        caps.push((cand.clone(), cap));
                    }
                }
            }
        }
        for (cand, cap) in caps {
            if let Some(e) = vals.get_mut(&cand) {
                e.0 = cap;
                demoted += 1;
            }
        }
    }
    let scope = if only_cantonese {
        "Cantonese @C:/@CT:"
    } else {
        "Mandarin"
    };
    println!(
        "[KeyKeyDbCooker] Archaic/Simplified-leak guard ({scope}): {} rules, {demoted} entries capped",
        archaic_to_std.len()
    );
}

/// Pass 3: Cap combinatorial 3+ char Chinese numeral sequences and `[stem + 的/了/嗎/呢/吧]`
/// suffix fragments so they do not steal syllables across boundaries or bury lexicalized words.
fn apply_combinatorial_fragment_cap(
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
) {
    const NUMERALS: &str = "一二三四五六七八九十百千萬億零〇";
    const SUFFIX_PARTICLES: &[char] = &['的', '了', '嗎', '呢', '吧'];

    // Snapshot stem/particle scores read-only first so we can mutate cleanly.
    let mut updates: Vec<(String, String, f32)> = Vec::new();
    for (q, vals) in unigrams.iter() {
        if is_special_lexicon_key(q) || q.starts_with("@C") || q.len() < 6 || q.len() % 2 != 0 {
            continue;
        }
        let max_non_numeral = vals
            .iter()
            .filter(|(c, _)| !c.chars().all(|ch| NUMERALS.contains(ch)))
            .map(|(_, &(p, _))| p)
            .fold(f32::NEG_INFINITY, f32::max);

        for (cand, &(prob, _)) in vals {
            let chars: Vec<char> = cand.chars().collect();
            if chars.len() < 3 || chars.len() * 2 != q.len() {
                continue;
            }
            if chars.iter().all(|&ch| NUMERALS.contains(ch)) {
                let cap = if max_non_numeral.is_finite() {
                    (max_non_numeral - 0.5).clamp(-9.2, -5.8)
                } else {
                    -5.8
                };
                if prob > cap {
                    updates.push((q.clone(), cand.clone(), cap));
                }
                continue;
            }
            let last_ch = *chars.last().unwrap();
            if SUFFIX_PARTICLES.contains(&last_ch) {
                let stem_q = &q[..q.len() - 2];
                let part_q = &q[q.len() - 2..];
                let stem: String = chars[..chars.len() - 1].iter().collect();
                let part = last_ch.to_string();
                if let (Some(&(stem_p, _)), Some(&(part_p, _))) = (
                    unigrams.get(stem_q).and_then(|m| m.get(&stem)),
                    unigrams.get(part_q).and_then(|m| m.get(&part)),
                ) {
                    let cap = (stem_p + part_p - 0.55).clamp(-9.2, -4.5);
                    if prob > cap {
                        updates.push((q.clone(), cand.clone(), cap));
                    }
                }
            }
        }
    }

    let count = updates.len();
    for (q, cand, cap) in updates {
        if let Some(e) = unigrams.get_mut(&q).and_then(|m| m.get_mut(&cand)) {
            e.0 = e.0.min(cap);
        }
    }
    println!("[KeyKeyDbCooker] Pass 3 (combinatorial fragment/numeral cap): {count} entries capped");
}

/// Pass 3a: Ensure curated MIT Traditional Chinese everyday words (`周長`, `坦白`)
/// rank cleanly above rare/homophone alternatives without any legacy seed blob.
fn seed_curated_mandarin_phrases(
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
) {
    if let Some(q) = parse_validated_reading_qstring("ㄓㄡ,ㄔㄤˊ", 2, true) {
        let floor = unigrams
            .get(&q)
            .and_then(|vals| vals.get("週長"))
            .map(|&(p, _)| (p + 0.25).min(-0.20).max(-3.85))
            .unwrap_or(-3.85);
        insert_unigram_floor(unigrams, &q, "周長", floor, -0.25);
    }
    if let Some(q) = parse_validated_reading_qstring("ㄊㄢˇ,ㄅㄞˊ", 2, true) {
        insert_unigram_floor(unigrams, &q, "坦白", -3.85, -0.25);
    }
}

/// Pass 4a: Seed curated MIT Traditional Chinese homophone collocations (`做/作`,
/// `再/在`, `反映/反應`, `啟事/啟示`, `權利/權力`, `紀錄/記錄`, `在職進修`, `程式設計`).
fn seed_homophone_bigrams(
    unigrams: &BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    bpmf_rev: &BTreeMap<String, Vec<String>>,
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
) {
    const HOMOPHONE_BIGRAMS: &[(&str, &str, &str)] = &[
        // 做 vs 作
        ("做", "ㄐㄩㄝˊ,ㄉㄧㄥˋ", "決定"),
        ("做", "ㄕˋ", "事"),
        ("做", "ㄘㄞˋ", "菜"),
        ("做", "ㄈㄢˋ", "飯"),
        ("做", "ㄏㄠˇ", "好"),
        ("做", "ㄨㄢˊ", "完"),
        ("做", "ㄉㄠˋ", "到"),
        ("做", "ㄔㄨ", "出"),
        ("做", "ㄍㄨㄥ,ㄎㄜˋ", "功課"),
        ("作", "ㄧㄝˋ", "業"),
        ("作", "ㄆㄧㄣˇ", "品"),
        ("作", "ㄐㄧㄚ", "家"),
        ("作", "ㄩㄥˋ", "用"),
        ("作", "ㄓㄢˋ", "戰"),
        ("作", "ㄅㄧˋ", "弊"),
        ("作", "ㄨㄟˊ", "為"),
        ("作", "ㄑㄩˇ", "曲"),
        ("作", "ㄨㄣˊ", "文"),
        // 再 vs 在
        ("請", "ㄗㄞˋ", "再"),
        ("別", "ㄗㄞˋ", "再"),
        ("不", "ㄗㄞˋ", "再"),
        ("會", "ㄗㄞˋ", "再"),
        ("要", "ㄗㄞˋ", "再"),
        ("先", "ㄗㄞˋ", "再"),
        ("再", "ㄐㄧㄢˋ", "見"),
        ("再", "ㄘˋ", "次"),
        ("再", "ㄕㄨㄛ", "說"),
        ("再", "ㄙㄢ", "三"),
        ("再", "ㄉㄨˋ", "度"),
        ("再", "ㄌㄞˊ", "來"),
        ("在", "ㄐㄧㄚ", "家"),
        ("在", "ㄔㄤˇ", "場"),
        ("在", "ㄒㄧㄢˋ", "線"),
        ("在", "ㄓˊ", "職"),
        ("在", "ㄩˊ", "於"),
        ("在", "ㄧˋ", "意"),
        ("在", "ㄧˋ,ㄑㄧˇ", "一起"),
        ("在", "ㄋㄚˇ", "哪"),
        ("在", "ㄓㄜˋ", "這"),
        ("在", "ㄋㄚˋ", "那"),
        ("在職", "ㄐㄧㄣˋ,ㄒㄧㄡ", "進修"),
        // 反映 vs 反應
        ("適當", "ㄉㄧˋ", "地"),
        ("地", "ㄈㄢˇ,ㄧㄥˋ", "反映"),
        ("如實", "ㄈㄢˇ,ㄧㄥˋ", "反映"),
        ("向", "ㄈㄢˇ,ㄧㄥˋ", "反映"),
        ("意見", "ㄈㄢˇ,ㄧㄥˋ", "反映"),
        ("化學", "ㄈㄢˇ,ㄧㄥˋ", "反應"),
        ("過敏", "ㄈㄢˇ,ㄧㄥˋ", "反應"),
        ("連鎖", "ㄈㄢˇ,ㄧㄥˋ", "反應"),
        // 啟事 vs 啟示, 權利 vs 權力, 紀錄 vs 記錄
        ("尋人", "ㄑㄧˇ,ㄕˋ", "啟事"),
        ("徵人", "ㄑㄧˇ,ㄕˋ", "啟事"),
        ("道歉", "ㄑㄧˇ,ㄕˋ", "啟事"),
        ("保障", "ㄑㄩㄢˊ,ㄌㄧˋ", "權利"),
        ("公民", "ㄑㄩㄢˊ,ㄌㄧˋ", "權利"),
        ("濫用", "ㄑㄩㄢˊ,ㄌㄧˋ", "權力"),
        ("政治", "ㄑㄩㄢˊ,ㄌㄧˋ", "權力"),
        ("世界", "ㄐㄧˋ,ㄌㄨˋ", "紀錄"),
        ("刷新", "ㄐㄧˋ,ㄌㄨˋ", "紀錄"),
        ("破", "ㄐㄧˋ,ㄌㄨˋ", "紀錄"),
    ];

    let mut added = 0usize;
    for &(prev, curr_reading, curr_text) in HOMOPHONE_BIGRAMS {
        let Some(curr_q) =
            parse_validated_reading_qstring(curr_reading, curr_text.chars().count(), true)
        else {
            continue;
        };
        if !unigrams
            .get(&curr_q)
            .map(|m| m.contains_key(curr_text))
            .unwrap_or(false)
        {
            continue;
        }
        // Best-effort prev_q for KeyKey.db full_q column (KLM indexes by (prev, curr_q, curr)).
        let prev_q: String = prev
            .chars()
            .filter_map(|c| bpmf_rev.get(&c.to_string()).and_then(|v| v.first()).cloned())
            .collect();
        let full_q = if prev_q.is_empty() {
            curr_q.clone()
        } else {
            format!("{prev_q} {curr_q}")
        };
        insert_bigram_max(bigrams, &full_q, prev, &curr_q, curr_text, -0.60);
        added += 1;
    }
    println!("[KeyKeyDbCooker] Pass 4a (curated homophone bigrams): {added} rows");
}

/// Pass 4b: Prune dangling and Class-A/B weak noise bigrams, and anchor surviving contextual
/// bigrams relative to the target `curr_q` top unigram so homophone disambiguation wins reliably.
fn calibrate_and_prune_bigrams(
    unigrams: &BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
) {
    let before = bigrams.len();
    let mut grouped: BTreeMap<(String, String), Vec<(String, String, f32, f32)>> = BTreeMap::new();

    for ((prev, cq, curr), (full_q, raw_prob)) in std::mem::take(bigrams) {
        if contains_legacy_brand(&prev) || contains_legacy_brand(&curr) {
            continue;
        }
        // Drop dangling targets and weak noise below -3.2.
        if raw_prob < -3.2 {
            continue;
        }
        let Some(curr_bucket) = unigrams.get(&cq) else {
            continue;
        };
        let Some(&(curr_uni, _)) = curr_bucket.get(&curr) else {
            continue;
        };
        grouped
            .entry((prev, cq))
            .or_default()
            .push((curr, full_q, raw_prob, curr_uni));
    }

    let mut kept = BTreeMap::new();
    for ((prev, cq), mut cands) in grouped {
        let top_uni = unigrams
            .get(&cq)
            .map(|m| m.values().map(|&(p, _)| p).fold(f32::NEG_INFINITY, f32::max))
            .unwrap_or(-3.5);
        cands.sort_by(|a, b| {
            b.2.partial_cmp(&a.2)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.0.cmp(&b.0))
        });
        cands.truncate(2);
        for (rank, (curr, full_q, raw_prob, _curr_uni)) in cands.into_iter().enumerate() {
            let margin = if rank == 0 { 0.35 } else { 0.10 };
            let calibrated = if raw_prob >= -2.2 {
                raw_prob.max(top_uni + margin).clamp(-4.5, -0.15)
            } else {
                raw_prob.max(top_uni + (margin - 0.15)).clamp(-4.8, -0.20)
            };
            kept.insert((prev.clone(), cq.clone(), curr), (full_q, calibrated));
        }
    }
    let after = kept.len();
    *bigrams = kept;
    println!(
        "[KeyKeyDbCooker] Pass 4b (bigram prune & unigram-anchored calibration): {before} -> {after} rows"
    );
}

fn merge_openformosa_bigrams(
    tsv_path: &Path,
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
) -> Result<(), String> {
    if !tsv_path.is_file() {
        return Ok(());
    }
    let content =
        fs::read_to_string(tsv_path).map_err(|e| format!("read openformosa bigrams: {e}"))?;
    let mut added = 0usize;
    for line in content.lines() {
        let trimmed = line.trim_start_matches('\u{FEFF}').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        let full_q = cols[0].trim();
        let prev = cols[1].trim();
        let curr = cols[2].trim();
        let prob = cols[3].trim().parse::<f32>().unwrap_or(-1.2);
        let curr_q = full_q.rsplit(' ').next().unwrap_or(full_q).trim();
        if !prev.is_empty() && !curr_q.is_empty() && !curr.is_empty() {
            insert_bigram_max(bigrams, full_q, prev, curr_q, curr, prob);
            added += 1;
        }
    }
    println!("[KeyKeyDbCooker] Merged OpenFormosa (CC0-1.0) bigrams: {added} rows");
    Ok(())
}

fn seed_offline_fallback_if_needed(
    openvanilla_dir: Option<&Path>,
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
) -> Result<(), String> {
    let total_existing: usize = unigrams.values().map(|m| m.len()).sum();
    let needs_offline = total_existing < 1000;

    // Special BOS / EOS / UNK markers
    insert_unigram_max(unigrams, "!", "", -99.0, 0.0);
    insert_unigram_max(unigrams, "$", "", -1.5, 0.0);
    insert_unigram_max(unigrams, "*", "", -8.0, 0.0);

    // Essential everyday phrases guarantee high-confidence offline & online ranking.
    const ESSENTIAL: &[(&str, &str)] = &[
        ("你好", "ㄋㄧˇ,ㄏㄠˇ"), ("您好", "ㄋㄧㄣˊ,ㄏㄠˇ"), ("謝謝", "ㄒㄧㄝˋ,ㄒㄧㄝ˙"),
        ("香港", "ㄒㄧㄤ,ㄍㄤˇ"), ("九龍", "ㄐㄧㄡˇ,ㄌㄨㄥˊ"), ("廣東話", "ㄍㄨㄤˇ,ㄉㄨㄥ,ㄏㄨㄚˋ"),
        ("台灣", "ㄊㄞˊ,ㄨㄢ"), ("臺灣", "ㄊㄞˊ,ㄨㄢ"), ("台北", "ㄊㄞˊ,ㄅㄟˇ"),
        ("輸入法", "ㄕㄨ,ㄖㄨˋ,ㄈㄚˇ"), ("中文", "ㄓㄨㄥ,ㄨㄣˊ"), ("電腦", "ㄉㄧㄢˋ,ㄋㄠˇ"),
        ("我們", "ㄨㄛˇ,ㄇㄣ˙"), ("他們", "ㄊㄚ,ㄇㄣ˙"), ("什麼", "ㄕㄜˊ,ㄇㄜ˙"),
        ("可以", "ㄎㄜˇ,ㄧˇ"), ("沒有", "ㄇㄟˊ,ㄧㄡˇ"), ("知道", "ㄓ,ㄉㄠˋ"),
        ("現在", "ㄒㄧㄢˋ,ㄗㄞˋ"), ("今天", "ㄐㄧㄣ,ㄊㄧㄢ"), ("明天", "ㄇㄧㄥˊ,ㄊㄧㄢ"),
        ("朋友", "ㄆㄥˊ,ㄧㄡˇ"), ("時間", "ㄕˊ,ㄐㄧㄢ"), ("問題", "ㄨㄣˋ,ㄊㄧˊ"),
        ("系統", "ㄒㄧˋ,ㄊㄨㄥˇ"), ("測試", "ㄘㄜˋ,ㄕˋ"), ("視窗", "ㄕˋ,ㄔㄨㄤ"),
        ("注音", "ㄓㄨˋ,ㄧㄣ"), ("倉頡", "ㄘㄤ,ㄐㄧㄝˊ"), ("設定", "ㄕㄜˋ,ㄉㄧㄥˋ"),
        ("決定", "ㄐㄩㄝˊ,ㄉㄧㄥˋ"), ("坦白", "ㄊㄢˇ,ㄅㄞˊ"), ("周長", "ㄓㄡ,ㄔㄤˊ"),
    ];
    for &(phrase, reading) in ESSENTIAL {
        if let Some(q) = parse_validated_reading_qstring(reading, phrase.chars().count(), true) {
            insert_unigram_floor(unigrams, &q, phrase, -3.4, -0.25);
        }
    }

    if !needs_offline {
        return Ok(());
    }

    if let Some(dir) = openvanilla_dir {
        let bpmf_path = dir.join("bpmf.cin");
        if bpmf_path.is_file() {
            println!("[KeyKeyDbCooker] Running offline LM fallback from OpenVanilla bpmf.cin (MIT)...");
            let bpmf_text =
                fs::read_to_string(&bpmf_path).map_err(|e| format!("read bpmf.cin: {e}"))?;
            let mut key_rank: HashMap<String, usize> = HashMap::new();
            let mut in_chardef = false;

            for raw in bpmf_text.lines() {
                let line = raw.trim();
                if line.starts_with("%chardef") {
                    in_chardef = line.ends_with("begin");
                    continue;
                }
                if !in_chardef || line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let mut parts = line.split_whitespace();
                let (Some(k), Some(v)) = (parts.next(), parts.next()) else {
                    continue;
                };
                if k.starts_with('_') {
                    continue;
                }
                let syl = KeyboardLayout::Standard.syllable_from_key_sequence(k);
                if syl.is_empty() {
                    continue;
                }
                let abs = syl.absolute_order_string();
                let r = key_rank.entry(abs.clone()).or_insert(0);
                let prob = -2.2 - 0.12 * ((*r).min(40) as f32);
                *r += 1;
                insert_unigram_max(unigrams, &abs, v, prob, -0.30);
            }
            return Ok(());
        }
    }

    println!("[KeyKeyDbCooker] Running pure-Rust MIT offline fallback LM...");
    const OFFLINE_CHARS: &[(&str, &str)] = &[
        ("你", "ㄋㄧˇ"), ("好", "ㄏㄠˇ"), ("我", "ㄨㄛˇ"), ("們", "ㄇㄣ˙"),
        ("他", "ㄊㄚ"), ("中", "ㄓㄨㄥ"), ("文", "ㄨㄣˊ"), ("香", "ㄒㄧㄤ"),
        ("港", "ㄍㄤˇ"), ("吃", "ㄔ"), ("個", "ㄍㄜˋ"), ("為", "ㄨㄟˊ"),
        ("這", "ㄓㄜˋ"), ("裡", "ㄌㄧˇ"), ("做", "ㄗㄨㄛˋ"), ("作", "ㄗㄨㄛˋ"),
        ("在", "ㄗㄞˋ"), ("再", "ㄗㄞˋ"), ("請", "ㄑㄧㄥˇ"), ("說", "ㄕㄨㄛ"),
        ("家", "ㄐㄧㄚ"), ("周", "ㄓㄡ"), ("長", "ㄔㄤˊ"), ("坦", "ㄊㄢˇ"),
        ("白", "ㄅㄞˊ"), ("一", "ㄧ"), ("二", "ㄦˋ"), ("三", "ㄙㄢ"),
        ("人", "ㄖㄣˊ"), ("大", "ㄉㄚˋ"), ("日", "ㄖˋ"), ("月", "ㄩㄝˋ"),
    ];
    for &(ch, reading) in OFFLINE_CHARS {
        if let Some(q) = parse_validated_reading_qstring(reading, 1, true) {
            insert_unigram_max(unigrams, &q, ch, -2.4, -0.30);
        }
    }
    if let (Some(q1), Some(q2)) = (
        parse_validated_reading_qstring("ㄗㄨㄛˋ", 1, true),
        parse_validated_reading_qstring("ㄐㄩㄝˊ,ㄉㄧㄥˋ", 2, true),
    ) {
        insert_bigram_max(bigrams, &format!("{q1} {q2}"), "做", &q2, "決定", -0.60);
    }
    if let (Some(q1), Some(q2)) = (
        parse_validated_reading_qstring("ㄑㄧㄥˇ", 1, true),
        parse_validated_reading_qstring("ㄗㄞˋ", 1, true),
    ) {
        insert_bigram_max(bigrams, &format!("{q1} {q2}"), "請", &q2, "再", -0.60);
    }

    Ok(())
}

fn load_bpmf_tables_and_punctuations(
    openvanilla_dir: Option<&Path>,
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
) -> Result<(CinTable, BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>), String> {
    let raw_ext = if let Some(dir) = openvanilla_dir {
        let ext_path = dir.join("bpmf-ext.cin");
        if ext_path.is_file() {
            fs::read_to_string(&ext_path).map_err(|e| format!("read bpmf-ext.cin: {e}"))?
        } else {
            build_offline_bpmf_cin_str()
        }
    } else {
        build_offline_bpmf_cin_str()
    };

    // Transform Standard-layout keys in %chardef to 2-byte absolute_order_string.
    let mut transformed = String::with_capacity(raw_ext.len());
    let mut in_chardef = false;
    for line in raw_ext.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("%chardef") {
            in_chardef = trimmed.ends_with("begin");
            transformed.push_str(trimmed);
            transformed.push('\n');
            continue;
        }
        if in_chardef && !trimmed.is_empty() && !trimmed.starts_with('#') {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 2 {
                if is_private_use_tofu(parts[1]) {
                    continue;
                }
                if parts[0].starts_with('_') {
                    transformed.push_str(parts[0]);
                    transformed.push(' ');
                    transformed.push_str(parts[1]);
                    transformed.push('\n');
                } else {
                    let syl = KeyboardLayout::Standard.syllable_from_key_sequence(parts[0]);
                    if !syl.is_empty() {
                        transformed.push_str(&syl.absolute_order_string());
                        transformed.push(' ');
                        transformed.push_str(parts[1]);
                        transformed.push('\n');
                    }
                }
                continue;
            }
        }
        transformed.push_str(line);
        transformed.push('\n');
    }

    let mut bpmf_table = CinTable::parse_str("Mandarin-bpmf-cin", &transformed)?;
    let mut bpmf_fwd: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut bpmf_rev: BTreeMap<String, Vec<String>> = BTreeMap::new();

    // Parse raw transformed chardef lines directly to preserve case-sensitive 2-byte abs keys!
    in_chardef = false;
    bpmf_table.entries.clear();
    bpmf_table.reverse.clear();
    for line in transformed.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("%chardef") {
            in_chardef = trimmed.ends_with("begin");
            continue;
        }
        if !in_chardef || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let k = parts[0].to_string();
        let v = parts[1].to_string();
        if is_private_use_tofu(&v) {
            continue;
        }
        bpmf_table.entries.entry(k.clone()).or_default().push(v.clone());
        bpmf_fwd.entry(k.clone()).or_default().push(v.clone());
        if is_single_syllable_key(&k) {
            let rev = bpmf_rev.entry(v).or_default();
            if !rev.contains(&k) {
                rev.push(k);
            }
        }
    }

    // Layer MIT OpenVanilla `punctuations.cin` (or offline fallback) into Mandarin-bpmf-cin AND unigrams
    let punct_text = if let Some(dir) = openvanilla_dir {
        let punct_path = dir.join("punctuations.cin");
        if punct_path.is_file() {
            fs::read_to_string(&punct_path).map_err(|e| format!("read punctuations.cin: {e}"))?
        } else {
            build_offline_punctuations_cin_str()
        }
    } else {
        build_offline_punctuations_cin_str()
    };
    let mut in_p = false;
    let mut rank_counter: HashMap<String, usize> = HashMap::new();
    for raw in punct_text.lines() {
        let line = raw.trim();
        if line.starts_with("%chardef") {
            in_p = line.ends_with("begin");
            continue;
        }
        if !in_p || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let k = parts[0].to_string();
        let v = parts[1].to_string();
        if is_private_use_tofu(&v) {
            continue;
        }
        bpmf_table.entries.entry(k.clone()).or_default().push(v.clone());
        bpmf_fwd.entry(k.clone()).or_default().push(v.clone());

        if k.starts_with("_punctuation_") || k.starts_with("_ctrl_") {
            let r = rank_counter.entry(k.clone()).or_insert(0);
            let prob = -1.0 - 0.01 * (*r as f32);
            *r += 1;
            insert_unigram_max(unigrams, &k, &v, prob, 0.0);
        }
    }

    // Layer layout-agnostic unshifted `,`/`.`/`;` and standard Ctrl+<punct> Chinese punctuation shortcuts.
    // OpenVanilla `punctuations.cin` defines shifted/bracket `_punctuation_*` and `_ctrl_opt_*` keys;
    // adding `_punctuation_,`/`.`/`;` restores unshifted Chinese punctuation on `HanyuPinyin`, `Hsu`,
    // and `ETen26` (`Standard` and `ETen` check `is_valid_key` first so their phonetic keys are unaffected),
    // and adding `_ctrl_*` preserves `Ctrl+,` / `Ctrl+.` / `Ctrl+;` / etc.
    const EXTRA_PUNCT_BINDINGS: &[(&str, &str)] = &[
        ("_punctuation_,", "，"),
        ("_punctuation_.", "。"),
        ("_punctuation_;", "；"),
        ("_ctrl_,", "，"),
        ("_ctrl_.", "。"),
        ("_ctrl_;", "；"),
        ("_ctrl_:", "："),
        ("_ctrl_'", "、"),
        ("_ctrl_\"", "、"),
        ("_ctrl_?", "？"),
        ("_ctrl_[", "「"),
        ("_ctrl_]", "」"),
        ("_ctrl_<", "《"),
        ("_ctrl_>", "》"),
    ];
    for &(k, v) in EXTRA_PUNCT_BINDINGS {
        let entry = bpmf_table.entries.entry(k.to_string()).or_default();
        if !entry.iter().any(|x| x == v) {
            entry.push(v.to_string());
        }
        let fwd = bpmf_fwd.entry(k.to_string()).or_default();
        if !fwd.iter().any(|x| x == v) {
            fwd.push(v.to_string());
        }
        let r = rank_counter.entry(k.to_string()).or_insert(0);
        let prob = -1.0 - 0.01 * (*r as f32);
        *r += 1;
        insert_unigram_max(unigrams, k, v, prob, 0.0);
    }

    Ok((bpmf_table, bpmf_fwd, bpmf_rev))
}

fn build_offline_bpmf_cin_str() -> String {
    let mut s = String::from(
        "%gen_inp\n%ename bpmf\n%cname 注音\n%selkey 123456789\n%keyname begin\n\
         1 ㄅ\n2 ㄉ\n3 ˇ\n4 ˋ\n5 ㄓ\n6 ˊ\n7 ˙\n8 ㄚ\n9 ㄞ\n0 ㄢ\n- ㄦ\n\
         q ㄆ\nw ㄊ\ne ㄍ\nr ㄐ\nt ㄔ\ny ㄗ\nu ㄧ\ni ㄛ\no ㄟ\np ㄣ\n\
         a ㄇ\ns ㄋ\nd ㄎ\nf ㄑ\ng ㄕ\nh ㄘ\nj ㄨ\nk ㄜ\nl ㄠ\n; ㄤ\n\
         z ㄈ\nx ㄌ\nc ㄏ\nv ㄒ\nb ㄖ\nn ㄙ\nm ㄩ\n, ㄝ\n. ㄡ\n/ ㄥ\n\
         %keyname end\n%chardef begin\n\
         su3 你\ncl3 好\nji3 我\na/7 們\nw8 他\n5j/ 中\nj/6 文\nvu; 香\ne;3 港\n\
         t 吃\nek4 個\njo6 為\n5k4 這\nxu3 裡\nyji4 做\nyji4 作\ny94 在\ny94 再\n\
         fu/3 請\ngji 說\nru8 家\n5. 周\nt;6 長\nw03 坦\n196 白\nu 一\n-4 二\nn0 三\n\
         bp6 人\n284 大\nb4 日\nm,4 月\nrm,6 決\n2u/4 定\n\
         %chardef end\n",
    );
    s.shrink_to_fit();
    s
}

fn build_offline_punctuations_cin_str() -> String {
    String::from(
        "%gen_inp\n%ename punctuations\n%cname 標點符號\n%selkey 123456789\n\
         %keyname begin\n%keyname end\n%chardef begin\n\
         _punctuation_, ，\n_punctuation_. 。\n\
         _punctuation_; ；\n_punctuation_: ：\n\
         _punctuation_? ？\n_punctuation_! ！\n\
         _punctuation_' ’\n_punctuation_\" 、\n\
         _punctuation_[ 「\n_punctuation_] 」\n\
         _punctuation_{ 『\n_punctuation_} 』\n\
         _punctuation_( （\n_punctuation_) ）\n\
         _punctuation_< ，\n_punctuation_> 。\n\
         _punctuation_\\ 、\n_punctuation_~ ～\n\
         _punctuation_` ‘\n\
         %chardef end\n",
    )
}

fn load_tc2sc_maps(
    opencc_dir: Option<&Path>,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut stage0 = BTreeMap::new();
    let mut stage1 = BTreeMap::new();

    if let Some(dir) = opencc_dir {
        if let Ok(s) = fs::read_to_string(dir.join("TWVariantsRevPhrases.txt")) {
            tc2sc::parse_opencc_dict_into(&s, &mut stage0);
        }
        if let Ok(s) = fs::read_to_string(dir.join("TSPhrases.txt")) {
            tc2sc::parse_opencc_dict_into(&s, &mut stage1);
        }
        if let Ok(s) = fs::read_to_string(dir.join("TSCharacters.txt")) {
            tc2sc::parse_opencc_dict_into(&s, &mut stage1);
        }
        println!(
            "[KeyKeyDbCooker] Loaded OpenCC t2s (Apache-2.0): stage0={} stage1={}",
            stage0.len(),
            stage1.len()
        );
    }

    if stage1.is_empty() {
        tc2sc::seed_builtin_fallback_tc2sc(&mut stage1);
        println!(
            "[KeyKeyDbCooker] Using built-in offline TC2SC fallback ({} mappings)",
            stage1.len()
        );
    }
    (stage0, stage1)
}

fn build_associated_phrases(
    unigrams: &BTreeMap<String, BTreeMap<String, (f32, f32)>>,
) -> BTreeMap<String, String> {
    let mut all_phrases: Vec<(f32, String)> = Vec::new();
    for (q, vals) in unigrams {
        if is_special_lexicon_key(q) {
            continue;
        }
        for (cur, &(prob, _)) in vals {
            if prob <= -6.5 || contains_legacy_brand(cur) {
                continue;
            }
            let chars: Vec<char> = cur.chars().collect();
            if chars.len() >= 2
                && chars.len() <= 5
                && chars.iter().all(|&c| is_cjk_char(c))
            {
                all_phrases.push((prob, cur.clone()));
            }
        }
    }
    all_phrases.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });

    let mut by_head: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (_, phrase) in all_phrases {
        let mut chars = phrase.chars();
        let Some(head_ch) = chars.next() else {
            continue;
        };
        let tail: String = chars.collect();
        if tail.is_empty() {
            continue;
        }
        let head = head_ch.to_string();
        let list = by_head.entry(head.clone()).or_default();
        if list.len() < 24 && seen.insert((head, tail.clone())) {
            list.push(tail);
        }
    }

    by_head
        .into_iter()
        .map(|(h, tails)| (h, tails.join(",")))
        .collect()
}

fn build_cangjie_keynames() -> BTreeMap<String, String> {
    const PAIRS: &[(&str, &str)] = &[
        ("a", "日"), ("b", "月"), ("c", "金"), ("d", "木"), ("e", "水"), ("f", "火"),
        ("g", "土"), ("h", "竹"), ("i", "戈"), ("j", "十"), ("k", "大"), ("l", "中"),
        ("m", "一"), ("n", "弓"), ("o", "人"), ("p", "心"), ("q", "手"), ("r", "口"),
        ("s", "尸"), ("t", "廿"), ("u", "山"), ("v", "女"), ("w", "田"), ("x", "難"),
        ("y", "卜"), ("z", "重"),
    ];
    PAIRS
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn build_stroke5_keynames() -> BTreeMap<String, String> {
    const PAIRS: &[(&str, &str)] = &[
        ("h", "一"),
        ("w", "一"),
        ("s", "丨"),
        ("p", "丿"),
        ("a", "丿"),
        ("n", "丶"),
        ("d", "丶"),
        ("z", "乛"),
    ];
    PAIRS
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Everyday Hong Kong HKSCS / colloquial characters that must NOT be penalized as rare non-BMP / Ext-A glyphs.
fn is_common_hk_hkscs_char(ch: char) -> bool {
    matches!(
        ch,
        '𨋢' | '邨' | '埗' | '鰂' | '鱲' | '𠵱' | '𡃁' | '𥄫' | '𠮶' | '𠺢' | '𡁵' | '𠳖' | '𡄯'
            | '嘅' | '佢' | '唔' | '咗' | '啲' | '嘢' | '嚟' | '俾' | '嗰' | '喺' | '咁' | '噉'
            | '乜' | '咩' | '哋' | '呢' | '晒' | '掂' | '呃' | '噃' | '喎' | '囉' | '㗎' | '啫'
            | '啩' | '咪' | '揀' | '搵' | '睇' | '畀'
    )
}

/// Normalizes prescriptive archaic/benzi forms in YuetYam (`yuetyam_jyutping.txt`) to everyday
/// Hong Kong standard written Cantonese while strictly preserving character count == syllable count.
fn normalize_hk_yuetyam_word(word: &str) -> String {
    let mut s = word
        .replace("細\u{21014}", "細路")
        .replace("\u{20C96}個", "依個")
        .replace("\u{20C96}家", "依家")
        .replace("\u{20C96}啲", "依啲")
        .replace("返屋己", "返屋企")
        .replace("屋己", "屋企")
        .replace("止不過", "只不過");
    if s.chars().any(|c| matches!(c, '\u{279A0}' | '\u{20DA7}' | '爲' | '僞' | '衆')) {
        s = s
            .chars()
            .map(|c| match c {
                '\u{279A0}' => '呃',
                '\u{20DA7}' => '掂',
                '爲' => '為',
                '僞' => '偽',
                '衆' => '眾',
                other => other,
            })
            .collect();
    }
    s
}

fn normalize_stroke_code(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 32 {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        let c = match b {
            b'w' | b'W' | b'h' | b'H' | b'1' => 'h',
            b's' | b'S' | b'2' => 's',
            b'a' | b'A' | b'p' | b'P' | b'3' => 'p',
            b'd' | b'D' | b'n' | b'N' | b'4' => 'n',
            b'z' | b'Z' | b'5' => 'z',
            _ => return None,
        };
        out.push(c);
    }
    Some(out)
}

fn hk_sort_key(ch: &str, hk_char_rank: &HashMap<String, usize>, orig_idx: usize) -> (usize, u8, usize) {
    let rank = hk_char_rank.get(ch).copied().unwrap_or(usize::MAX);
    let bmp_tier = match ch.chars().next() {
        Some(c) if (0x4E00..=0x9FFF).contains(&(c as u32)) => 0u8,
        Some(c) if (0x3400..=0x4DBF).contains(&(c as u32)) => 1u8,
        _ => 2u8,
    };
    (rank, bmp_tier, orig_idx)
}

fn is_private_use_tofu(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        (0xE000..=0xF8FF).contains(&u) || (0xF0000..=0x10FFFF).contains(&u)
    })
}

fn is_cjk_compat_ideograph(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(c) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    let u = c as u32;
    (0xF900..=0xFAFF).contains(&u) || (0x2F800..=0x2FA1F).contains(&u)
}

fn push_bucket_dedup_nfc(bucket: &mut Vec<String>, nfc_pos: &mut HashMap<String, usize>, val: String) {
    let nfc = normalize_nfc(&val);
    if let Some(&idx) = nfc_pos.get(&nfc) {
        if is_cjk_compat_ideograph(&bucket[idx]) && !is_cjk_compat_ideograph(&val) {
            bucket[idx] = val;
        }
        return;
    }
    let idx = bucket.len();
    bucket.push(val);
    nfc_pos.insert(nfc, idx);
}

fn extract_cin_chardef_rows(content: &str, allow_hash_key: bool) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut in_chardef = false;
    for raw_line in content.lines() {
        let line = raw_line.trim_start_matches('\u{FEFF}').trim();
        if line.is_empty() {
            continue;
        }
        if line.eq_ignore_ascii_case("%chardef begin") {
            in_chardef = true;
            continue;
        }
        if line.eq_ignore_ascii_case("%chardef end") {
            in_chardef = false;
            continue;
        }
        if !in_chardef {
            continue;
        }
        let Some(ws_pos) = line.find(|c: char| c == ' ' || c == '\t') else {
            continue;
        };
        let key = line[..ws_pos].trim().to_ascii_lowercase();
        let val = line[ws_pos..].trim();
        if key.is_empty() || val.is_empty() || contains_legacy_brand(val) {
            continue;
        }
        if key.starts_with('#') && (key.len() > 1 || !allow_hash_key || val.chars().count() != 1) {
            continue;
        }
        rows.push((key, val.to_string()));
    }
    rows
}

/// Parses and cleans MIT OpenVanilla `cj.cin` + `cj-ext.cin` (`Generic-cj-cin`, 倉頡三代 / Cangjie 3):
/// 1. Loads `cj.cin` FIRST as the curated base (`hi -> [么, 鬼]`, `oinr -> 含`, `omnr -> 何`, `rmhqo -> 跌`)
///    recording all pure `a..=z` NFC values in `base_nfc`.
/// 2. Merges `cj-ext.cin` (CNS11643/HKSCS extended codes) skipping Unicode Private Use Area tofu
///    (`U+E000..=U+F8FF`, `U+F0000..=U+10FFFF`) and skipping any `a..=z` entry whose NFC value is
///    already covered by `base_nfc` (eliminating secondary duplicates `omnr -> 含`, `rvhqo -> 跌`,
///    `ywgv -> 裏, 裏`) while preserving BMP CJK, Ext-A, punctuation (`?`, `*`, `#`, `z`-codes), and Plane-2 HKSCS (`𨋢`).
/// 3. Falls back to a compact pure-Rust MIT Cangjie 3 table when `--from-source-only` runs offline.
fn parse_and_clean_cangjie3_cin(openvanilla_dir: Option<&Path>) -> Result<CinTable, String> {
    let base_path = openvanilla_dir.map(|d| d.join("cj.cin")).filter(|p| p.is_file());
    let ext_path = openvanilla_dir.map(|d| d.join("cj-ext.cin")).filter(|p| p.is_file());

    let (Some(base_path), Some(ext_path)) = (base_path, ext_path) else {
        let mut keynames = build_cangjie_keynames();
        keynames.insert("#".to_string(), "＃".to_string());
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for &(k, vals) in &[
            ("a", &["日"][..]),
            ("b", &["月"][..]),
            ("hqi", &["我"][..]),
            ("onf", &["你"][..]),
            ("ohvf", &["係"][..]),
            ("hda", &["香"][..]),
            ("etcu", &["港"][..]),
            ("hi", &["么", "鬼"][..]),
            ("oinr", &["含"][..]),
            ("omnr", &["何"][..]),
            ("rmhqo", &["跌"][..]),
            ("ywgv", &["裏"][..]),
            ("?", &["？"][..]),
            ("*", &["＊", "†", "‡", "§"][..]),
            ("#", &["＃"][..]),
            (",", &["，"][..]),
            (".", &["。"][..]),
        ] {
            entries.insert(k.to_string(), vals.iter().map(|s| s.to_string()).collect());
        }
        let mut table = CinTable {
            id: "Generic-cj-cin".to_string(),
            ename: "Cangjie 3".to_string(),
            cname: "倉頡三代".to_string(),
            tcname: "倉頡三代".to_string(),
            scname: "仓颉三代".to_string(),
            selkey: "123456789".to_string(),
            endkey: String::new(),
            case_sensitive: false,
            max_keystroke: None,
            auto_compose: None,
            keynames,
            entries,
            reverse: HashMap::new(),
        };
        rebuild_cin_reverse(&mut table);
        println!(
            "[KeyKeyDbCooker] Built pure-Rust MIT offline fallback Generic-cj-cin (codes={})",
            table.entries.len()
        );
        return Ok(table);
    };

    let base_bytes = fs::read(&base_path).map_err(|e| format!("read cj.cin failed: {e}"))?;
    let base_content = CinTable::decode_cin_bytes(&base_bytes)?;
    let ext_bytes = fs::read(&ext_path).map_err(|e| format!("read cj-ext.cin failed: {e}"))?;
    let ext_content = CinTable::decode_cin_bytes(&ext_bytes)?;

    let base_meta = CinTable::parse_str("Generic-cj-cin", &base_content)?;
    let mut table = CinTable::parse_str("Generic-cj-cin", &ext_content)?;
    for (k, v) in base_meta.keynames {
        table.keynames.entry(k).or_insert(v);
    }
    table.keynames.entry("#".to_string()).or_insert_with(|| "＃".to_string());
    table.ename = "Cangjie 3".to_string();
    table.cname = "倉頡三代".to_string();
    table.tcname = "倉頡三代".to_string();
    table.scname = "仓颉三代".to_string();

    let base_rows = extract_cin_chardef_rows(&base_content, true);
    let ext_rows = extract_cin_chardef_rows(&ext_content, true);

    let mut clean_entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut bucket_nfc_maps: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut base_nfc: HashSet<String> = HashSet::new();
    let mut dropped_pua = 0usize;
    let mut dropped_dup_base = 0usize;

    // Pass 1: Load curated base `cj.cin` first so leading order & canonical codes win.
    for (k, v) in base_rows {
        if is_private_use_tofu(&v) {
            dropped_pua += 1;
            continue;
        }
        let is_az = !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase());
        if is_az {
            base_nfc.insert(normalize_nfc(&v));
        }
        let bucket = clean_entries.entry(k.clone()).or_default();
        let nfc_pos = bucket_nfc_maps.entry(k).or_default();
        push_bucket_dedup_nfc(bucket, nfc_pos, v);
    }

    // Pass 2: Merge extended `cj-ext.cin`, skipping PUA tofu and duplicate `a..=z` base chars.
    for (k, v) in ext_rows {
        if is_private_use_tofu(&v) {
            dropped_pua += 1;
            continue;
        }
        let is_az = !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase());
        if is_az && base_nfc.contains(&normalize_nfc(&v)) {
            dropped_dup_base += 1;
            continue;
        }
        let bucket = clean_entries.entry(k.clone()).or_default();
        let nfc_pos = bucket_nfc_maps.entry(k).or_default();
        push_bucket_dedup_nfc(bucket, nfc_pos, v);
    }

    // Guarantee `# -> ＃` is present even if upstream commented `#` lines differently.
    {
        let bucket = clean_entries.entry("#".to_string()).or_default();
        let nfc_pos = bucket_nfc_maps.entry("#".to_string()).or_default();
        if bucket.is_empty() {
            push_bucket_dedup_nfc(bucket, nfc_pos, "＃".to_string());
        }
    }

    table.entries = clean_entries;
    rebuild_cin_reverse(&mut table);
    println!(
        "[KeyKeyDbCooker] Cleaned Generic-cj-cin (MIT OpenVanilla cj.cin + cj-ext.cin): base_chars={}, dropped_pua={}, dropped_dup_base={}, codes={}",
        base_nfc.len(),
        dropped_pua,
        dropped_dup_base,
        table.entries.len()
    );
    Ok(table)
}

/// Cleans MIT OpenVanilla `simplex-ext.cin` (`Generic-simplex-cin`, 速成三代 / Quick 3):
/// sets authentic names, strips Unicode PUA tofu entries, deduplicates within each quick code
/// under NFC while preserving classic Quick 3 candidate order (`hi #1 == 凡`).
fn parse_and_clean_quick3_cin(openvanilla_dir: Option<&Path>) -> Result<CinTable, String> {
    let Some(path) = openvanilla_dir
        .map(|d| d.join("simplex-ext.cin"))
        .filter(|p| p.is_file())
    else {
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for &(k, vals) in &[
            ("a", &["日"][..]),
            ("aa", &["昌", "晶"][..]),
            ("hi", &["凡", "鬼"][..]),
            ("of", &["伙", "你", "係"][..]),
            ("ha", &["香"][..]),
            ("eu", &["港"][..]),
        ] {
            entries.insert(k.to_string(), vals.iter().map(|s| s.to_string()).collect());
        }
        let mut table = CinTable {
            id: "Generic-simplex-cin".to_string(),
            ename: "Quick 3".to_string(),
            cname: "速成三代".to_string(),
            tcname: "速成三代".to_string(),
            scname: "速成三代".to_string(),
            selkey: "123456789".to_string(),
            endkey: String::new(),
            case_sensitive: false,
            max_keystroke: None,
            auto_compose: None,
            keynames: build_cangjie_keynames(),
            entries,
            reverse: HashMap::new(),
        };
        rebuild_cin_reverse(&mut table);
        println!(
            "[KeyKeyDbCooker] Built pure-Rust MIT offline fallback Generic-simplex-cin (codes={})",
            table.entries.len()
        );
        return Ok(table);
    };

    let mut table = CinTable::parse_file("Generic-simplex-cin", &path)?;
    table.ename = "Quick 3".to_string();
    table.cname = "速成三代".to_string();
    table.tcname = "速成三代".to_string();
    table.scname = "速成三代".to_string();

    let mut dropped_pua = 0usize;
    let mut clean_entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (k, vals) in std::mem::take(&mut table.entries) {
        let mut bucket = Vec::new();
        let mut nfc_pos: HashMap<String, usize> = HashMap::new();
        for v in vals {
            if is_private_use_tofu(&v) || contains_legacy_brand(&v) {
                dropped_pua += 1;
                continue;
            }
            push_bucket_dedup_nfc(&mut bucket, &mut nfc_pos, v);
        }
        if !bucket.is_empty() {
            clean_entries.insert(k, bucket);
        }
    }
    table.entries = clean_entries;
    rebuild_cin_reverse(&mut table);
    println!(
        "[KeyKeyDbCooker] Cleaned Generic-simplex-cin (MIT OpenVanilla Quick 3): dropped_pua={}, codes={}",
        dropped_pua,
        table.entries.len()
    );
    Ok(table)
}

/// Bundled Keith Li personal Cantonese Jyutping table (`鬆馳粵拼 / RelaxHK`, MIT License).
/// Modified and maintained by Keith Li with relaxed spelling tolerance
/// accepting common Cantonese lazy-sound (`懶音`) variants. Preserves exact `%chardef` candidate order.
const RELAXHK_CIN_RAW: &str = include_str!("../../../DataTables/Relaxhk.cin");

fn build_relaxhk_cin() -> Result<CinTable, String> {
    let mut table = CinTable::parse_str("Generic-Relaxhk-cin", RELAXHK_CIN_RAW)?;
    table.ename = "RelaxHK".to_string();
    table.cname = "鬆馳粵拼".to_string();
    table.tcname = "鬆馳粵拼".to_string();
    table.scname = "松驰粤拼".to_string();
    rebuild_cin_reverse(&mut table);
    let pair_count: usize = table.entries.values().map(|v| v.len()).sum();
    println!(
        "[KeyKeyDbCooker] Bundled Keith Li Generic-Relaxhk-cin (鬆馳粵拼): codes={}, pairs={}",
        table.entries.len(),
        pair_count
    );
    Ok(table)
}

/// Bundled English-to-Traditional-Chinese table (`翻譯`, ~3,800 everyday words, MIT/Apache-2.0).
const EN2ZH_CIN_RAW: &str = include_str!("../../../DataTables/En2Zh.cin");

fn build_en2zh_cin() -> Result<CinTable, String> {
    let mut table = CinTable::parse_str("Generic-en2zh-cin", EN2ZH_CIN_RAW)?;
    table.ename = "翻譯".to_string();
    table.cname = "翻譯".to_string();
    table.tcname = "翻譯".to_string();
    table.scname = "翻译".to_string();
    rebuild_cin_reverse(&mut table);
    let pair_count: usize = table.entries.values().map(|v| v.len()).sum();
    println!(
        "[KeyKeyDbCooker] Bundled Generic-en2zh-cin (翻譯): words={}, pairs={}",
        table.entries.len(),
        pair_count
    );
    Ok(table)
}

/// Pure-Rust MIT auxiliary table: 32 ASCII punctuation identity pairs (`Punctuations-cj-halfwidth-cin`).
fn build_halfwidth_punctuations_cin() -> CinTable {
    const ASCII_PUNCTS: &[&str] = &[
        "!", "\"", "#", "$", "%", "&", "'", "(", ")", "*", "+", ",", "-", ".", "/",
        ":", ";", "<", "=", ">", "?", "@", "[", "\\", "]", "^", "_", "`", "{", "|", "}", "~",
    ];
    let mut keynames = BTreeMap::new();
    let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &p in ASCII_PUNCTS {
        keynames.insert(p.to_string(), p.to_string());
        entries.insert(p.to_string(), vec![p.to_string()]);
    }
    let mut table = CinTable {
        id: "Punctuations-cj-halfwidth-cin".to_string(),
        ename: "Punctuations-cj-halfwidth".to_string(),
        cname: "半形標點".to_string(),
        tcname: "半形標點".to_string(),
        scname: "半角标点".to_string(),
        selkey: "123456789".to_string(),
        endkey: String::new(),
        case_sensitive: false,
        max_keystroke: None,
        auto_compose: None,
        keynames,
        entries,
        reverse: HashMap::new(),
    };
    rebuild_cin_reverse(&mut table);
    table
}

/// Pure-Rust MIT auxiliary table: 32 ASCII punctuation pairs with full-width `, -> ，` and `. -> 。`
/// (`Punctuations-cj-mixedwidth-cin`).
fn build_mixedwidth_punctuations_cin() -> CinTable {
    let mut table = build_halfwidth_punctuations_cin();
    table.id = "Punctuations-cj-mixedwidth-cin".to_string();
    table.ename = "Punctuations-cj-mixedwidth".to_string();
    table.cname = "混合標點".to_string();
    table.tcname = "混合標點".to_string();
    table.scname = "混合标点".to_string();
    table.entries.insert(",".to_string(), vec!["，".to_string()]);
    table.entries.insert(".".to_string(), vec!["。".to_string()]);
    rebuild_cin_reverse(&mut table);
    table
}

/// Pure-Rust MIT auxiliary table: Zhuyinwen standalone Bopomofo shorthand correction
/// (`BopomofoCorrection-bopomofo-correction-cin`).
fn build_bopomofo_correction_cin() -> CinTable {
    const RULES: &[(&str, &[&str])] = &[
        ("ㄅ", &["不", "吧", "比", "把", "被"]),
        ("ㄆ", &["怕", "跑", "排", "配", "破"]),
        ("ㄇ", &["嗎", "麼", "沒", "每", "媽"]),
        ("ㄈ", &["發", "放", "分", "方", "飯"]),
        ("ㄉ", &["的", "地", "得", "到", "對"]),
        ("ㄊ", &["他", "她", "它", "太", "聽"]),
        ("ㄋ", &["呢", "你", "那", "哪", "能"]),
        ("ㄌ", &["了", "啦", "來", "裡", "累"]),
        ("ㄍ", &["個", "給", "跟", "過", "哥"]),
        ("ㄎ", &["可", "看", "快", "開", "靠"]),
        ("ㄏ", &["呵", "哈", "好", "很", "還"]),
        ("ㄐ", &["就", "家", "見", "叫", "幾"]),
        ("ㄑ", &["去", "起", "請", "前", "氣"]),
        ("ㄒ", &["想", "下", "小", "先", "寫"]),
        ("ㄓ", &["這", "知", "只", "真", "中"]),
        ("ㄔ", &["吃", "出", "常", "長", "超"]),
        ("ㄕ", &["是", "說", "什", "時", "上"]),
        ("ㄖ", &["人", "讓", "日", "熱", "然"]),
        ("ㄗ", &["在", "再", "做", "自", "早"]),
        ("ㄘ", &["才", "從", "次", "錯", "猜"]),
        ("ㄙ", &["所", "死", "三", "四", "算"]),
        ("ㄧ", &["一", "以", "已", "也", "要"]),
        ("ㄨ", &["我", "無", "為", "問", "完"]),
        ("ㄩ", &["有", "又", "與", "用", "遠"]),
        ("ㄚ", &["啊", "呀", "阿", "吖"]),
        ("ㄛ", &["喔", "哦", "噢"]),
        ("ㄜ", &["呃", "額", "惡"]),
        ("ㄝ", &["耶", "欸", "也"]),
        ("ㄞ", &["哎", "唉", "愛"]),
        ("ㄟ", &["欸", "誒", "哎"]),
        ("ㄠ", &["熬", "奧", "凹"]),
        ("ㄡ", &["喔", "歐", "偶"]),
        ("ㄢ", &["安", "暗", "按"]),
        ("ㄣ", &["嗯", "恩"]),
        ("ㄤ", &["昂", "骯"]),
        ("ㄥ", &["嗯", "哼"]),
        ("ㄦ", &["而", "兒", "二"]),
    ];
    let mut keynames = BTreeMap::new();
    let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &(k, vals) in RULES {
        keynames.insert(k.to_string(), k.to_string());
        entries.insert(k.to_string(), vals.iter().map(|s| s.to_string()).collect());
    }
    let mut table = CinTable {
        id: "BopomofoCorrection-bopomofo-correction-cin".to_string(),
        ename: "BopomofoCorrection".to_string(),
        cname: "注音文校正".to_string(),
        tcname: "注音文校正".to_string(),
        scname: "注音文校正".to_string(),
        selkey: "123456789".to_string(),
        endkey: String::new(),
        case_sensitive: false,
        max_keystroke: None,
        auto_compose: None,
        keynames,
        entries,
        reverse: HashMap::new(),
    };
    rebuild_cin_reverse(&mut table);
    table
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Synthesizes 17 deduplicated trilingual standard Unicode Symbol Picker categories in pure MIT
/// Apple XML `<plist>` format (yielding 17 built-in + 1 User Defined = 18 categories at runtime,
/// starting with `常用符號` / `常用符号` / `Common` and ending with list-mode `顏文字` / `Emoticons`).
fn build_mit_canned_messages_xml() -> String {
    struct BuiltinSymCat {
        zh_hk: &'static str,
        zh_cn: &'static str,
        en: &'static str,
        is_button_list: bool,
        items: &'static [&'static str],
    }

    const CATS: &[BuiltinSymCat] = &[
        BuiltinSymCat {
            zh_hk: "常用符號",
            zh_cn: "常用符号",
            en: "Common",
            is_button_list: true,
            items: &[
                "，", "。", "、", "；", "：", "？", "！", "「", "」", "『",
                "』", "（", "）", "【", "】", "《", "》", "〈", "〉", "—",
                "…", "～", "·", "‧", "‘", "’", "“", "”", "※", "★",
                "☆", "○", "●", "◎", "◇", "◆", "□", "■", "△", "▲",
            ],
        },
        BuiltinSymCat {
            zh_hk: "標點符號",
            zh_cn: "标点符号",
            en: "Punctuation",
            is_button_list: true,
            items: &[
                "，", "、", "。", "．", "‧", "；", "：", "？", "！", "︰",
                "…", "‥", "﹐", "﹑", "﹒", "·", "﹔", "﹕", "﹖", "﹗",
                "｜", "–", "︱", "—", "︳", "╴", "︴", "﹏", "～", "＠",
                "＃", "＄", "％", "＆", "＊", "／", "＼", "＿", "＾", "｀",
            ],
        },
        BuiltinSymCat {
            zh_hk: "括號引號",
            zh_cn: "括号引号",
            en: "Brackets & Quotes",
            is_button_list: true,
            items: &[
                "（", "）", "〔", "〕", "｛", "｝", "〈", "〉", "《", "》",
                "「", "」", "『", "』", "【", "】", "〖", "〗", "〝", "〞",
                "‘", "’", "“", "”", "‹", "›", "«", "»", "［", "］",
                "︵", "︶", "︷", "︸", "︹", "︺", "︻", "︼", "︽", "︾",
            ],
        },
        BuiltinSymCat {
            zh_hk: "箭頭方向",
            zh_cn: "箭头方向",
            en: "Arrows",
            is_button_list: true,
            items: &[
                "←", "↑", "→", "↓", "↔", "↕", "↖", "↗", "↘", "↙",
                "⇐", "⇑", "⇒", "⇓", "⇔", "⇕", "➔", "➜", "➝", "➞",
                "➡", "⬅", "⬆", "⬇", "↩", "↪", "↺", "↻", "⇄", "⇅",
                "⇆", "⇧", "⇩", "⇦", "⇨", "▶", "◀", "▲", "▼", "▸",
            ],
        },
        BuiltinSymCat {
            zh_hk: "數學符號",
            zh_cn: "数学符号",
            en: "Mathematics",
            is_button_list: true,
            items: &[
                "＋", "－", "×", "÷", "±", "＝", "≠", "≒", "≈", "≡",
                "＜", "＞", "≦", "≧", "≤", "≥", "∞", "∝", "√", "∛",
                "∫", "∬", "∮", "∑", "∏", "∂", "∇", "∴", "∵", "∠",
                "⊥", "∥", "△", "⊙", "∩", "∪", "∈", "∉", "⊂", "⊃",
            ],
        },
        BuiltinSymCat {
            zh_hk: "單位貨幣",
            zh_cn: "单位货币",
            en: "Units & Currency",
            is_button_list: true,
            items: &[
                "HK$", "US$", "＄", "¢", "£", "¥", "€", "₩", "₹", "₽",
                "฿", "₿", "％", "‰", "‱", "℃", "℉", "°", "′", "″",
                "㎜", "㎝", "㎞", "㎡", "㎥", "㎎", "㎏", "㎖", "㎗", "ℓ",
                "㎐", "㎑", "㎒", "㎓", "㎅", "㎆", "㎇", "№", "™", "©",
            ],
        },
        BuiltinSymCat {
            zh_hk: "序號數字",
            zh_cn: "序号数字",
            en: "Circled Numbers",
            is_button_list: true,
            items: &[
                "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩",
                "⑪", "⑫", "⑬", "⑭", "⑮", "⑯", "⑰", "⑱", "⑲", "⑳",
                "⑴", "⑵", "⑶", "⑷", "⑸", "⑹", "⑺", "⑻", "⑼", "⑽",
                "⒈", "⒉", "⒊", "⒋", "⒌", "⒍", "⒎", "⒏", "⒐", "⒑",
            ],
        },
        BuiltinSymCat {
            zh_hk: "羅馬漢字數字",
            zh_cn: "罗马汉字数字",
            en: "Roman & CJK Numerals",
            is_button_list: true,
            items: &[
                "Ⅰ", "Ⅱ", "Ⅲ", "Ⅳ", "Ⅴ", "Ⅵ", "Ⅶ", "Ⅷ", "Ⅸ", "Ⅹ",
                "Ⅺ", "Ⅻ", "ⅰ", "ⅱ", "ⅲ", "ⅳ", "ⅴ", "ⅵ", "ⅶ", "ⅷ",
                "ⅸ", "ⅹ", "㈠", "㈡", "㈢", "㈣", "㈤", "㈥", "㈦", "㈧",
                "㈨", "㈩", "壹", "貳", "參", "肆", "伍", "陸", "柒", "捌",
            ],
        },
        BuiltinSymCat {
            zh_hk: "幾何圖形",
            zh_cn: "几何图形",
            en: "Geometric Shapes",
            is_button_list: true,
            items: &[
                "○", "●", "◎", "◇", "◆", "□", "■", "△", "▲", "▽",
                "▼", "◁", "◀", "▷", "▶", "☆", "★", "◊", "◌", "◍",
                "◐", "◑", "◒", "◓", "◢", "◣", "◤", "◥", "▪", "▫",
                "▬", "▭", "▮", "▯", "⬟", "⬠", "⬡", "⬢", "◯", "◉",
            ],
        },
        BuiltinSymCat {
            zh_hk: "框線表格",
            zh_cn: "框线表格",
            en: "Box Drawing",
            is_button_list: true,
            items: &[
                "─", "│", "┌", "┐", "└", "┘", "├", "┤", "┬", "┴",
                "┼", "━", "┃", "┏", "┓", "┗", "┛", "┣", "┫", "┳",
                "┻", "╋", "═", "║", "╔", "╗", "╚", "╝", "╠", "╣",
                "╦", "╩", "╬", "╭", "╮", "╯", "╰", "╱", "╲", "╳",
            ],
        },
        BuiltinSymCat {
            zh_hk: "希臘字母",
            zh_cn: "希腊字母",
            en: "Greek Letters",
            is_button_list: true,
            items: &[
                "Α", "Β", "Γ", "Δ", "Ε", "Ζ", "Η", "Θ", "Ι", "Κ",
                "Λ", "Μ", "Ν", "Ξ", "Ο", "Π", "Ρ", "Σ", "Τ", "Υ",
                "Φ", "Χ", "Ψ", "Ω", "α", "β", "γ", "δ", "ε", "ζ",
                "η", "θ", "ι", "κ", "λ", "μ", "ν", "ξ", "ο", "π",
                "ρ", "σ", "τ", "υ", "φ", "χ", "ψ", "ω",
            ],
        },
        BuiltinSymCat {
            zh_hk: "平假名",
            zh_cn: "平假名",
            en: "Hiragana",
            is_button_list: true,
            items: &[
                "ぁ", "あ", "ぃ", "い", "ぅ", "う", "ぇ", "え", "ぉ", "お",
                "か", "が", "き", "ぎ", "く", "ぐ", "け", "げ", "こ", "ご",
                "さ", "ざ", "し", "じ", "す", "ず", "せ", "ぜ", "そ", "ぞ",
                "た", "だ", "ち", "ぢ", "っ", "つ", "づ", "て", "で", "と", "ど",
                "な", "に", "ぬ", "ね", "の",
                "は", "ば", "ぱ", "ひ", "び", "ぴ", "ふ", "ぶ", "ぷ", "へ", "べ", "ぺ", "ほ", "ぼ", "ぽ",
                "ま", "み", "む", "め", "も",
                "ゃ", "や", "ゅ", "ゆ", "ょ", "よ",
                "ら", "り", "る", "れ", "ろ",
                "ゎ", "わ", "ゐ", "ゑ", "を", "ん",
                "゛", "゜", "ゝ", "ゞ",
            ],
        },
        BuiltinSymCat {
            zh_hk: "片假名",
            zh_cn: "片假名",
            en: "Katakana",
            is_button_list: true,
            items: &[
                "ァ", "ア", "ィ", "イ", "ゥ", "ウ", "ェ", "エ", "ォ", "オ",
                "カ", "ガ", "キ", "ギ", "ク", "グ", "ケ", "ゲ", "コ", "ゴ",
                "サ", "ザ", "シ", "ジ", "ス", "ズ", "セ", "ゼ", "ソ", "ゾ",
                "タ", "ダ", "チ", "ヂ", "ッ", "ツ", "ヅ", "テ", "デ", "ト", "ド",
                "ナ", "ニ", "ヌ", "ネ", "ノ",
                "ハ", "バ", "パ", "ヒ", "ビ", "ピ", "フ", "ブ", "プ", "ヘ", "ベ", "ペ", "ホ", "ボ", "ポ",
                "マ", "ミ", "ム", "メ", "モ",
                "ャ", "ヤ", "ュ", "ユ", "ョ", "ヨ",
                "ラ", "リ", "ル", "レ", "ロ",
                "ヮ", "ワ", "ヰ", "ヱ", "ヲ", "ン", "ヴ", "ヵ", "ヶ",
                "ー", "ヽ", "ヾ",
            ],
        },
        BuiltinSymCat {
            zh_hk: "注音符號",
            zh_cn: "注音符号",
            en: "Bopomofo",
            is_button_list: true,
            items: &[
                "ㄅ", "ㄆ", "ㄇ", "ㄈ", "ㄉ", "ㄊ", "ㄋ", "ㄌ", "ㄍ", "ㄎ",
                "ㄏ", "ㄐ", "ㄑ", "ㄒ", "ㄓ", "ㄔ", "ㄕ", "ㄖ", "ㄗ", "ㄘ",
                "ㄙ", "ㄧ", "ㄨ", "ㄩ", "ㄚ", "ㄛ", "ㄜ", "ㄝ", "ㄞ", "ㄟ",
                "ㄠ", "ㄡ", "ㄢ", "ㄣ", "ㄤ", "ㄥ", "ㄦ", "ˊ", "ˇ", "ˋ",
                "˙",
            ],
        },
        BuiltinSymCat {
            zh_hk: "特殊記號",
            zh_cn: "特殊记号",
            en: "Special & Weather",
            is_button_list: true,
            items: &[
                "✓", "✔", "✕", "✖", "✗", "✘", "®", "©", "™", "§",
                "¶", "†", "‡", "•", "‣", "◦", "♠", "♥", "♦", "♣",
                "♤", "♡", "♢", "♧", "♩", "♪", "♫", "♬", "♭", "♯",
                "☀", "☁", "☂", "☃", "☄", "☎", "☏", "☑", "☒", "☕",
            ],
        },
        BuiltinSymCat {
            zh_hk: "全形英數",
            zh_cn: "全角英数",
            en: "Fullwidth Alphanumeric",
            is_button_list: true,
            items: &[
                "Ａ", "Ｂ", "Ｃ", "Ｄ", "Ｅ", "Ｆ", "Ｇ", "Ｈ", "Ｉ", "Ｊ",
                "Ｋ", "Ｌ", "Ｍ", "Ｎ", "Ｏ", "Ｐ", "Ｑ", "Ｒ", "Ｓ", "Ｔ",
                "Ｕ", "Ｖ", "Ｗ", "Ｘ", "Ｙ", "Ｚ", "０", "１", "２", "３",
                "４", "５", "６", "７", "８", "９",
            ],
        },
        BuiltinSymCat {
            zh_hk: "顏文字",
            zh_cn: "颜文字",
            en: "Emoticons",
            is_button_list: false,
            items: &[
                "😀", "😁", "😂", "🤣", "😊", "😇", "🙂", "😉", "😍", "🥰",
                "😘", "😋", "😜", "🤪", "🤔", "🤨", "😐", "😑", "🙄", "😏",
                "😌", "😴", "😮", "😲", "😳", "🥺", "😢", "😭", "😤", "😠",
                "😎", "🤓", "🥳", "🤩", "👍", "👎", "👏", "🙌", "🙏", "🤝",
                "❤️", "💛", "💚", "💙", "💜", "🔥", "✨", "🎉", "💯", "☕",
                "🍜", "🧋", "🥟", "🇭🇰", "(^_^)", "(^-^)", "(^o^)", "(^_~)", "(>_<)", "(T_T)",
                "(;_;)", "(-_-;)", "(・∀・)", "(´・ω・｀)", "( ´ ▽ ` )ﾉ", "\\(^o^)/", "o(^▽^)o", "m(_ _)m", "orz", "(づ｡◕‿‿◕｡)づ",
                "(ノ°ο°)ノ", "ヽ(✿ﾟ▽ﾟ)ノ", "(╯°□°）╯︵ ┻━┻", "¯\\_(ツ)_/¯",
            ],
        },
    ];

    assert_eq!(CATS.len(), 17);
    assert_eq!(CATS[10].items.len(), 48);
    assert_eq!(CATS[11].items.len(), 87);
    assert_eq!(CATS[11].items.last(), Some(&"ゞ"));
    assert_eq!(CATS[16].items.len(), 74);

    let mut xml = String::with_capacity(24_000);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<plist version=\"1.0\">\n<dict>\n  <key>CannedMessages</key>\n  <array>\n");
    for cat in CATS {
        xml.push_str("    <dict>\n      <key>Name</key>\n      <dict>\n");
        xml.push_str(&format!("        <key>zh_HK</key><string>{}</string>\n", xml_escape(cat.zh_hk)));
        xml.push_str(&format!("        <key>zh_TW</key><string>{}</string>\n", xml_escape(cat.zh_hk)));
        xml.push_str(&format!("        <key>zh_CN</key><string>{}</string>\n", xml_escape(cat.zh_cn)));
        xml.push_str(&format!("        <key>en</key><string>{}</string>\n", xml_escape(cat.en)));
        xml.push_str("      </dict>\n");
        if cat.is_button_list {
            xml.push_str("      <key>IsSymbolButtonList</key><string>true</string>\n");
            xml.push_str("      <key>Buttons</key>\n      <array>\n");
        } else {
            xml.push_str("      <key>IsSymbolButtonList</key><string>false</string>\n");
            xml.push_str("      <key>Messages</key>\n      <array>\n");
        }
        for &item in cat.items {
            xml.push_str(&format!("        <string>{}</string>\n", xml_escape(item)));
        }
        xml.push_str("      </array>\n    </dict>\n");
    }
    xml.push_str("  </array>\n</dict>\n</plist>\n");
    xml
}

fn rebuild_cin_reverse(cin: &mut CinTable) {
    cin.reverse.clear();
    for (k, vals) in &cin.entries {
        for v in vals {
            let rev = cin.reverse.entry(v.clone()).or_default();
            if !rev.contains(k) {
                rev.push(k.clone());
            }
        }
    }
}

/// Cooks license-cleared Cantonese linguistic data (`@C:`, `@CT:`, `@CA:`, `@CR:` unigrams +
/// Cantonese compound bigrams) and the 3 Hong Kong built-in `.cin` tables (`Generic-cj5-hk-cin`,
/// `Generic-simplex5-hk-cin`, `Generic-stroke5-cin`). Runs strictly AFTER Mandarin Passes 1–4b
/// so existing Mandarin Golden TC behavior remains 100% invariant.
fn cook_cantonese_and_hk_tables(
    cantonese_dir: Option<&Path>,
    cj3_fallback: &CinTable,
    unigrams: &mut BTreeMap<String, BTreeMap<String, (f32, f32)>>,
    bigrams: &mut BTreeMap<(String, String, String), (String, f32)>,
) -> Result<Vec<(CinTable, bool)>, String> {
    let mut hk_char_rank: HashMap<String, usize> = HashMap::with_capacity(24_000);
    let mut rev_readings: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut abbrev_buckets: HashMap<String, Vec<(f32, String)>> = HashMap::new();
    let mut phrase_tones: BTreeMap<String, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    let mut canto_derived_bigrams: Vec<(f32, String, String, String, String, f32)> = Vec::new();

    let mut push_rev = |ch: &str, toned: &str| {
        let list = rev_readings.entry(ch.to_string()).or_default();
        if list.len() < 8 && !list.iter().any(|x| x == toned) {
            list.push(toned.to_string());
        }
    };
    let mut record_phrase_tones = |bk: &str, word: &str, tones: &[Option<u8>]| {
        if word.chars().any(|c| c.is_ascii_whitespace() || c == ':' || c == '/') {
            return;
        }
        let mut ts = String::with_capacity(tones.len());
        for t in tones {
            match t {
                Some(d) if (1..=6).contains(d) => ts.push((b'0' + *d) as char),
                _ => return,
            }
        }
        phrase_tones
            .entry(bk.to_string())
            .or_default()
            .entry(word.to_string())
            .or_default()
            .insert(ts);
    };

    let mut canto_chars_added = 0usize;
    let mut canto_phrases_added = 0usize;

    // 1. YuetYam jyutping.txt (CC0-1.0, pre-sorted in empirical HK Cantonese frequency order)
    if let Some(dir) = cantonese_dir {
        let yy_path = dir.join("yuetyam_jyutping.txt");
        if yy_path.is_file() {
            let text =
                fs::read_to_string(&yy_path).map_err(|e| format!("read yuetyam_jyutping.txt: {e}"))?;
            let mut single_rank = 0usize;
            let mut phrase_rank = 0usize;

            for raw in text.lines() {
                let line = raw.trim_start_matches('\u{FEFF}').trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let (raw_word, syl_tokens): (&str, Vec<&str>) = if let Some((w, rest)) = line.split_once('\t') {
                    (w.trim(), rest.split_whitespace().collect())
                } else {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    if parts.len() < 2 {
                        continue;
                    }
                    (parts[0], parts[1..].to_vec())
                };
                if raw_word.is_empty()
                    || syl_tokens.is_empty()
                    || contains_legacy_brand(raw_word)
                    || is_private_use_tofu(raw_word)
                {
                    continue;
                }
                let normalized_word = normalize_nfc(&normalize_hk_yuetyam_word(raw_word));
                let word = normalized_word.as_str();
                if word.is_empty() || is_private_use_tofu(word) {
                    continue;
                }
                let chars: Vec<char> = word.chars().collect();
                if chars.len() > 6 || syl_tokens.len() != chars.len() {
                    continue;
                }
                let mut bases: Vec<String> = Vec::with_capacity(chars.len());
                let mut tones: Vec<Option<u8>> = Vec::with_capacity(chars.len());
                let mut valid = true;
                for tok in syl_tokens {
                    if let Some((b, t)) = split_jyutping_syllable(tok) {
                        bases.push(b);
                        tones.push(t);
                    } else {
                        valid = false;
                        break;
                    }
                }
                if !valid {
                    continue;
                }

                if chars.len() == 1 {
                    let r = single_rank;
                    single_rank += 1;
                    hk_char_rank.entry(word.to_string()).or_insert(r);
                    let score = (-2.10 - 1.25 * ((r as f64) + 1.0).log10()).clamp(-8.8, -2.10) as f32;
                    let q = format!("{CANTONESE_KEY_PREFIX}{}", bases[0]);
                    insert_unigram_max(unigrams, &q, word, score, -0.30);
                    if let Some(t) = tones[0] {
                        let tk = format!("{CANTONESE_TONED_PREFIX}{}{t}", bases[0]);
                        insert_unigram_max(unigrams, &tk, word, score, -0.30);
                        let toned = format!("{}{t}", bases[0]);
                        push_rev(word, &toned);
                    }
                    canto_chars_added += 1;
                } else {
                    let r = phrase_rank;
                    phrase_rank += 1;
                    let len_boost = 0.25 * ((chars.len() - 2) as f64);
                    let score = (-1.60 + len_boost - 1.10 * ((r as f64) + 1.0).log10())
                        .clamp(-7.8, -1.20) as f32;
                    let bk = bases.join("-");
                    let q = format!("{CANTONESE_KEY_PREFIX}{bk}");
                    insert_unigram_max(unigrams, &q, word, score, -0.25);
                    record_phrase_tones(&bk, word, &tones);
                    canto_phrases_added += 1;

                    // Record 2..=4 char initial abbreviation for top 45,000 empirical HK phrases.
                    if r < 45_000 && (2..=4).contains(&chars.len()) {
                        let abbrev: String = bases
                            .iter()
                            .filter_map(|b| b.as_bytes().first().map(|&c| c as char))
                            .collect();
                        if abbrev.len() == chars.len() {
                            abbrev_buckets
                                .entry(abbrev)
                                .or_default()
                                .push((score, word.to_string()));
                        }
                    }

                    // Extract contextual compound bigrams from top 3..=4-char Cantonese phrases.
                    if r < 35_000
                        && (chars.len() == 3 || chars.len() == 4)
                        && chars.iter().all(|&c| is_cjk_char(c))
                    {
                        let splits: &[(usize, usize)] = if chars.len() == 3 {
                            &[(2, 1), (1, 2)]
                        } else {
                            &[(2, 2)]
                        };
                        for &(l1, _) in splits {
                            let w1: String = chars[..l1].iter().collect();
                            let w2: String = chars[l1..].iter().collect();
                            let q1 = format!("{CANTONESE_KEY_PREFIX}{}", bases[..l1].join("-"));
                            let q2 = format!("{CANTONESE_KEY_PREFIX}{}", bases[l1..].join("-"));
                            let cond_prob = (score + 1.45).clamp(-3.0, -0.25);
                            canto_derived_bigrams.push((
                                score,
                                format!("{q1} {q2}"),
                                w1,
                                q2,
                                w2,
                                cond_prob,
                            ));
                        }
                    }
                }
            }
            println!(
                "[KeyKeyDbCooker] Merged YuetYam Cantonese (CC0-1.0): {canto_chars_added} char rows, {canto_phrases_added} phrase rows"
            );
        }

        // 2. Rime Cantonese chars (CC-BY-4.0, CanCLID) — high-coverage HK character readings & weights
        let rc_chars = dir.join("jyut6ping3.chars.dict.yaml");
        if rc_chars.is_file() {
            let text = fs::read_to_string(&rc_chars)
                .map_err(|e| format!("read jyut6ping3.chars.dict.yaml: {e}"))?;
            let mut in_body = false;
            let mut added = 0usize;
            for raw in text.lines() {
                let line = raw.trim_start_matches('\u{FEFF}').trim();
                if !in_body {
                    if line == "..." {
                        in_body = true;
                    }
                    continue;
                }
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() < 2 {
                    continue;
                }
                let raw_ch = cols[0].trim();
                let jp = cols[1].trim();
                if raw_ch.chars().count() != 1
                    || contains_legacy_brand(raw_ch)
                    || is_private_use_tofu(raw_ch)
                {
                    continue;
                }
                let ch_nfc = normalize_nfc(raw_ch);
                let ch = ch_nfc.as_str();
                if ch.chars().count() != 1 || is_private_use_tofu(ch) {
                    continue;
                }
                let Some((base, tone_opt)) = split_jyutping_syllable(jp) else {
                    continue;
                };
                let explicit_pct = cols
                    .get(2)
                    .and_then(|w| w.trim().trim_end_matches('%').parse::<f32>().ok());
                let pct = explicit_pct.unwrap_or(20.0).clamp(0.1, 100.0);
                // Calibrate below YuetYam top-tier so empirical HK frequency order stays primary.
                let mut gap_score = (-8.4 + 2.2 * (pct / 100.0)).clamp(-8.6, -6.1);
                // Penalize unweighted CJK Extension-A (`U+3400..U+4DBF`) and non-BMP rare glyphs
                // so obscure ghosts (`㠟`, `㰀`, `㴝`, `㑭`) never outrank everyday BMP HK characters (`嚟`, `俾`).
                if explicit_pct.is_none() {
                    if let Some(c) = ch.chars().next() {
                        let u = c as u32;
                        let is_rare_plane = (0x3400..=0x4DBF).contains(&u) || u > 0xFFFF;
                        if is_rare_plane && !is_common_hk_hkscs_char(c) {
                            gap_score = (gap_score - 2.4).clamp(-9.5, -6.1);
                        }
                    }
                }
                let q = format!("{CANTONESE_KEY_PREFIX}{base}");
                insert_unigram_max(unigrams, &q, ch, gap_score, -0.30);
                if let Some(t) = tone_opt {
                    let tk = format!("{CANTONESE_TONED_PREFIX}{base}{t}");
                    insert_unigram_max(unigrams, &tk, ch, gap_score, -0.30);
                    push_rev(ch, &format!("{base}{t}"));
                }
                added += 1;
            }
            println!("[KeyKeyDbCooker] Merged Rime Cantonese chars (CC-BY-4.0): {added} rows");
        }

        // 3. Rime Cantonese words (CC-BY-4.0, CanCLID) — rich HK colloquial lexicon (`搭𨋢`, `搞掂`, ...)
        let rc_words = dir.join("jyut6ping3.words.dict.yaml");
        if rc_words.is_file() {
            let text = fs::read_to_string(&rc_words)
                .map_err(|e| format!("read jyut6ping3.words.dict.yaml: {e}"))?;
            let mut in_body = false;
            let mut added = 0usize;
            for raw in text.lines() {
                let line = raw.trim_start_matches('\u{FEFF}').trim();
                if !in_body {
                    if line == "..." {
                        in_body = true;
                    }
                    continue;
                }
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() < 2 {
                    continue;
                }
                let raw_word = cols[0].trim();
                let syls: Vec<&str> = cols[1].split_whitespace().collect();
                if raw_word.is_empty()
                    || contains_legacy_brand(raw_word)
                    || is_private_use_tofu(raw_word)
                {
                    continue;
                }
                let word_nfc = normalize_nfc(raw_word);
                let word = word_nfc.as_str();
                if word.is_empty() || is_private_use_tofu(word) {
                    continue;
                }
                let chars: Vec<char> = word.chars().collect();
                if chars.len() < 2 || chars.len() > 6 || syls.len() != chars.len() {
                    continue;
                }
                let mut bases = Vec::with_capacity(chars.len());
                let mut tones = Vec::with_capacity(chars.len());
                let mut valid = true;
                for tok in syls {
                    if let Some((b, t)) = split_jyutping_syllable(tok) {
                        bases.push(b);
                        tones.push(t);
                    } else {
                        valid = false;
                        break;
                    }
                }
                if !valid {
                    continue;
                }
                let len_boost = 0.25 * ((chars.len() - 2) as f32);
                // Weight unweighted Rime words by constituent Hong Kong character frequency
                // so everyday HK expressions outrank rare chemical/archaic entries.
                let mut rank_sum: f64 = 0.0;
                for &c in &chars {
                    let eff_rank: f64 = if let Some(&r) = hk_char_rank.get(&c.to_string()) {
                        r as f64
                    } else if is_common_hk_hkscs_char(c) {
                        3_500.0
                    } else {
                        let u = c as u32;
                        if (0x4E00..=0x9FFF).contains(&u) {
                            12_000.0
                        } else {
                            35_000.0
                        }
                    };
                    rank_sum += eff_rank;
                }
                let avg_rank = rank_sum / (chars.len() as f64);
                let char_freq_adj =
                    (0.45 - 0.35 * ((avg_rank + 100.0).log10() - 2.0)).clamp(-1.20, 0.45) as f32;
                let gap_score = (-5.70 + len_boost + char_freq_adj).clamp(-6.9, -4.35);
                let bk = bases.join("-");
                let q = format!("{CANTONESE_KEY_PREFIX}{bk}");
                insert_unigram_max(unigrams, &q, word, gap_score, -0.25);
                record_phrase_tones(&bk, word, &tones);
                if (2..=4).contains(&chars.len()) {
                    let abbrev: String = bases
                        .iter()
                        .filter_map(|b| b.as_bytes().first().map(|&c| c as char))
                        .collect();
                    if abbrev.len() == chars.len() {
                        // Collect all candidates; final `@CA:` emission sorts by score descending
                        // before truncating so later alphabetical HK phrases are never starved.
                        abbrev_buckets
                            .entry(abbrev)
                            .or_default()
                            .push((gap_score, word.to_string()));
                    }
                }
                added += 1;
            }
            println!("[KeyKeyDbCooker] Merged Rime Cantonese words (CC-BY-4.0): {added} rows");
        }
    }

    // 4. Essential Hong Kong Cantonese baseline (guarantees online quality floor & offline `--from-source-only` support)
    const ESSENTIAL_CANTO_CHARS: &[(&str, &str, f32)] = &[
        ("我", "ngo5", -2.15), ("係", "hai6", -2.20), ("你", "nei5", -2.22), ("佢", "keoi5", -2.25),
        ("唔", "m4", -2.28), ("嘅", "ge3", -2.30), ("有", "jau5", -2.32), ("冇", "mou5", -2.35),
        ("一", "jat1", -2.25), ("日", "jat6", -2.75), ("兩", "loeng5", -2.65), ("個", "go3", -2.40),
        ("人", "jan4", -2.45), ("為", "wai4", -2.38), ("為", "wai6", -2.42),
        ("嚟", "lai4", -2.36), ("嚟", "lei4", -3.25), ("俾", "bei2", -2.42),
        ("嗰", "go2", -2.42), ("啲", "di1", -2.38), ("咗", "zo2", -2.36), ("嘢", "je5", -2.42),
        ("喺", "hai2", -2.38), ("咁", "gam2", -2.45), ("咁", "gam3", -2.48), ("乜", "mat1", -2.55),
        ("咩", "me1", -2.58), ("呢", "nei1", -2.48), ("呢", "ni1", -2.50), ("呢", "ne1", -2.55),
        ("點", "dim2", -2.52), ("解", "gaai2", -2.68), ("真", "zan1", -2.50), ("細", "sai3", -2.68),
        ("路", "lou6", -2.70), ("屋", "uk1", -2.68), ("企", "kei2", -2.72), ("依", "ji1", -2.75),
        ("家", "gaa1", -2.65), ("呃", "ngaak1", -2.85), ("呃", "ak1", -2.90),
        ("搵", "wan2", -2.65), ("睇", "tai2", -2.55), ("揀", "gaan2", -2.80), ("咪", "mai5", -2.75),
        ("過", "gwo3", -2.55), ("做", "zou6", -2.50), ("會", "wui5", -2.48), ("要", "jiu3", -2.48),
        ("同", "tung4", -2.52), ("都", "dou1", -2.42), ("就", "zau6", -2.45), ("得", "dak1", -2.48),
        ("香", "hoeng1", -2.70), ("港", "gong2", -2.68), ("講", "gong2", -2.72),
        ("廣", "gwong2", -2.85), ("東", "dung1", -2.80), ("話", "waa2", -2.78), ("該", "goi1", -2.95),
        ("晒", "saai3", -2.80), ("搭", "daap3", -3.00), ("𨋢", "lip1", -3.20), ("搞", "gaau2", -2.95),
        ("掂", "dim6", -2.85), ("張", "zoeng1", -2.95), ("學", "hok6", -2.85), ("友", "jau5", -3.00),
        ("女", "neoi5", -2.88), ("哋", "dei6", -2.65), ("本", "bun2", -2.90), ("粵", "jyut6", -3.00),
        ("語", "jyu5", -2.95), ("多", "do1", -2.60), ("謝", "ze6", -2.95), ("對", "deoi3", -2.70),
        ("住", "zyu6", -2.85), ("問", "man6", -2.85), ("題", "tai4", -2.90), ("飲", "jam2", -2.95),
        ("茶", "caa4", -2.95), ("返", "faan1", -2.75), ("工", "gung1", -2.85), ("食", "sik6", -2.75),
        ("飯", "faan6", -2.95), ("五", "ng5", -2.95), ("爸", "baa1", -3.10), ("媽", "maa1", -3.10),
        ("馬", "maa5", -3.15), ("去", "heoi3", -2.55), ("出", "ceot1", -2.70), ("水", "seoi2", -2.80),
        ("月", "jyut6", -2.80), ("電", "din6", -2.85), ("腦", "nou5", -3.05), ("好", "hou2", -2.35),
        ("大", "daai6", -2.55), ("小", "siu2", -2.70), ("中", "zung1", -2.55), ("國", "gwok3", -2.65),
        ("九", "gau2", -2.75), ("龍", "lung4", -2.85), ("新", "san1", -2.68), ("界", "gaai3", -2.82),
        ("㗎", "gaa3", -2.75), ("喎", "wo3", -2.82), ("囉", "lo1", -2.80), ("啫", "ze1", -2.85),
        ("啩", "gwaa3", -2.95), ("邨", "cyun1", -2.95), ("埗", "bou2", -3.05),
    ];
    for (idx, &(ch, toned, sc)) in ESSENTIAL_CANTO_CHARS.iter().enumerate() {
        let floor_rank = idx + 120;
        hk_char_rank
            .entry(ch.to_string())
            .and_modify(|r| {
                if *r > floor_rank {
                    *r = floor_rank;
                }
            })
            .or_insert(floor_rank);
        if let Some((base, Some(t))) = split_jyutping_syllable(toned) {
            let q = format!("{CANTONESE_KEY_PREFIX}{base}");
            insert_unigram_floor(unigrams, &q, ch, sc, -0.30);
            let tk = format!("{CANTONESE_TONED_PREFIX}{base}{t}");
            insert_unigram_floor(unigrams, &tk, ch, sc, -0.30);
            push_rev(ch, toned);
        }
    }
    // Guarantee modern standard HK forms strictly outrank archaic/Simplified variants in Cangjie5/Quick5/Stroke5.
    for &(std_ch, archaic_ch) in &[
        ("為", "爲"),
        ("吃", "喫"),
        ("個", "个"),
        ("偽", "僞"),
        ("眾", "衆"),
    ] {
        let std_r = hk_char_rank.get(std_ch).copied();
        let arch_r = hk_char_rank.get(archaic_ch).copied();
        let best = match (std_r, arch_r) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => continue,
        };
        hk_char_rank.insert(std_ch.to_string(), best);
        if let Some(a) = arch_r {
            hk_char_rank.insert(archaic_ch.to_string(), a.max(best.saturating_add(5_000)));
        }
    }

    const ESSENTIAL_CANTO_PHRASES: &[(&str, &str, f32)] = &[
        ("香港", "hoeng1 gong2", -1.95),
        ("香港人", "hoeng1 gong2 jan4", -1.85),
        ("我係", "ngo5 hai6", -2.05),
        ("唔該", "m4 goi1", -2.00),
        ("唔該晒", "m4 goi1 saai3", -1.85),
        ("廣東話", "gwong2 dung1 waa2", -1.85),
        ("張學友", "zoeng1 hok6 jau5", -2.10),
        ("有冇", "jau5 mou5", -2.15),
        ("佢哋", "keoi5 dei6", -2.15),
        ("兩個", "loeng5 go3", -2.20),
        ("日本", "jat6 bun2", -2.20),
        ("搭𨋢", "daap3 lip1", -2.30),
        ("搞掂", "gaau2 dim6", -2.15),
        ("多謝", "do1 ze6", -2.15),
        ("對唔住", "deoi3 m4 zyu6", -2.10),
        ("冇問題", "mou5 man6 tai4", -2.10),
        ("粵語", "jyut6 jyu5", -2.20),
        ("飲茶", "jam2 caa4", -2.30),
        ("返工", "faan1 gung1", -2.30),
        ("放工", "fong3 gung1", -2.35),
        ("食飯", "sik6 faan6", -2.25),
        ("阿爸", "aa3 baa4", -2.35),
        ("爸爸", "baa4 baa1", -2.35),
        ("爸媽", "baa1 maa1", -2.40),
        ("電腦", "din6 nou5", -2.30),
        ("點解", "dim2 gaai2", -2.00),
        ("細路", "sai3 lou6", -2.15),
        ("細路仔", "sai3 lou6 zai2", -2.15),
        ("屋企", "uk1 kei2", -2.05),
        ("返屋企", "faan1 uk1 kei2", -2.05),
        ("返嚟", "faan1 lai4", -2.05),
        ("返嚟", "faan1 lei4", -2.08),
        ("出嚟", "ceot1 lai4", -2.05),
        ("出嚟", "ceot1 lei4", -2.08),
        ("過嚟", "gwo3 lai4", -2.10),
        ("過嚟", "gwo3 lei4", -2.12),
        ("真係", "zan1 hai6", -2.00),
        ("依個", "ji1 go3", -2.15),
        ("依家", "ji1 gaa1", -2.10),
        ("而家", "ji4 gaa1", -2.10),
        ("依啲", "ji1 di1", -2.18),
        ("呢個", "nei1 go3", -2.00),
        ("呢啲", "nei1 di1", -2.05),
        ("嗰個", "go2 go3", -2.05),
        ("嗰啲", "go2 di1", -2.08),
        ("只不過", "zi2 bat1 gwo3", -2.15),
        ("因為", "jan1 wai6", -2.00),
        ("以為", "ji5 wai4", -2.15),
        ("乜嘢", "mat1 je5", -2.10),
        ("點樣", "dim2 joeng2", -2.15),
        ("點算", "dim2 syun3", -2.25),
        ("唔好", "m4 hou2", -2.05),
        ("唔係", "m4 hai6", -2.00),
        ("唔知", "m4 zi1", -2.05),
        ("唔使", "m4 sai2", -2.10),
        ("九龍", "gau2 lung4", -2.15),
        ("新界", "san1 gaai3", -2.15),
        ("中環", "zung1 waan4", -2.15),
        ("旺角", "wong6 gok3", -2.15),
        ("銅鑼灣", "tung4 lo4 waan1", -2.10),
        ("尖沙咀", "zim1 saa1 zeoi2", -2.10),
        ("沙田", "saa1 tin4", -2.20),
        ("荃灣", "cyun4 waan1", -2.20),
        ("元朗", "jyun4 long5", -2.20),
        ("屯門", "tyun4 mun4", -2.20),
        ("觀塘", "gun1 tong4", -2.20),
        ("將軍澳", "zoeng1 gwan1 ou3", -2.15),
        ("大埔", "daai6 bou3", -2.25),
        ("葵涌", "kwai4 cung1", -2.25),
        ("深水埗", "sam1 seoi2 bou2", -2.20),
        ("灣仔", "waan1 zai2", -2.20),
        ("茶餐廳", "caa4 caan1 teng1", -2.25),
        ("菠蘿包", "bo1 lo4 baau1", -2.30),
        ("打邊爐", "daa2 bin1 lou4", -2.30),
        ("行街", "haang4 gaai1", -2.25),
        ("睇戲", "tai2 hei3", -2.25),
    ];
    for &(phrase, reading, sc) in ESSENTIAL_CANTO_PHRASES {
        let mut bases = Vec::new();
        let mut tones = Vec::new();
        for tok in reading.split_whitespace() {
            if let Some((b, t)) = split_jyutping_syllable(tok) {
                bases.push(b);
                tones.push(t);
            }
        }
        if bases.len() == phrase.chars().count() {
            let bk = bases.join("-");
            let q = format!("{CANTONESE_KEY_PREFIX}{bk}");
            insert_unigram_floor(unigrams, &q, phrase, sc, -0.25);
            record_phrase_tones(&bk, phrase, &tones);
            if (2..=4).contains(&bases.len()) {
                let abbrev: String = bases
                    .iter()
                    .filter_map(|b| b.as_bytes().first().map(|&c| c as char))
                    .collect();
                if abbrev.len() == bases.len() {
                    abbrev_buckets
                        .entry(abbrev)
                        .or_default()
                        .push((sc, phrase.to_string()));
                }
            }
        }
    }

    // Build `(char, base) -> {tones}` from finalized `@CR:` readings so `@CP:` emits the exact
    // minimal delta for compound changed-tone (`pinjam`) and polyphonic-character phrases.
    let mut char_base_tones: HashMap<(String, String), BTreeSet<u8>> =
        HashMap::with_capacity(rev_readings.len());
    for (ch, readings) in &rev_readings {
        for r in readings {
            if let Some((b, Some(t))) = split_jyutping_syllable(r) {
                char_base_tones
                    .entry((ch.clone(), b))
                    .or_default()
                    .insert(t);
            }
        }
    }

    // Emit `@CR:<char>` reverse-lookup index (1 space-joined entry per char)
    let mut rev_cnt = 0usize;
    for (ch, readings) in rev_readings {
        if !readings.is_empty() {
            let rk = format!("{CANTONESE_REV_PREFIX}{ch}");
            insert_unigram_max(unigrams, &rk, &readings.join(" "), 0.0, 0.0);
            rev_cnt += 1;
        }
    }

    // Emit `@CP:<bases>` exact-equivalence phrase-tone delta index (chunked <= 4096 bytes/entry).
    let mut cp_cnt = 0usize;
    for (bk, word_map) in phrase_tones {
        let bases: Vec<&str> = bk.split('-').collect();
        let mut tokens: Vec<String> = Vec::new();
        for (word, actual_tset) in word_map {
            let chars: Vec<char> = word.chars().collect();
            if chars.len() != bases.len() || actual_tset.is_empty() {
                continue;
            }
            let mut prod_size: usize = 1;
            let mut per_pos: Vec<Option<&BTreeSet<u8>>> = Vec::with_capacity(chars.len());
            for (ch, &b) in chars.iter().zip(bases.iter()) {
                let s = char_base_tones.get(&(ch.to_string(), b.to_string()));
                let len = s.map(|set| set.len()).unwrap_or(0);
                prod_size = prod_size.saturating_mul(len);
                per_pos.push(s);
            }
            let all_in = actual_tset.iter().all(|ts| {
                ts.bytes().zip(per_pos.iter()).all(|(tb, opt_s)| {
                    (b'1'..=b'6').contains(&tb)
                        && opt_s.map(|s| s.contains(&(tb - b'0'))).unwrap_or(false)
                })
            });
            if !(prod_size == actual_tset.len() && all_in) {
                let joined: Vec<&str> = actual_tset.iter().map(|s| s.as_str()).collect();
                tokens.push(format!("{word}:{}", joined.join("/")));
            }
        }
        if tokens.is_empty() {
            continue;
        }
        let cp_key = format!("{CANTONESE_PHRASE_TONES_PREFIX}{bk}");
        let mut chunk = String::new();
        for tok in tokens {
            if !chunk.is_empty() && chunk.len() + 1 + tok.len() > 4096 {
                insert_unigram_max(unigrams, &cp_key, &chunk, 0.0, 0.0);
                cp_cnt += 1;
                chunk.clear();
            }
            if !chunk.is_empty() {
                chunk.push(' ');
            }
            chunk.push_str(&tok);
        }
        if !chunk.is_empty() {
            insert_unigram_max(unigrams, &cp_key, &chunk, 0.0, 0.0);
            cp_cnt += 1;
        }
    }

    // Emit `@CA:<initials>` abbreviation index (top 16 highest-frequency phrases per key)
    let mut abbrev_cnt = 0usize;
    for (abbrev, mut items) in abbrev_buckets {
        items.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        let qk = format!("{CANTONESE_ABBREV_PREFIX}{abbrev}");
        let mut emitted = 0usize;
        let mut seen_w: HashSet<String> = HashSet::new();
        for (sc, word) in items {
            if seen_w.insert(word.clone()) {
                insert_unigram_max(unigrams, &qk, &word, sc, -0.25);
                emitted += 1;
                abbrev_cnt += 1;
                if emitted >= 16 {
                    break;
                }
            }
        }
    }

    // Emit top 20,000 Cantonese compound bigrams + core HK anchor bigrams
    canto_derived_bigrams.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.2.cmp(&b.2))
    });
    canto_derived_bigrams.truncate(20_000);
    let mut canto_bi_cnt = 0usize;
    for (_, full_q, w1, q2, w2, prob) in canto_derived_bigrams {
        if unigrams.get(&q2).map(|m| m.contains_key(&w2)).unwrap_or(false) {
            insert_bigram_max(bigrams, &full_q, &w1, &q2, &w2, prob);
            canto_bi_cnt += 1;
        }
    }
    for &(prev, q2, curr) in &[
        ("我係", "@C:hoeng-gong-jan", "香港人"),
        ("我係", "@C:hoeng-gong", "香港"),
        ("唔該", "@C:saai", "晒"),
    ] {
        insert_bigram_max(bigrams, &format!("@C:ctx {q2}"), prev, q2, curr, -0.35);
        canto_bi_cnt += 1;
    }

    println!(
        "[KeyKeyDbCooker] Cantonese lexicon cooked: @CR={rev_cnt}, @CP={cp_cnt}, @CA={abbrev_cnt}, canto_bigrams={canto_bi_cnt}"
    );

    // 5. Build Generic-cj5-hk-cin (`倉頡五代（香港）`, MIT Jackchows/Cangjie5)
    let cj_keynames = build_cangjie_keynames();
    let mut cj5_entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cj5_nfc_maps: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut cj5_loaded_from_file = false;
    if let Some(dir) = cantonese_dir {
        let cj5_path = dir.join("Cangjie5_HK.txt");
        if cj5_path.is_file() {
            let text =
                fs::read_to_string(&cj5_path).map_err(|e| format!("read Cangjie5_HK.txt: {e}"))?;
            let mut past_header = false;
            for raw in text.lines() {
                let line = raw.trim_start_matches('\u{FEFF}').trim();
                if !past_header {
                    if line.starts_with("----------") {
                        past_header = true;
                    }
                    continue;
                }
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 2 {
                    continue;
                }
                let c0 = cols[0];
                let c1 = cols[1];
                let is_cj = |s: &str| {
                    !s.is_empty() && s.len() <= 5 && s.bytes().all(|b| b.is_ascii_alphabetic())
                };
                let pair = if c0.chars().count() == 1 && !c0.is_ascii() && is_cj(c1) {
                    Some((c1.to_ascii_lowercase(), c0.to_string()))
                } else if is_cj(c0) && c1.chars().count() == 1 && !c1.is_ascii() {
                    Some((c0.to_ascii_lowercase(), c1.to_string()))
                } else {
                    None
                };
                if let Some((code, ch)) = pair {
                    if contains_legacy_brand(&ch) || is_private_use_tofu(&ch) {
                        continue;
                    }
                    let bucket = cj5_entries.entry(code.clone()).or_default();
                    let nfc_pos = cj5_nfc_maps.entry(code).or_default();
                    push_bucket_dedup_nfc(bucket, nfc_pos, ch);
                }
            }
            if !cj5_entries.is_empty() {
                cj5_loaded_from_file = true;
            }
        }
    }
    if !cj5_loaded_from_file {
        // Offline `--from-source-only` fallback: clone Cangjie 3 and overlay essential Cangjie 5 HK codes.
        cj5_entries = cj3_fallback.entries.clone();
        for &(code, ch) in &[
            ("qmb", "青"), ("yvwv", "裏"), ("tqu", "着"), ("hda", "香"), ("etcu", "港"),
            ("rhpu", "嘅"), ("oss", "佢"), ("rmmr", "唔"), ("rhai", "啲"), ("rkm", "咗"),
            ("hqi", "我"), ("ohvf", "係"), ("onf", "你"), ("cjjyt", "𨋢"),
        ] {
            let bucket = cj5_entries.entry(code.to_string()).or_default();
            if !bucket.iter().any(|x| x == ch) {
                bucket.insert(0, ch.to_string());
            }
        }
    }
    // Sort multi-item Cangjie 5 buckets by HK Cantonese frequency.
    for vals in cj5_entries.values_mut() {
        if vals.len() > 1 {
            let mut indexed: Vec<(usize, String)> = vals.drain(..).enumerate().collect();
            indexed.sort_by_key(|(idx, ch)| hk_sort_key(ch, &hk_char_rank, *idx));
            *vals = indexed.into_iter().map(|(_, ch)| ch).collect();
        }
    }

    let mut cj5_table = CinTable {
        id: "Generic-cj5-hk-cin".to_string(),
        ename: "Cangjie5HK".to_string(),
        cname: "倉頡五代（香港）".to_string(),
        tcname: "倉頡五代（香港）".to_string(),
        scname: "仓颉五代（香港）".to_string(),
        selkey: "123456789".to_string(),
        endkey: String::new(),
        case_sensitive: false,
        max_keystroke: None,
        auto_compose: None,
        keynames: cj_keynames.clone(),
        entries: cj5_entries,
        reverse: HashMap::new(),
    };
    rebuild_cin_reverse(&mut cj5_table);

    // 6. Derive Generic-simplex5-hk-cin (`速成五代（香港）`) from Cangjie 5 HK, sorted by HK frequency
    let mut q5_entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut q5_nfc_maps: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for (code, vals) in &cj5_table.entries {
        let b = code.as_bytes();
        let qkey = if b.len() <= 2 {
            code.clone()
        } else {
            let mut s = String::with_capacity(2);
            s.push(b[0] as char);
            s.push(b[b.len() - 1] as char);
            s
        };
        let bucket = q5_entries.entry(qkey.clone()).or_default();
        let nfc_pos = q5_nfc_maps.entry(qkey).or_default();
        for ch in vals {
            if is_private_use_tofu(ch) {
                continue;
            }
            push_bucket_dedup_nfc(bucket, nfc_pos, ch.clone());
        }
    }
    for vals in q5_entries.values_mut() {
        if vals.len() > 1 {
            let mut indexed: Vec<(usize, String)> = vals.drain(..).enumerate().collect();
            indexed.sort_by_key(|(idx, ch)| hk_sort_key(ch, &hk_char_rank, *idx));
            *vals = indexed.into_iter().map(|(_, ch)| ch).collect();
        }
    }
    let mut simplex5_table = CinTable {
        id: "Generic-simplex5-hk-cin".to_string(),
        ename: "Quick5HK".to_string(),
        cname: "速成五代（香港）".to_string(),
        tcname: "速成五代（香港）".to_string(),
        scname: "速成五代（香港）".to_string(),
        selkey: "123456789".to_string(),
        endkey: String::new(),
        case_sensitive: false,
        max_keystroke: None,
        auto_compose: None,
        keynames: cj_keynames,
        entries: q5_entries,
        reverse: HashMap::new(),
    };
    rebuild_cin_reverse(&mut simplex5_table);

    // 7. Build Generic-stroke5-cin (`五筆畫`, CC0-1.0 yuetyam/jyutping stroke.txt, canonical `hspnz`)
    let mut stroke_entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut stroke_nfc_maps: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut stroke_loaded_from_file = false;
    if let Some(dir) = cantonese_dir {
        let st_path = dir.join("stroke.txt");
        if st_path.is_file() {
            let text =
                fs::read_to_string(&st_path).map_err(|e| format!("read stroke.txt: {e}"))?;
            for raw in text.lines() {
                let line = raw.trim_start_matches('\u{FEFF}').trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 2 {
                    continue;
                }
                let pair = if cols[0].chars().count() == 1 && !cols[0].is_ascii() {
                    normalize_stroke_code(cols[1]).map(|c| (c, cols[0].to_string()))
                } else if cols[1].chars().count() == 1 && !cols[1].is_ascii() {
                    normalize_stroke_code(cols[0]).map(|c| (c, cols[1].to_string()))
                } else {
                    None
                };
                if let Some((code, ch)) = pair {
                    if contains_legacy_brand(&ch) || is_private_use_tofu(&ch) {
                        continue;
                    }
                    let bucket = stroke_entries.entry(code.clone()).or_default();
                    let nfc_pos = stroke_nfc_maps.entry(code).or_default();
                    push_bucket_dedup_nfc(bucket, nfc_pos, ch);
                }
            }
            if !stroke_entries.is_empty() {
                stroke_loaded_from_file = true;
            }
        }
    }
    if !stroke_loaded_from_file {
        // Offline `--from-source-only` essential 5-stroke fallback (canonical h=一 s=丨 p=丿 n=丶 z=乛)
        for &(code, ch) in &[
            ("h", "一"), ("hh", "二"), ("hhh", "三"), ("hs", "十"), ("pn", "人"),
            ("hpn", "大"), ("spn", "小"), ("szh", "口"), ("szhh", "日"), ("pzhh", "月"),
            ("hspn", "木"), ("szpn", "水"), ("nppn", "火"), ("hsh", "土"), ("szs", "山"),
            ("szhs", "中"), ("phspnszhh", "香"), ("nnhshhspnzszh", "港"),
            ("phshzpn", "我"), ("pspzspnh", "係"), ("pspzspn", "你"),
            ("pshzhh", "佢"), ("szhhszhsh", "唔"),
        ] {
            stroke_entries
                .entry(code.to_string())
                .or_default()
                .push(ch.to_string());
        }
    }
    for vals in stroke_entries.values_mut() {
        if vals.len() > 1 {
            let mut indexed: Vec<(usize, String)> = vals.drain(..).enumerate().collect();
            indexed.sort_by_key(|(idx, ch)| hk_sort_key(ch, &hk_char_rank, *idx));
            *vals = indexed.into_iter().map(|(_, ch)| ch).collect();
        }
    }
    let mut stroke5_table = CinTable {
        id: "Generic-stroke5-cin".to_string(),
        ename: "Stroke5".to_string(),
        cname: "五筆畫".to_string(),
        tcname: "五筆畫".to_string(),
        scname: "五笔画".to_string(),
        selkey: "123456789".to_string(),
        endkey: String::new(),
        case_sensitive: false,
        max_keystroke: None,
        auto_compose: None,
        keynames: build_stroke5_keynames(),
        entries: stroke_entries,
        reverse: HashMap::new(),
    };
    rebuild_cin_reverse(&mut stroke5_table);

    println!(
        "[KeyKeyDbCooker] HK system .cin tables cooked: cj5_hk={} keys, simplex5_hk={} keys, stroke5={} keys",
        cj5_table.entries.len(),
        simplex5_table.entries.len(),
        stroke5_table.entries.len()
    );

    Ok(vec![
        (cj5_table, true),
        (simplex5_table, false),
        (stroke5_table, true),
    ])
}

fn write_cin_table_to_sqlite(
    db: &SqliteDb,
    cin: &CinTable,
    create_value_index: bool,
) -> Result<(), String> {
    let tbl = &cin.id;
    let esc = tbl.replace('"', "\"\"");
    db.execute(&format!("DROP TABLE IF EXISTS \"{esc}\""))?;
    db.execute(&format!("CREATE TABLE \"{esc}\" (key TEXT, value TEXT)"))?;
    db.execute("BEGIN")?;
    {
        let mut ins = db.prepare(&format!("INSERT INTO \"{esc}\" (key, value) VALUES (?, ?)"))?;
        let mut insert_pair = |k: &str, v: &str| -> Result<(), String> {
            ins.reset();
            ins.bind_text(1, k)?;
            ins.bind_text(2, v)?;
            ins.step()?;
            Ok(())
        };
        if !cin.ename.is_empty() {
            insert_pair("__property_ename", &cin.ename)?;
        }
        if !cin.cname.is_empty() {
            insert_pair("__property_cname", &cin.cname)?;
        }
        if !cin.tcname.is_empty() {
            insert_pair("__property_tcname", &cin.tcname)?;
        }
        if !cin.scname.is_empty() {
            insert_pair("__property_scname", &cin.scname)?;
        }
        if !cin.selkey.is_empty() {
            insert_pair("__property_selkey", &cin.selkey)?;
        }
        if !cin.endkey.is_empty() {
            insert_pair("__property_endkey", &cin.endkey)?;
        }
        if cin.case_sensitive {
            insert_pair("__property_keep_key_case", "1")?;
        }
        if let Some(mk) = cin.max_keystroke {
            insert_pair("__property_max_keystroke", &mk.to_string())?;
        }
        if let Some(ac) = cin.auto_compose {
            insert_pair("__property_auto_compose", if ac { "1" } else { "0" })?;
        }
        for (kn, kv) in &cin.keynames {
            insert_pair(&format!("__property_keyname-{kn}"), kv)?;
        }
        for (k, vals) in &cin.entries {
            for v in vals {
                insert_pair(k, v)?;
            }
        }
    }
    db.execute("COMMIT")?;
    db.execute(&format!(
        "CREATE INDEX IF NOT EXISTS \"{esc}-index-on-key\" ON \"{esc}\" (key)"
    ))?;
    if create_value_index {
        db.execute(&format!(
            "CREATE INDEX IF NOT EXISTS \"{esc}-index-on-value\" ON \"{esc}\" (value)"
        ))?;
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    if let Some(parent) = args.output_db.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
        }
    }

    let db_path_str = args
        .output_db
        .to_str()
        .ok_or("non-UTF-8 output_db path")?;
    let db = SqliteDb::open_readwrite_create(db_path_str)?;
    db.execute("PRAGMA page_size = 8192")?;
    db.execute("PRAGMA synchronous = OFF")?;
    db.execute("PRAGMA journal_mode = MEMORY")?;

    let mut unigrams: BTreeMap<String, BTreeMap<String, (f32, f32)>> = BTreeMap::new();
    let mut bigrams: BTreeMap<(String, String, String), (String, f32)> = BTreeMap::new();

    if let Some(ref mc_dir) = args.mcbopomofo_dir {
        merge_mcbopomofo_corpus(mc_dir, &mut unigrams, &mut bigrams)?;
    }
    if let Some(ref of_tsv) = args.openformosa_bigrams {
        merge_openformosa_bigrams(of_tsv, &mut bigrams)?;
    }

    seed_offline_fallback_if_needed(args.openvanilla_dir.as_deref(), &mut unigrams, &mut bigrams)?;

    // Import BPMF + punctuations (MIT OpenVanilla or pure-Rust offline fallback)
    let (bpmf_cin, bpmf_fwd, bpmf_rev) =
        load_bpmf_tables_and_punctuations(args.openvanilla_dir.as_deref(), &mut unigrams)?;

    // 2026 Traditional Chinese Corpus Calibration (100% MIT / CC0-1.0 / Apache-2.0)
    apply_archaic_variant_guard(&mut unigrams, false);
    apply_combinatorial_fragment_cap(&mut unigrams);
    seed_curated_mandarin_phrases(&mut unigrams);
    seed_homophone_bigrams(&unigrams, &bpmf_rev, &mut bigrams);
    calibrate_and_prune_bigrams(&unigrams, &mut bigrams);

    // Import system .cin tables (MIT OpenVanilla Cangjie 3 & Quick 3 + pure-Rust MIT auxiliary tables)
    let mut system_cins = Vec::new();
    let mut system_cin_val_idx = Vec::new();
    system_cins.push(parse_and_clean_cangjie3_cin(args.openvanilla_dir.as_deref())?);
    system_cin_val_idx.push(true);
    system_cins.push(parse_and_clean_quick3_cin(args.openvanilla_dir.as_deref())?);
    system_cin_val_idx.push(false);
    system_cins.push(build_halfwidth_punctuations_cin());
    system_cin_val_idx.push(false);
    system_cins.push(build_mixedwidth_punctuations_cin());
    system_cin_val_idx.push(false);
    system_cins.push(build_bopomofo_correction_cin());
    system_cin_val_idx.push(false);

    // Cook license-cleared Cantonese lexicon & HK built-in `.cin` tables strictly AFTER
    // Mandarin calibration passes so Mandarin Golden TC scoring stays 100% invariant.
    let hk_tables = cook_cantonese_and_hk_tables(
        args.cantonese_dir.as_deref(),
        &system_cins[0],
        &mut unigrams,
        &mut bigrams,
    )?;
    for (tbl, val_idx) in hk_tables {
        system_cins.push(tbl);
        system_cin_val_idx.push(val_idx);
    }
    system_cins.push(build_relaxhk_cin()?);
    system_cin_val_idx.push(true);
    system_cins.push(build_en2zh_cin()?);
    system_cin_val_idx.push(true);
    // Enforce the archaic-variant guard across Cantonese `@C:` / `@CT:` buckets too so
    // `爲`/`僞`/`衆`/`喫`/`个` never outrank standard HK forms (`為`/`偽`/`眾`/`吃`/`個`).
    apply_archaic_variant_guard(&mut unigrams, true);

    // OpenCC tw2s maps
    let (tc2sc_stage0, tc2sc_stage1) = load_tc2sc_maps(args.opencc_dir.as_deref());

    // Associated phrases
    let assoc = build_associated_phrases(&unigrams);

    // Synthesize pure-MIT trilingual Unicode Symbol Picker categories (17 built-in + User Defined = 18)
    let canned_messages_xml = build_mit_canned_messages_xml();

    // -----------------------------------------------------------------------
    // 1. Write complete KeyKey.db via winsqlite3
    // -----------------------------------------------------------------------
    println!("[KeyKeyDbCooker] Writing KeyKey.db tables via winsqlite3...");
    db.execute("DROP TABLE IF EXISTS unigrams")?;
    db.execute("CREATE TABLE unigrams (qstring TEXT, current TEXT, probability REAL, backoff REAL)")?;
    db.execute("BEGIN")?;
    {
        let mut ins = db.prepare(
            "INSERT INTO unigrams (qstring, current, probability, backoff) VALUES (?, ?, ?, ?)",
        )?;
        for (q, vals) in &unigrams {
            for (cur, &(prob, back)) in vals {
                ins.reset();
                ins.bind_text(1, q)?;
                ins.bind_text(2, cur)?;
                ins.bind_f64(3, prob as f64)?;
                ins.bind_f64(4, back as f64)?;
                ins.step()?;
            }
        }
    }
    db.execute("COMMIT")?;
    db.execute("CREATE INDEX unigrams_index ON unigrams (qstring)")?;
    db.execute("CREATE INDEX unigrams_current_index ON unigrams (current)")?;

    db.execute("DROP TABLE IF EXISTS bigrams")?;
    db.execute("CREATE TABLE bigrams (qstring TEXT, previous TEXT, current TEXT, probability REAL)")?;
    db.execute("BEGIN")?;
    {
        let mut ins = db.prepare(
            "INSERT INTO bigrams (qstring, previous, current, probability) VALUES (?, ?, ?, ?)",
        )?;
        for ((prev, _cq, curr), (full_q, prob)) in &bigrams {
            ins.reset();
            ins.bind_text(1, full_q)?;
            ins.bind_text(2, prev)?;
            ins.bind_text(3, curr)?;
            ins.bind_f64(4, *prob as f64)?;
            ins.step()?;
        }
    }
    db.execute("COMMIT")?;
    db.execute("CREATE INDEX bigrams_index ON bigrams (qstring)")?;

    write_cin_table_to_sqlite(&db, &bpmf_cin, true)?;
    for (cin, &val_idx) in system_cins.iter().zip(system_cin_val_idx.iter()) {
        write_cin_table_to_sqlite(&db, cin, val_idx)?;
    }

    db.execute("DROP TABLE IF EXISTS associated_phrases")?;
    db.execute("CREATE TABLE associated_phrases (headchar TEXT, data TEXT)")?;
    db.execute("BEGIN")?;
    {
        let mut ins = db.prepare("INSERT INTO associated_phrases (headchar, data) VALUES (?, ?)")?;
        for (h, d) in &assoc {
            ins.reset();
            ins.bind_text(1, h)?;
            ins.bind_text(2, d)?;
            ins.step()?;
        }
    }
    db.execute("COMMIT")?;
    db.execute("CREATE INDEX associated_phrases_index ON associated_phrases (headchar)")?;

    db.execute("DROP TABLE IF EXISTS tc2sc_map")?;
    db.execute("CREATE TABLE tc2sc_map (stage INTEGER, src TEXT, dst TEXT)")?;
    db.execute("BEGIN")?;
    {
        let mut ins = db.prepare("INSERT INTO tc2sc_map (stage, src, dst) VALUES (?, ?, ?)")?;
        for (stage, map) in [(0i64, &tc2sc_stage0), (1i64, &tc2sc_stage1)] {
            for (s, d) in map {
                ins.reset();
                ins.bind_i64(1, stage)?;
                ins.bind_text(2, s)?;
                ins.bind_text(3, d)?;
                ins.step()?;
            }
        }
    }
    db.execute("COMMIT")?;

    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .to_string();
    db.execute("DROP TABLE IF EXISTS prepopulated_service_data")?;
    db.execute("CREATE TABLE prepopulated_service_data (key TEXT, value TEXT)")?;
    db.execute("BEGIN")?;
    {
        let mut ins =
            db.prepare("INSERT INTO prepopulated_service_data (key, value) VALUES (?, ?)")?;
        ins.bind_text(1, "canned_messages")?;
        ins.bind_text(2, &canned_messages_xml)?;
        ins.step()?;
        ins.reset();
        ins.bind_text(1, "canned_messages_timestamp")?;
        ins.bind_text(2, &now_ts)?;
        ins.step()?;
    }
    db.execute("COMMIT")?;
    db.execute(
        "CREATE INDEX prepopulated_service_data_index ON prepopulated_service_data (key)",
    )?;

    db.execute("DROP TABLE IF EXISTS cooked_information")?;
    db.execute("CREATE TABLE cooked_information (key TEXT, value TEXT)")?;
    {
        let mut ins = db.prepare("INSERT INTO cooked_information (key, value) VALUES (?, ?)")?;
        ins.bind_text(1, "version")?;
        ins.bind_text(2, &args.version)?;
        ins.step()?;
    }

    db.execute("ANALYZE")?;
    db.execute("VACUUM")?;

    let required_tables = [
        "unigrams",
        "bigrams",
        "associated_phrases",
        "Mandarin-bpmf-cin",
        "Generic-Relaxhk-cin",
        "Generic-en2zh-cin",
        "Generic-cj-cin",
        "Generic-simplex-cin",
        "Generic-cj5-hk-cin",
        "Generic-simplex5-hk-cin",
        "Generic-stroke5-cin",
        "Punctuations-cj-halfwidth-cin",
        "Punctuations-cj-mixedwidth-cin",
        "BopomofoCorrection-bopomofo-correction-cin",
        "tc2sc_map",
        "prepopulated_service_data",
        "cooked_information",
    ];
    for t in required_tables {
        let mut st = db.prepare(&format!("SELECT COUNT(*) FROM \"{t}\""))?;
        let count = if st.step()? == StepResult::Row {
            st.col_i64(0)
        } else {
            -1
        };
        println!("  table {t}: {count} rows");
        if count <= 0 {
            return Err(format!("table {t} is empty after cooking"));
        }
    }
    drop(db);

    // -----------------------------------------------------------------------
    // 2. Build & verify zero-copy memory-mapped binary KeyKeyLexicon.klm
    // -----------------------------------------------------------------------
    let klm_unigrams: BTreeMap<String, Vec<(String, f32, f32)>> = unigrams
        .into_iter()
        .map(|(q, m)| {
            let v = m.into_iter().map(|(c, (p, b))| (c, p, b)).collect();
            (q, v)
        })
        .collect();
    let klm_bigrams: Vec<(String, String, String, f32)> = bigrams
        .into_iter()
        .map(|((prev, cq, curr), (_, p))| (prev, cq, curr, p))
        .collect();

    let klm_bytes = write_klm_file(
        &args.klm_out,
        &KlmBuildInput {
            version: args.version.clone(),
            unigrams: klm_unigrams,
            bigrams: klm_bigrams,
            bpmf_fwd,
            bpmf_rev,
            assoc,
            tc2sc_stage0,
            tc2sc_stage1,
            system_cins,
            canned_messages_xml,
        },
    )?;

    // Self-verify KLM mmap header, full FNV-1a checksum, and counts
    let verify_store = LexiconStore::open_mmap(&args.klm_out)?;
    verify_store.verify_full_checksum()?;
    println!(
        "[KeyKeyDbCooker] Wrote & verified {} ({klm_bytes} bytes, unigrams={}, bigrams={}, version={})",
        args.klm_out.display(),
        verify_store.unigram_count(),
        verify_store.bigram_count(),
        verify_store.version()
    );
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("[KeyKeyDbCooker] ERROR: {err}");
        std::process::exit(1);
    }
}
