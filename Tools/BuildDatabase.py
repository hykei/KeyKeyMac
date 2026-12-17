#!/usr/bin/env python3
"""
BuildDatabase.py
Reproducible 2026 open-source lexicon builder for KeyKeyWin (Clean-room Windows 11 TSF IME, MIT License).

Default mode fetches and SHA-256 verifies 19 strictly permissive (MIT, CC0-1.0,
Apache-2.0, CC-BY-4.0; zero BSD-3-Clause) plain-text corpus artifacts:
  - MIT OpenVanilla classic `.cin` tables (`cj.cin`, `cj-ext.cin`, `simplex-ext.cin`, `bpmf-ext.cin`, `bpmf.cin`, `punctuations.cin`)
  - MIT McBopomofo 2026 Traditional Chinese corpus (`BPMFBase.txt`, `BPMFMappings.txt`, `phrase.occ`, `exclusion.txt`)
  - CC0-1.0 OpenFormosa Common Voice 25 Traditional Chinese bigrams (`bigrams.tsv`)
  - Apache-2.0 OpenCC TC->SC dictionaries (`TWVariantsRevPhrases.txt`, `TSPhrases.txt`, `TSCharacters.txt`)
  - CC0-1.0 YuetYam Cantonese frequency & 5-stroke datasets (`jyutping.txt`, `stroke.txt`; excludes `wordshk.txt`)
  - CC-BY-4.0 Rime Cantonese (CanCLID) character & phrase dictionaries (`jyut6ping3.chars.dict.yaml`, `jyut6ping3.words.dict.yaml`; excludes `ODbL` maps)
  - MIT Jackchows Cangjie 5 Hong Kong character table (`Cangjie5_HK.txt`)

License firewall: copyleft (`LGPL-2.1+` libchewing-data, `LGPL-3.0` rime-essay /
rime-cantonese-schemes / rime-stroke / rime-cangjie, `GPL-3.0`), non-commercial
(`words.hk` / `wordshk.txt`, `CC BY-NC`), `CC-BY-SA`, `ODbL-1.0`, and legacy
`BSD-3-Clause` upstream blobs are explicitly excluded from this MIT distribution.

Then invokes the pure-Rust `KeyKeyDbCooker.exe` (linked against Windows 11 inbox
`winsqlite3.dll`) to emit BOTH:
  1. `KeyKey.db` (SQLite lexicon for compatibility & PhraseBridge reading lookup)
  2. `KeyKeyLexicon.klm` (`"KKLM2026"` zero-copy `MapViewOfFile` binary lexicon)

Pass `--from-source-only` to explicitly cook strictly from the built-in
MIT pure-Rust fallback tables in `KeyKeyDbCooker.exe` with zero network access.
Default mode fails fast (non-zero exit) if any pinned corpus artifact cannot be fetched or verified.
"""

import argparse
import hashlib
import os
import pathlib
import shutil
import sqlite3
import struct
import subprocess
import sys
import urllib.error
import urllib.request

OPENVANILLA_COMMIT = "4a5ccb74df46db6872353456acd6dae8de73651b"
CHIAKEY_COMMIT = "53ffead237c292ae75ad3e62efb13351e0ee980a"
MCBOPOMOFO_COMMIT = "34fad8208fade9b6f99fe9961baaeb007c1f1bc4"
OPENCC_COMMIT = "4a864b33bb70ebd3254a05e332e8a8c64d3895b5"
YUETYAM_COMMIT = "d9bcc17fa49ae3398b68cae81e2188d568f7c614"
RIME_CANTONESE_COMMIT = "259f0e48bba840c3a2e0d117539e96937f3d89bc"
CANGJIE5_COMMIT = "c9b64e77951cba48bdfa5de8eaedd1a908666b9b"

# Strictly permissive (MIT / CC0-1.0 / Apache-2.0 / CC-BY-4.0; zero BSD-3-Clause) pinned artifacts only.
PINNED_ARTIFACTS = {
    "ov_cj_base": {
        "relpath": os.path.join("openvanilla", "cj.cin"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/OpenVanilla/{OPENVANILLA_COMMIT}/DataTables/cj.cin",
        "sha256": "3209aeee3c16f31a26275299e2f1a61e7d3ae0b42037dc571d64755fd4790c60",
    },
    "ov_cj_ext": {
        "relpath": os.path.join("openvanilla", "cj-ext.cin"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/OpenVanilla/{OPENVANILLA_COMMIT}/DataTables/cj-ext.cin",
        "sha256": "9304afe835bdfa530596e1e67a39a04b4bfdfd61b4800b2a11644a5e244f6a23",
    },
    "ov_simplex_ext": {
        "relpath": os.path.join("openvanilla", "simplex-ext.cin"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/OpenVanilla/{OPENVANILLA_COMMIT}/DataTables/simplex-ext.cin",
        "sha256": "8d925bfbd524dbc6042a1ce89912aadc17d8aa34109410a22948fd07c2d006e9",
    },
    "ov_bpmf_ext": {
        "relpath": os.path.join("openvanilla", "bpmf-ext.cin"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/OpenVanilla/{OPENVANILLA_COMMIT}/DataTables/bpmf-ext.cin",
        "sha256": "5242c6e813cf42710c82378376aa59df14047db2f13fd446ffe2e64f636dae1f",
    },
    "ov_bpmf": {
        "relpath": os.path.join("openvanilla", "bpmf.cin"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/OpenVanilla/{OPENVANILLA_COMMIT}/DataTables/bpmf.cin",
        "sha256": "ea999e843d99c96bfd185b49939865849a1d8004dc5725722a2cf5ac042aff94",
    },
    "ov_punctuations": {
        "relpath": os.path.join("openvanilla", "punctuations.cin"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/OpenVanilla/{OPENVANILLA_COMMIT}/DataTables/punctuations.cin",
        "sha256": "3da4de4e15a736533915c403df6da3b857a721fce54605ff0a9d90112003dc8d",
    },
    "mc_base": {
        "relpath": os.path.join("mcbopomofo", "BPMFBase.txt"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/McBopomofo/{MCBOPOMOFO_COMMIT}/Source/Data/BPMFBase.txt",
        "sha256": "0acea11158afb2d4bf6e81729b427c3807c377c9656f6438221ac510ccae29bd",
    },
    "mc_mappings": {
        "relpath": os.path.join("mcbopomofo", "BPMFMappings.txt"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/McBopomofo/{MCBOPOMOFO_COMMIT}/Source/Data/BPMFMappings.txt",
        "sha256": "0972cc95cce2fe50fb933a304305203def87e09361f0f7b9b23195cda7801a78",
    },
    "mc_occ": {
        "relpath": os.path.join("mcbopomofo", "phrase.occ"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/McBopomofo/{MCBOPOMOFO_COMMIT}/Source/Data/phrase.occ",
        "sha256": "a58542861974bb1284988e989c1ef3cf28a358a5461ebf57e1b21db916fd3f47",
    },
    "mc_exclusion": {
        "relpath": os.path.join("mcbopomofo", "exclusion.txt"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/openvanilla/McBopomofo/{MCBOPOMOFO_COMMIT}/Source/Data/exclusion.txt",
        "sha256": "d0d72eb220d31d5800658de8d788a9e2531b504e9f05ffe633fb11d43d217a3d",
    },
    "openformosa_bigrams": {
        "relpath": os.path.join("openformosa", "bigrams.tsv"),
        "license": "CC0-1.0",
        "url": f"https://raw.githubusercontent.com/chiakich/ChiaKey-Lexicon/{CHIAKEY_COMMIT}/sources/openformosa-common-voice-25-zh-tw/bigrams.tsv",
        "sha256": "c08cc0c7d04eca2a0a893cf2586b4977920c655366f5627966fad6c5896475b8",
    },
    "opencc_ts_chars": {
        "relpath": os.path.join("opencc", "TSCharacters.txt"),
        "license": "Apache-2.0",
        "url": f"https://raw.githubusercontent.com/BYVoid/OpenCC/{OPENCC_COMMIT}/data/dictionary/TSCharacters.txt",
        "sha256": "9ff46a7d30e5765375eb13d33f2b03a34d298913caf2b120380679f33ae1642d",
    },
    "opencc_ts_phrases": {
        "relpath": os.path.join("opencc", "TSPhrases.txt"),
        "license": "Apache-2.0",
        "url": f"https://raw.githubusercontent.com/BYVoid/OpenCC/{OPENCC_COMMIT}/data/dictionary/TSPhrases.txt",
        "sha256": "1b1e60a3d50492bc088bcd4372152570b5f0ccbe2ded0b66c90b6b8eeb5f849f",
    },
    "opencc_tw_rev": {
        "relpath": os.path.join("opencc", "TWVariantsRevPhrases.txt"),
        "license": "Apache-2.0",
        "url": f"https://raw.githubusercontent.com/BYVoid/OpenCC/{OPENCC_COMMIT}/data/dictionary/TWVariantsRevPhrases.txt",
        "sha256": "222cb0ad3088bedf95ebafb7e21ac15a8290c0b591731d654499a2db7308e536",
    },
    "yuetyam_jyutping": {
        "relpath": os.path.join("cantonese", "yuetyam_jyutping.txt"),
        "license": "CC0-1.0",
        "url": f"https://raw.githubusercontent.com/yuetyam/jyutping/{YUETYAM_COMMIT}/Modules/Preparing/Sources/Preparing/Resources/jyutping.txt",
        "sha256": "30d6722f0c4ba651e3d9cc0ac19bb9f60d7f1b6badc8cbbdfbe5b0449a32915a",
    },
    "yuetyam_stroke": {
        "relpath": os.path.join("cantonese", "stroke.txt"),
        "license": "CC0-1.0",
        "url": f"https://raw.githubusercontent.com/yuetyam/jyutping/{YUETYAM_COMMIT}/Modules/Preparing/Sources/Preparing/Resources/stroke.txt",
        "sha256": "293309af6dd642fb9c26ebe5b1dadc136cd4a52113c83389ce44d0c3cefb542a",
    },
    "rime_cantonese_chars": {
        "relpath": os.path.join("cantonese", "jyut6ping3.chars.dict.yaml"),
        "license": "CC-BY-4.0",
        "url": f"https://raw.githubusercontent.com/rime/rime-cantonese/{RIME_CANTONESE_COMMIT}/jyut6ping3.chars.dict.yaml",
        "sha256": "9b053a594c80eae76545bcdd83239884a49b1ba48b89ca0ab9e8daac79f33013",
    },
    "rime_cantonese_words": {
        "relpath": os.path.join("cantonese", "jyut6ping3.words.dict.yaml"),
        "license": "CC-BY-4.0",
        "url": f"https://raw.githubusercontent.com/rime/rime-cantonese/{RIME_CANTONESE_COMMIT}/jyut6ping3.words.dict.yaml",
        "sha256": "54d174ad2bb997e4a678b7b076b84e4dc5914481b32467cdea3b43e88b7d5474",
    },
    "cangjie5_hk": {
        "relpath": os.path.join("cantonese", "Cangjie5_HK.txt"),
        "license": "MIT",
        "url": f"https://raw.githubusercontent.com/Jackchows/Cangjie5/{CANGJIE5_COMMIT}/Cangjie5_HK.txt",
        "sha256": "2339b7dfc11d6675c6efe5e1d42ace576f4663328d6ef63f6d96a90a6f5f2252",
    },
}


class SeedIntegrityError(RuntimeError):
    """Raised when a downloaded corpus artifact fails pinned SHA-256 verification."""


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest().lower()


def fetch_verified_artifact(cache_dir: str, spec: dict) -> str:
    dest_path = os.path.join(cache_dir, spec["relpath"])
    os.makedirs(os.path.dirname(dest_path), exist_ok=True)
    expected_sha = spec["sha256"]

    if os.path.isfile(dest_path) and sha256_file(dest_path) == expected_sha:
        print(f"[BuildDatabase] Cached [{spec['license']}]: {spec['relpath']} ({expected_sha[:12]}...)")
        return dest_path

    print(f"[BuildDatabase] Downloading [{spec['license']}]: {spec['relpath']}...")
    req = urllib.request.Request(spec["url"], headers={"User-Agent": "KeyKeyWin-2026-Builder"})
    tmp_path = dest_path + ".download"
    with urllib.request.urlopen(req, timeout=120) as resp, open(tmp_path, "wb") as out:
        shutil.copyfileobj(resp, out)

    actual_sha = sha256_file(tmp_path)
    if actual_sha != expected_sha:
        os.remove(tmp_path)
        raise SeedIntegrityError(
            f"Pinned SHA-256 mismatch for {spec['relpath']}: expected {expected_sha}, got {actual_sha}"
        )

    os.replace(tmp_path, dest_path)
    with open(dest_path + ".sha256", "w", encoding="utf-8") as sf:
        sf.write(f"{expected_sha}  {os.path.basename(dest_path)}\n")
    print(f"[BuildDatabase] Verified SHA-256 ({actual_sha[:12]}...): {spec['relpath']}")
    return dest_path


def fnv1a64(data: bytes) -> int:
    h = 0xCBF29CE484222325
    prime = 0x00000100000001B3
    mask = 0xFFFFFFFFFFFFFFFF
    for b in data:
        h = ((h ^ b) * prime) & mask
    return h


def verify_cooked_artifacts(db_path: str, klm_path: str, from_source_only: bool = False) -> None:
    required_tables = [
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
    ]
    # Empirical full-corpus minimum row floors (built-in offline stub has <100 rows;
    # full cooked corpus has >100K unigrams/bigrams, >10K CJ5/CJ3 rows, >10K @C: Cantonese rows).
    full_build_table_floors = {
        "unigrams": 100000,
        "bigrams": 10000,
        "Generic-Relaxhk-cin": 11000,
        "Generic-en2zh-cin": 10000,
        "Generic-cj5-hk-cin": 50000,
        "Generic-cj-cin": 25000,
        "Generic-simplex5-hk-cin": 50000,
        "Generic-simplex-cin": 25000,
        "Generic-stroke5-cin": 50000,
    }
    conn = sqlite3.connect(pathlib.Path(db_path).resolve().as_uri() + "?mode=ro", uri=True)
    try:
        cur = conn.cursor()
        integrity = cur.execute("PRAGMA quick_check").fetchone()[0]
        if integrity != "ok":
            raise RuntimeError(f"SQLite quick_check failed: {integrity}")
        for tbl in required_tables:
            count = cur.execute(f'SELECT COUNT(*) FROM "{tbl}"').fetchone()[0]
            min_rows = 1 if from_source_only else full_build_table_floors.get(tbl, 1)
            if count < min_rows:
                raise RuntimeError(
                    f"Required table '{tbl}' has {count} rows (minimum required: {min_rows})"
                )
        if not from_source_only:
            canto_count = cur.execute(
                "SELECT COUNT(*) FROM unigrams WHERE qstring LIKE '@C:%'"
            ).fetchone()[0]
            if canto_count < 50000:
                raise RuntimeError(
                    f"Full lexicon build missing Cantonese corpus: only {canto_count} '@C:%' rows (minimum 50000)"
                )
        ver = cur.execute("SELECT value FROM cooked_information WHERE key = 'version'").fetchone()
        if not ver or not ver[0]:
            raise RuntimeError("Missing version in cooked_information")
        print(f"[BuildDatabase] SQLite integrity verified: {db_path} (version={ver[0]})")
    finally:
        conn.close()

    if not os.path.isfile(klm_path):
        raise RuntimeError(f"Missing KLM artifact: {klm_path}")
    actual_size = os.path.getsize(klm_path)
    with open(klm_path, "rb") as kf:
        klm_bytes = kf.read()
    if len(klm_bytes) < 48 or klm_bytes[:8] != b"KKLM2026":
        raise RuntimeError(f"Invalid KLM header magic in {klm_path}")
    fmt_ver, sec_cnt, total_bytes, expected_sum = struct.unpack_from("<IIQQ", klm_bytes, 8)
    uni_cnt, bi_cnt = struct.unpack_from("<II", klm_bytes, 40)
    if fmt_ver != 2 or sec_cnt != 11 or total_bytes != actual_size:
        raise RuntimeError(
            f"Corrupt KLM header: ver={fmt_ver} secs={sec_cnt} total={total_bytes} actual={actual_size}"
        )
    actual_sum = fnv1a64(memoryview(klm_bytes)[32:])
    if actual_sum != expected_sum:
        raise RuntimeError(
            f"KLM FNV-1a checksum mismatch: header=0x{expected_sum:016x} actual=0x{actual_sum:016x}"
        )
    if not from_source_only and (uni_cnt < 100000 or bi_cnt < 10000):
        raise RuntimeError(
            f"Full KLM lexicon failed minimum corpus threshold: unigrams={uni_cnt:,}, bigrams={bi_cnt:,} (minimum 100,000 / 10,000)"
        )
    print(
        f"[BuildDatabase] KLM mmap lexicon verified: {klm_path} "
        f"({actual_size:,} bytes, unigrams={uni_cnt:,}, bigrams={bi_cnt:,}, fnv1a=0x{actual_sum:016x})"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description="Build 2026 KeyKey.db + KeyKeyLexicon.klm for KeyKeyWin")
    parser.add_argument("--cooker", required=True, help="Path to pure-Rust KeyKeyDbCooker.exe")
    parser.add_argument("--repo-root", required=True, help="Repository root directory")
    parser.add_argument("--output", required=True, help="Output path for KeyKey.db")
    parser.add_argument("--klm-output", default=None, help="Output path for KeyKeyLexicon.klm")
    parser.add_argument("--cache-dir", default=None, help="Cache directory for pinned corpus artifacts")
    parser.add_argument("--version", default="1.0.8-win11-2026", help="Cooked lexicon version string")
    parser.add_argument("--from-source-only", action="store_true", help="Skip network corpus; cook strictly from built-in MIT fallback tables")
    args = parser.parse_args()

    cache_dir = args.cache_dir or os.path.join(args.repo_root, ".cache", "lexicon")

    out_db = os.path.abspath(args.output)
    out_klm = os.path.abspath(
        args.klm_output or os.path.join(os.path.dirname(out_db), "KeyKeyLexicon.klm")
    )
    os.makedirs(os.path.dirname(out_db), exist_ok=True)
    os.makedirs(os.path.dirname(out_klm), exist_ok=True)

    tmp_db = out_db + ".tmp"
    tmp_klm = out_klm + ".tmp"
    for p in (tmp_db, tmp_klm):
        if os.path.exists(p):
            os.remove(p)

    extra_flags = []
    if not args.from_source_only:
        fetched = {}
        try:
            for key, spec in PINNED_ARTIFACTS.items():
                fetched[key] = fetch_verified_artifact(cache_dir, spec)
        except SeedIntegrityError as exc:
            print(f"[BuildDatabase] ERROR: {exc}", file=sys.stderr)
            return 2
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            print(
                f"[BuildDatabase] ERROR: Remote/cached corpus failure ({exc}). "
                "Refusing silent degradation to offline stub; pass --from-source-only explicitly for a minimal fallback build.",
                file=sys.stderr,
            )
            return 3

        if len(fetched) != len(PINNED_ARTIFACTS):
            print(
                f"[BuildDatabase] ERROR: Incomplete pinned corpus set ({len(fetched)}/{len(PINNED_ARTIFACTS)}).",
                file=sys.stderr,
            )
            return 3

        if all(
            k in fetched
            for k in (
                "ov_cj_base",
                "ov_cj_ext",
                "ov_simplex_ext",
                "ov_bpmf_ext",
                "ov_bpmf",
                "ov_punctuations",
            )
        ):
            extra_flags.extend(["--openvanilla-dir", os.path.join(cache_dir, "openvanilla")])
        if all(k in fetched for k in ("mc_base", "mc_mappings", "mc_occ", "mc_exclusion")):
            extra_flags.extend(["--mcbopomofo-dir", os.path.join(cache_dir, "mcbopomofo")])
        if "openformosa_bigrams" in fetched:
            extra_flags.extend(["--openformosa-bigrams", fetched["openformosa_bigrams"]])
        if all(
            k in fetched
            for k in (
                "opencc_ts_chars",
                "opencc_ts_phrases",
                "opencc_tw_rev",
            )
        ):
            extra_flags.extend(["--opencc-dir", os.path.join(cache_dir, "opencc")])
        if all(
            k in fetched
            for k in (
                "yuetyam_jyutping",
                "yuetyam_stroke",
                "rime_cantonese_chars",
                "rime_cantonese_words",
                "cangjie5_hk",
            )
        ):
            extra_flags.extend(["--cantonese-dir", os.path.join(cache_dir, "cantonese")])

        if len(extra_flags) != 10:
            print(
                f"[BuildDatabase] ERROR: Missing corpus directory flags ({extra_flags}).",
                file=sys.stderr,
            )
            return 3

    cmd = [
        args.cooker,
        tmp_db,
        args.version,
        "--klm-out",
        tmp_klm,
    ] + extra_flags
    print(f"[BuildDatabase] Running: {' '.join(cmd)}")
    proc = subprocess.run(cmd, check=False)
    if proc.returncode != 0:
        for p in (tmp_db, tmp_klm):
            if os.path.exists(p):
                os.remove(p)
        return proc.returncode

    # Verify cooked artifacts and publish atomically as a consistent pair; always clean temp files.
    bak_db = out_db + ".prev_bak"
    had_prev_db = os.path.isfile(out_db)
    if os.path.exists(bak_db):
        os.remove(bak_db)
    try:
        verify_cooked_artifacts(tmp_db, tmp_klm, from_source_only=args.from_source_only)
        if had_prev_db:
            shutil.copy2(out_db, bak_db)
        os.replace(tmp_db, out_db)
        try:
            os.replace(tmp_klm, out_klm)
        except OSError:
            if had_prev_db and os.path.isfile(bak_db):
                os.replace(bak_db, out_db)
            elif os.path.isfile(out_db):
                os.remove(out_db)
            raise
    finally:
        if os.path.exists(bak_db):
            os.remove(bak_db)
        for p in (tmp_db, tmp_klm):
            if os.path.exists(p):
                os.remove(p)

    print(f"[BuildDatabase] Wrote {out_db} ({os.path.getsize(out_db):,} bytes)")
    print(f"[BuildDatabase] Wrote {out_klm} ({os.path.getsize(out_klm):,} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
