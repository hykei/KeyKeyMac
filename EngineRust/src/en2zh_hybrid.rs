//! Unified hybrid candidate lookup for the `翻譯` (`Generic-en2zh-cin`) input method.
//!
//! Combines three offline sources from `KeyKeyLexicon.klm` in priority order:
//! 1. **翻譯 (English → Traditional Chinese)** exact matches from `En2Zh.cin`
//! 2. **普通話拼音 (Mandarin Hanyu Pinyin)** single- and multi-syllable matches from McBopomofo
//! 3. **廣東話拼音 (Cantonese Yale / Jyutping / RelaxHK)** single- and multi-syllable matches
//! 4. Secondary English translations & rare phonetic fallbacks (lower priority)
//! 5. English prefix preview when no exact match exists (e.g., `compu` → `電腦`).

use std::collections::{HashMap, HashSet};

use crate::cantonese::{self, CantoneseScheme, ToneFilter};
use crate::cin::CinTable;
use crate::klm::LexiconStore;
use crate::mandarin::{BopomofoSyllable, TONE1, TONE2, TONE3, TONE4, TONE5};

const ALL_MANDARIN_TONES: [u16; 5] = [TONE1, TONE2, TONE3, TONE4, TONE5];
const STRONG_PHONETIC_FLOOR: f32 = -6.85;
const DUAL_SOURCE_BONUS: f32 = 0.15;

/// Parses a single lowercase ASCII Hanyu Pinyin syllable strictly (round-trip validated).
pub fn parse_exact_hanyu_pinyin_syllable(raw: &str) -> Option<BopomofoSyllable> {
    if raw.is_empty() || raw.len() > 6 || !raw.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let syl = BopomofoSyllable::from_hanyu_pinyin(raw);
    if syl.is_empty() {
        return None;
    }
    // Round-trip validation guarantees `raw` is a complete valid Mandarin syllable
    // (rejects non-Mandarin strings like "good", "yes", "ho", or partial fragments).
    let canonical = syl.hanyu_pinyin_string(false, true);
    if canonical == raw {
        return Some(syl);
    }
    // Also accept `u:` / `yu` variants if canonical uses `v` (e.g., `nv`, `lv`)
    None
}

/// Returns all single-syllable Mandarin unigrams for a validated Hanyu Pinyin syllable across tones 1..=5.
fn lookup_mandarin_single(lexicon: &LexiconStore, raw: &str) -> Vec<(String, f32)> {
    let Some(base_syl) = parse_exact_hanyu_pinyin_syllable(raw) else {
        return Vec::new();
    };
    let mut best: HashMap<String, f32> = HashMap::new();
    for tone in ALL_MANDARIN_TONES {
        let q = base_syl.combine(BopomofoSyllable(tone)).absolute_order_string();
        for hit in lexicon.find_unigrams(&q) {
            best.entry(hit.value.to_string())
                .and_modify(|p| {
                    if hit.log_prob > *p {
                        *p = hit.log_prob;
                    }
                })
                .or_insert(hit.log_prob);
        }
    }
    let mut out: Vec<(String, f32)> = best.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Segments a lowercase ASCII string into up to `max_results` valid Hanyu Pinyin syllable sequences
/// (length 2..=4 syllables), preferring longer syllables first.
fn segment_hanyu_pinyin(input: &str, max_results: usize) -> Vec<Vec<BopomofoSyllable>> {
    if input.len() < 2 || input.len() > 24 || !input.bytes().all(|b| b.is_ascii_lowercase()) {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut current = Vec::new();

    fn dfs(
        s: &str,
        pos: usize,
        current: &mut Vec<BopomofoSyllable>,
        results: &mut Vec<Vec<BopomofoSyllable>>,
        max_results: usize,
    ) {
        if results.len() >= max_results {
            return;
        }
        if pos == s.len() {
            if current.len() >= 2 {
                results.push(current.clone());
            }
            return;
        }
        if current.len() >= 4 {
            return;
        }
        let max_len = 6.min(s.len() - pos);
        for len in (1..=max_len).rev() {
            let chunk = &s[pos..pos + len];
            if let Some(syl) = parse_exact_hanyu_pinyin_syllable(chunk) {
                current.push(syl);
                dfs(s, pos + len, current, results, max_results);
                current.pop();
                if results.len() >= max_results {
                    return;
                }
            }
        }
    }

    dfs(input, 0, &mut current, &mut results, max_results);
    results
}

/// Looks up multi-syllable Mandarin Pinyin phrases (2..=4 syllables, e.g. `nihao` → `你好`,
/// `zhongguo` → `中國`) directly against the zero-copy McBopomofo lexicon.
fn lookup_mandarin_multi(lexicon: &LexiconStore, raw: &str) -> Vec<(String, f32)> {
    let segs = segment_hanyu_pinyin(raw, 4);
    if segs.is_empty() {
        return Vec::new();
    }
    let mut best: HashMap<String, f32> = HashMap::new();

    for syls in segs {
        // Determine active tones per syllable (tones that actually exist in lexicon),
        // capped to top tones for 3-4 syllable words to keep lookup instant.
        let tone_cap = match syls.len() {
            2 => 5,
            3 => 3,
            _ => 2,
        };
        let mut active_tones_per_syl: Vec<Vec<String>> = Vec::with_capacity(syls.len());
        let mut possible = true;
        for &syl in &syls {
            let mut scored_tones: Vec<(String, f32)> = Vec::new();
            for tone in ALL_MANDARIN_TONES {
                let q = syl.combine(BopomofoSyllable(tone)).absolute_order_string();
                let hits = lexicon.find_unigrams(&q);
                if let Some(top) = hits.first() {
                    scored_tones.push((q, top.log_prob));
                }
            }
            if scored_tones.is_empty() {
                possible = false;
                break;
            }
            scored_tones.sort_by(|a, b| b.1.total_cmp(&a.1));
            scored_tones.truncate(tone_cap);
            active_tones_per_syl.push(scored_tones.into_iter().map(|(q, _)| q).collect());
        }
        if !possible {
            continue;
        }

        // Cartesian product of top active tone qstrings (<= 25 for 2-syl, <= 27 for 3-syl, <= 16 for 4-syl)
        let mut combos = vec![String::new()];
        for tone_qs in &active_tones_per_syl {
            let mut next = Vec::with_capacity(combos.len() * tone_qs.len());
            for prefix in &combos {
                for tq in tone_qs {
                    let mut joined = String::with_capacity(prefix.len() + tq.len());
                    joined.push_str(prefix);
                    joined.push_str(tq);
                    next.push(joined);
                }
            }
            combos = next;
        }

        for qstring in combos {
            for hit in lexicon.find_unigrams(&qstring) {
                best.entry(hit.value.to_string())
                    .and_modify(|p| {
                        if hit.log_prob > *p {
                            *p = hit.log_prob;
                        }
                    })
                    .or_insert(hit.log_prob);
            }
        }
    }

    let mut out: Vec<(String, f32)> = best.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Looks up single- and multi-syllable Mandarin Hanyu Pinyin matches.
pub fn lookup_mandarin_pinyin(lexicon: &LexiconStore, raw: &str) -> Vec<(String, f32)> {
    let mut best: HashMap<String, f32> = HashMap::new();
    for (v, p) in lookup_mandarin_single(lexicon, raw) {
        best.entry(v)
            .and_modify(|cur| {
                if p > *cur {
                    *cur = p;
                }
            })
            .or_insert(p);
    }
    for (v, p) in lookup_mandarin_multi(lexicon, raw) {
        // Multi-syllable exact phrases get a small boost over single-char collisions
        let boosted = p + 0.25;
        best.entry(v)
            .and_modify(|cur| {
                if boosted > *cur {
                    *cur = boosted;
                }
            })
            .or_insert(boosted);
    }
    let mut out: Vec<(String, f32)> = best.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

fn segment_cantonese_bases(
    scheme: CantoneseScheme,
    input: &str,
    max_results: usize,
) -> Vec<Vec<String>> {
    if input.len() < 2 || input.len() > 28 || !input.bytes().all(|b| b.is_ascii_lowercase()) {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut current = Vec::new();

    fn dfs(
        scheme: CantoneseScheme,
        s: &str,
        pos: usize,
        current: &mut Vec<String>,
        results: &mut Vec<Vec<String>>,
        max_results: usize,
    ) {
        if results.len() >= max_results {
            return;
        }
        if pos == s.len() {
            if current.len() >= 2 {
                results.push(current.clone());
            }
            return;
        }
        if current.len() >= 4 {
            return;
        }
        let max_len = 8.min(s.len() - pos);
        for len in (1..=max_len).rev() {
            let chunk = &s[pos..pos + len];
            let parsed = cantonese::parse_cantonese_syllable(scheme, chunk);
            if let Some(first) = parsed.first() {
                current.push(first.jyutping_base.clone());
                dfs(scheme, s, pos + len, current, results, max_results);
                current.pop();
                if results.len() >= max_results {
                    return;
                }
            }
        }
    }

    dfs(scheme, input, 0, &mut current, &mut results, max_results);
    results
}

/// Looks up single- and multi-syllable Cantonese matches across the user's Cantonese scheme
/// (default Yale), LSHK Jyutping, and optional RelaxHK supplement.
pub fn lookup_cantonese_pinyin(
    lexicon: &LexiconStore,
    relaxhk_cin: Option<&CinTable>,
    primary_scheme: CantoneseScheme,
    raw: &str,
) -> Vec<(String, f32)> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_lowercase()) {
        return Vec::new();
    }
    let mut schemes = vec![primary_scheme];
    if !schemes.contains(&CantoneseScheme::Yale) {
        schemes.push(CantoneseScheme::Yale);
    }
    if !schemes.contains(&CantoneseScheme::Jyutping) {
        schemes.push(CantoneseScheme::Jyutping);
    }

    let mut best: HashMap<String, f32> = HashMap::new();
    let mut insert_hit = |val: &str, score: f32| {
        best.entry(val.to_string())
            .and_modify(|cur| {
                if score > *cur {
                    *cur = score;
                }
            })
            .or_insert(score);
    };

    // 1. Single-syllable Cantonese hits
    for &scheme in &schemes {
        for parsed in cantonese::parse_cantonese_syllable(scheme, raw) {
            match parsed.tone {
                ToneFilter::Any => {
                    let key = format!("@C:{}", parsed.jyutping_base);
                    for hit in lexicon.find_unigrams(&key) {
                        insert_hit(hit.value, hit.log_prob);
                    }
                }
                ToneFilter::Exact(t) => {
                    let key = format!("@CT:{}{}", parsed.jyutping_base, t);
                    for hit in lexicon.find_unigrams(&key) {
                        insert_hit(hit.value, hit.log_prob);
                    }
                }
                ToneFilter::LowRegister => {
                    for t in 4u8..=6u8 {
                        let key = format!("@CT:{}{}", parsed.jyutping_base, t);
                        for hit in lexicon.find_unigrams(&key) {
                            insert_hit(hit.value, hit.log_prob);
                        }
                    }
                }
            }
        }
    }

    // 2. Multi-syllable Cantonese phrase hits (e.g. `heunggong` / `hoenggong` -> `香港`, `mgoi` -> `唔該`)
    for &scheme in &schemes {
        for bases in segment_cantonese_bases(scheme, raw, 4) {
            let key = format!("@C:{}", bases.join("-"));
            for hit in lexicon.find_unigrams(&key) {
                insert_hit(hit.value, hit.log_prob + 0.25);
            }
        }
    }

    // 3. RelaxHK relaxed-spelling supplement (placed gently below primary @C: hits unless absent)
    if let Some(rhk) = relaxhk_cin {
        for (idx, cand) in rhk.lookup_exact(raw).into_iter().take(8).enumerate() {
            let score = -6.15 - (idx as f32) * 0.08;
            insert_hit(&cand, score);
        }
    }

    let mut out: Vec<(String, f32)> = best.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Unified hybrid candidate resolver for `翻譯` (`Generic-en2zh-cin`).
///
/// Priority order:
/// - **Tier 1:** Primary English → Chinese (`翻譯`) exact translation(s)
/// - **Tier 2:** Strong 普通話拼音 + 廣東話拼音 matches ranked by corpus frequency
/// - **Tier 3:** Secondary English → Chinese meanings & rare phonetic fallbacks
/// - **Tier 4:** English prefix preview when no exact translation or phonetic match exists
pub fn lookup_en2zh_hybrid_candidates(
    lexicon: &LexiconStore,
    en2zh_cin: &CinTable,
    relaxhk_cin: Option<&CinTable>,
    canto_scheme: CantoneseScheme,
    eff_pat: &str,
    limit: usize,
) -> Vec<String> {
    if eff_pat.is_empty() || limit == 0 {
        return Vec::new();
    }

    let en2zh_exact = en2zh_cin.lookup_exact(eff_pat);
    let mandarin_hits = lookup_mandarin_pinyin(lexicon, eff_pat);
    let cantonese_hits = lookup_cantonese_pinyin(lexicon, relaxhk_cin, canto_scheme, eff_pat);

    // Merge Mandarin Pinyin + Cantonese by corpus `log_prob`, giving a small bonus when both agree.
    let mut merged_phonetic: HashMap<String, (f32, bool)> = HashMap::new();
    for (v, p) in mandarin_hits {
        merged_phonetic
            .entry(v)
            .and_modify(|(cur, _)| {
                if p > *cur {
                    *cur = p;
                }
            })
            .or_insert((p, false));
    }
    for (v, p) in cantonese_hits {
        merged_phonetic
            .entry(v)
            .and_modify(|(cur, both)| {
                *cur = cur.max(p) + DUAL_SOURCE_BONUS;
                *both = true;
            })
            .or_insert((p, false));
    }

    let mut phonetic_sorted: Vec<(String, f32)> = merged_phonetic
        .into_iter()
        .map(|(v, (p, _))| (v, p))
        .collect();
    phonetic_sorted.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut strong_phonetic: Vec<String> = Vec::new();
    let mut weak_phonetic: Vec<String> = Vec::new();
    for (v, p) in phonetic_sorted {
        if p >= STRONG_PHONETIC_FLOOR {
            strong_phonetic.push(v);
        } else {
            weak_phonetic.push(v);
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_unique = |cand: String, out: &mut Vec<String>| {
        if out.len() < limit && seen.insert(cand.clone()) {
            out.push(cand);
        }
    };

    if !en2zh_exact.is_empty() && !strong_phonetic.is_empty() {
        // Short syllables colliding with Pinyin/Cantonese (e.g. `he`, `go`, `man`) put the #1
        // primary English translation first, then surface Mandarin/Cantonese phonetic hits,
        // then secondary English translations and rare phonetic fallbacks.
        let primary_take = if eff_pat.len() <= 3 { 1 } else { 2 };
        for cand in en2zh_exact.iter().take(primary_take) {
            push_unique(cand.clone(), &mut out);
        }
        for cand in strong_phonetic {
            push_unique(cand, &mut out);
        }
        for cand in en2zh_exact.iter().skip(primary_take) {
            push_unique(cand.clone(), &mut out);
        }
        for cand in weak_phonetic {
            push_unique(cand, &mut out);
        }
    } else if !en2zh_exact.is_empty() {
        // Pure English words (e.g. `good`, `yes`, `hello`, `computer`): show all exact translations first.
        for cand in en2zh_exact {
            push_unique(cand, &mut out);
        }
        for cand in weak_phonetic {
            push_unique(cand, &mut out);
        }
    } else if !strong_phonetic.is_empty() || !weak_phonetic.is_empty() {
        // Pure Mandarin Pinyin or Cantonese (e.g. `ho`, `nihao`, `zhongguo`, `heunggong`, `mgoi`).
        for cand in strong_phonetic {
            push_unique(cand, &mut out);
        }
        for cand in weak_phonetic {
            push_unique(cand, &mut out);
        }
    } else if eff_pat.len() >= 2 {
        // Prefix fallback for incomplete English words (e.g. `compu` -> `電腦`, `tomorr` -> `明天`).
        let mut prefix_hits: Vec<(usize, String)> = Vec::new();
        for (k, vals) in en2zh_cin.entries.range(eff_pat.to_string()..) {
            if !k.starts_with(eff_pat) {
                break;
            }
            if let Some(first) = vals.first() {
                if seen.insert(first.clone()) {
                    prefix_hits.push((k.len(), first.clone()));
                    if prefix_hits.len() >= limit.saturating_mul(2).max(60) {
                        break;
                    }
                }
            }
        }
        prefix_hits.sort_by_key(|(len, _)| *len);
        for (_, v) in prefix_hits {
            if out.len() >= limit {
                break;
            }
            out.push(v);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::klm::{build_klm_bytes, KlmBuildInput};

    fn build_test_lexicon() -> LexiconStore {
        let mut unigrams: BTreeMap<String, Vec<(String, f32, f32)>> = BTreeMap::new();
        // Mandarin `he` (tone2: 6C, tone1: V3)
        let he2 = BopomofoSyllable::from_hanyu_pinyin("he")
            .combine(BopomofoSyllable(TONE2))
            .absolute_order_string();
        let he1 = BopomofoSyllable::from_hanyu_pinyin("he")
            .combine(BopomofoSyllable(TONE1))
            .absolute_order_string();
        unigrams.insert(
            he2,
            vec![
                ("和".to_string(), -3.02, -0.3),
                ("何".to_string(), -3.46, -0.3),
                ("河".to_string(), -4.04, -0.3),
            ],
        );
        unigrams.insert(he1, vec![("喝".to_string(), -4.27, -0.3)]);

        // Mandarin multi-syllable `nihao`
        let ni3 = BopomofoSyllable::from_hanyu_pinyin("ni")
            .combine(BopomofoSyllable(TONE3))
            .absolute_order_string();
        let hao3 = BopomofoSyllable::from_hanyu_pinyin("hao")
            .combine(BopomofoSyllable(TONE3))
            .absolute_order_string();
        unigrams.insert(ni3.clone(), vec![("你".to_string(), -2.1, -0.3)]);
        unigrams.insert(hao3.clone(), vec![("好".to_string(), -2.2, -0.3)]);
        unigrams.insert(format!("{ni3}{hao3}"), vec![("你好".to_string(), -2.0, -0.3)]);

        // Cantonese `@C:ho` and `@C:hoeng-gong`
        unigrams.insert(
            "@C:ho".to_string(),
            vec![
                ("可".to_string(), -5.12, -0.3),
                ("何".to_string(), -5.51, -0.3),
                ("河".to_string(), -5.73, -0.3),
            ],
        );
        unigrams.insert(
            "@C:hoeng-gong".to_string(),
            vec![("香港".to_string(), -1.95, -0.3)],
        );

        let bytes = build_klm_bytes(&KlmBuildInput {
            version: "hybrid-test".to_string(),
            unigrams,
            bigrams: Vec::new(),
            bpmf_fwd: BTreeMap::new(),
            bpmf_rev: BTreeMap::new(),
            assoc: BTreeMap::new(),
            tc2sc_stage0: BTreeMap::new(),
            tc2sc_stage1: BTreeMap::new(),
            system_cins: Vec::new(),
            canned_messages_xml: "<plist><dict><key>CannedMessages</key><array></array></dict></plist>".to_string(),
        })
        .unwrap();
        LexiconStore::from_owned_bytes(bytes).unwrap()
    }

    #[test]
    fn test_en2zh_hybrid_priority_he_ho_and_multisyllable() {
        let lex = build_test_lexicon();
        let cin = CinTable::parse_str(
            "Generic-en2zh-cin",
            "%gen_inp\n%ename 翻譯\n%chardef begin\nhe 他\nhe 男孩\nhe 雄性動物\ngood 好\ngood 良好\nyes 是的\ncomputer 電腦\n%chardef end\n",
        )
        .unwrap();

        // 1. "he": 翻譯 primary "他" FIRST, then Mandarin Pinyin ("和", "何", "河", "喝"),
        //    then lower-priority secondary 翻譯 ("男孩", "雄性動物").
        let c_he = lookup_en2zh_hybrid_candidates(&lex, &cin, None, CantoneseScheme::Yale, "he", 20);
        assert_eq!(c_he[0], "他", "expected 翻譯 '他' first for 'he', got {c_he:?}");
        let pos_he_py = c_he.iter().position(|c| c == "何").expect("'何' must appear for 'he'");
        let pos_sec_en = c_he
            .iter()
            .position(|c| c == "雄性動物")
            .expect("secondary translation preserved");
        assert!(
            pos_he_py < pos_sec_en,
            "Mandarin Pinyin '何' must outrank secondary 翻譯 '雄性動物': {c_he:?}"
        );

        // 2. "ho": Cantonese Pinyin ("可", "何", "河")
        let c_ho = lookup_en2zh_hybrid_candidates(&lex, &cin, None, CantoneseScheme::Yale, "ho", 20);
        assert!(c_ho.contains(&"何".to_string()), "expected Cantonese '何' for 'ho', got {c_ho:?}");

        // 3. "good" / "yes": Pure 翻譯 exact matches
        let c_good = lookup_en2zh_hybrid_candidates(&lex, &cin, None, CantoneseScheme::Yale, "good", 20);
        assert_eq!(c_good, vec!["好", "良好"]);

        // 4. Multi-syllable Mandarin Pinyin ("nihao") & Cantonese ("heunggong")
        let c_nihao = lookup_en2zh_hybrid_candidates(&lex, &cin, None, CantoneseScheme::Yale, "nihao", 20);
        assert_eq!(c_nihao.first().map(|s| s.as_str()), Some("你好"));
        let c_hk = lookup_en2zh_hybrid_candidates(&lex, &cin, None, CantoneseScheme::Yale, "heunggong", 20);
        assert_eq!(c_hk.first().map(|s| s.as_str()), Some("香港"));

        // 5. Prefix preview for incomplete English word ("compu")
        let c_compu = lookup_en2zh_hybrid_candidates(&lex, &cin, None, CantoneseScheme::Yale, "compu", 20);
        assert_eq!(c_compu.first().map(|s| s.as_str()), Some("電腦"));
    }
}
