# KeyKeyMac

**KeyKey for macOS** — a fast, 100% offline, Cantonese-first Traditional Chinese Input Method (`InputMethodKit`) for macOS built in **Rust** with a native **SwiftUI** Preferences app.

> **Upstream Attribution:** KeyKeyMac is a macOS port and extension derived from **[KeyKeyWin](https://github.com/keithligh/KeyKeyWin)**, created by **Keith Li** ([keithli.com](https://keithli.com)) under the MIT License. KeyKeyMac reuses KeyKeyWin's clean-room zero-crate pure-Rust linguistic core (`EngineRust/`), `"KKLM2026"` zero-copy binary lexicon format, and reproducible 19-artifact permissive corpus pipeline, adapted for macOS with a native Rust `InputMethodKit` shell, SwiftUI Preferences, and the **翻譯** (English → Chinese) input method.

---

## Download & Install (Prebuilt Release)

Prebuilt `KeyKey.app` bundles (with the full cooked 19-artifact corpus + `翻譯` dictionary) are published under **[GitHub Releases](https://github.com/hykei/KeyKeyMac/releases/latest)** (rather than committed into Git history under `dist/`):

| Artifact | Description | Size |
| :--- | :--- | ---: |
| **[`KeyKeyMac-1.0.10-macos-arm64.zip`](https://github.com/hykei/KeyKeyMac/releases/download/v1.0.10/KeyKeyMac-1.0.10-macos-arm64.zip)** | Apple Silicon (`arm64`) `KeyKey.app` + embedded SwiftUI `KeyKeyPreferences.app` + `Install-KeyKeyMac.sh` | `~43 MiB` |
| [`SHA256SUMS.txt`](https://github.com/hykei/KeyKeyMac/releases/download/v1.0.10/SHA256SUMS.txt) | SHA-256 verification checksums | - |

```bash
unzip KeyKeyMac-1.0.10-macos-arm64.zip
cd KeyKeyMac-1.0.10-macos-arm64
./Install-KeyKeyMac.sh
```

Then enable **KeyKey** in **System Settings → Keyboard → Text Input → Input Sources → Edit… → `+` → Chinese, Traditional → KeyKey**. *(Log out and back in once if it does not appear immediately.)*

---

## Input Methods (10 Built-In + Custom `.cin`)

| Input Method | Identifier | Description |
| :--- | :--- | :--- |
| **智慧粵語 (Smart Cantonese)** | `SmartCantonese` | Continuous multi-syllable Cantonese Viterbi engine supporting **Yale** (default, `-h` low-register), **LSHK Jyutping**, **Sidney Lau (`劉錫祥`)**, and **EduHK (`教院拼音`)**; optional lazy-sound fuzzy mergers & `mgs → 唔該晒` initial abbreviations. |
| **鬆馳粵拼 (RelaxHK)** | `Generic-Relaxhk-cin` | Keith Li's bundled Cantonese `.cin` table (`DataTables/Relaxhk.cin`, 11,671 pairs) with relaxed `懶音` spelling tolerance. |
| **翻譯 (EN→ZH + 普通話 + 粵拼)** | `Generic-en2zh-cin` | Hybrid input method combining **English → Chinese translation** (3,800 everyday words, `good → 好`, `yes → 是的`, `he → 他` #1), **普通話拼音** (`he → 和/合/何/河`, `nihao → 你好`), and **廣東話拼音** (`ho → 可/何/河/賀/好`, `heunggong → 香港`), plus live English prefix preview (`compu → 電腦`). |
| **速成五代（香港）** | `Generic-simplex5-hk-cin` | Hong Kong 5th-gen Quick with HK glyphs, HKSCS coverage, and dynamic frequency ordering. |
| **倉頡五代（香港）** | `Generic-cj5-hk-cin` | Hong Kong 5th-gen Cangjie with `<head>*<tail>` wildcard priority. |
| **速成三代** | `Generic-simplex-cin` | Classic Quick 3 with zero PUA tofu glyphs. |
| **倉頡三代** | `Generic-cj-cin` | Classic Cangjie 3. |
| **五筆畫 (5-Stroke)** | `Generic-stroke5-cin` | Dual standard `hspnz` and HK `wsadz` keymaps with live prefix compose. |
| **好打注音 (Smart Phonetic)** | `SmartMandarin` | Continuous Traditional Chinese Bopomofo Viterbi engine (McBopomofo + OpenFormosa corpus). |
| **傳統注音 (Traditional Phonetic)** | `TraditionalMandarin` | Classic character-by-character Bopomofo. |
| **自訂 `.cin` 碼表** | `Generic-*-cin` | Drop UTF-8 / UTF-16 / Big5 `.cin` files into `~/Library/Application Support/KeyKey/DataTables/Generic/` or import via Preferences. |

---

## Architecture

- **`EngineRust/` (Pure Rust, 0 External Crates):** Cross-platform linguistic core (`keykey_engine`) and lexicon compiler (`KeyKeyDbCooker`). Uses a cross-platform `platform/` module linking strictly to macOS inbox `/usr/lib/libsqlite3.dylib`, `CoreFoundation.framework` (Unicode NFC & CP950/Big5), and POSIX `mmap(2)` / `localtime_r` (preserving Windows support in `platform/windows.rs`).
- **`KeyKeyMacIM/` (100% Pure-Rust macOS IMK Server):** Subclasses `IMKInputController` directly in Rust via `objc2` / `objc2-input-method-kit` / `objc2-app-kit`, calling `keykey_engine` directly without a C-ABI shim. Renders custom non-activating floating `NSPanel` windows for the candidate bar (Auto Light/Dark & Classic KeyKey Purple, Vertical & Horizontal) and 18-category Symbol Picker.
- **`KeyKeyPreferences/` (Native SwiftUI Preferences App):** Embedded inside `KeyKey.app/Contents/Helpers/KeyKeyPreferences.app`, statically linked with `libkeykey_engine.a` for WAL SQLite phrase editing (`SmartMandarinUserData.db`), atomic `.plist` settings, live candidate bar preview, and 1-click `.cin` import.

---

## Everyday macOS Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Shift` *(tap)* or `Caps Lock` | Toggle Chinese / English mode |
| `Ctrl + \` | Cycle enabled KeyKey input methods |
| `Space` | Commit #1 translation in **翻譯**; page or commit in other modes (configurable) |
| `1–9, 0` | Select candidate directly |
| `Shift + 1–9` *(or click / `↓`+`Enter`)* | Pick **聯想字** next-word prediction (enabled by default across all modes; typing any letter dismisses cleanly) |
| `Ctrl + Option + .` | Open 18-category Symbol & Snippet Picker |
| `Ctrl + Option + S` | Toggle Traditional / Simplified Chinese output (`OpenCC` TC→SC) |
| `Ctrl + Option + G` | Repeat last committed text |
| `Ctrl + 9` | Inline Evaluator calculator |

---

## Building and Installing from Source

### Prerequisites
- macOS 14+ (Apple Silicon or Intel) with **Xcode Command Line Tools** (`swiftc`, `clang`, `codesign`), **Rust** (`rustup` / `cargo`), and **Python 3**.

### Build, Cook, Test & Install

```bash
# 1. Run Rust unit tests (engine + macOS keymap)
cargo test --workspace

# 2. (Optional) Regenerate DataTables/En2Zh.cin from MIT ECDICT + Apache-2.0 OpenCC
python3 Tools/BuildEn2Zh.py

# 3. Build KeyKeyDbCooker and cook the full 19-artifact lexicon + En2Zh + RelaxHK
cargo build --release -p keykey_engine --bin KeyKeyDbCooker
python3 Tools/BuildDatabase.py \
  --cooker target/release/KeyKeyDbCooker \
  --repo-root . \
  --output build/data/Databases/KeyKey.db \
  --version 1.0.8-macos-2026

# 4. Build, bundle, and ad-hoc sign dist/KeyKey.app (with embedded KeyKeyPreferences.app)
./Tools/Build-KeyKeyMac.sh

# 5. Run headless end-to-end self-tests
./dist/KeyKey.app/Contents/MacOS/KeyKey --self-test
./dist/KeyKey.app/Contents/Helpers/KeyKeyPreferences.app/Contents/MacOS/KeyKeyPreferences --self-test

# 6. Install to ~/Library/Input Methods/KeyKey.app and register with macOS
./Packaging/macOS/Install-KeyKeyMac.sh
```

Then enable **KeyKey** in **System Settings → Keyboard → Text Input → Input Sources → Edit… → `+` → Chinese, Traditional → KeyKey**.

---

## License & Credits

- Licensed under the **MIT License** — see [`LICENSE.txt`](LICENSE.txt).
- Derived from **[KeyKeyWin](https://github.com/keithligh/KeyKeyWin)** by **Keith Li** ([keithli.com](https://keithli.com)).
- Complete third-party dataset and library attributions are listed in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
