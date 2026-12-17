# Third-Party Notices and License Attributions — KeyKeyMac

**KeyKeyMac** is a macOS port and extension derived from **[KeyKeyWin](https://github.com/keithligh/KeyKeyWin)** (created by **Keith Li**, MIT License) and is distributed under the **MIT License** (see `LICENSE.txt`).

KeyKeyMac preserves KeyKeyWin's strict permissive-only license firewall for all source code, bundled `.cin` tables, and cooked linguistic lexicons (`KeyKey.db` and `KeyKeyLexicon.klm`).

---

## 0. Upstream Project: KeyKeyWin (`MIT`)

- **Upstream Repository:** https://github.com/keithligh/KeyKeyWin
- **Original Author:** Keith Li (https://keithli.com, https://www.linkedin.com/in/keithlihk/)
- **Components Derived / Ported:** `EngineRust/` pure-Rust linguistic core & `KeyKeyDbCooker`, `Tools/BuildDatabase.py` 19-artifact corpus pipeline, and bundled `DataTables/Relaxhk.cin` (`鬆馳粵拼 / RelaxHK`).
- **Modifications in KeyKeyMac:** Refactored `EngineRust/src/win_ffi.rs` into a cross-platform `platform/` module with a zero-crate macOS backend (`libsqlite3`, `CoreFoundation`, POSIX `mmap`/`localtime_r`), added the pure-Rust macOS `InputMethodKit` shell (`KeyKeyMacIM/`), added the SwiftUI Preferences app (`KeyKeyPreferences/`), and added the `翻譯` English-to-Traditional-Chinese input method (`DataTables/En2Zh.cin` / `Generic-en2zh-cin`).
- **License:** MIT License (`Copyright (c) 2026 KeyKeyWin Contributors`).

---

## 1. OpenVanilla Classic `.cin` Data Tables (`MIT`)

- **Upstream:** `openvanilla/OpenVanilla` (commit `4a5ccb74df46db6872353456acd6dae8de73651b`)
- **Files Used:**
  - `DataTables/cj.cin` (SHA-256: `3209aeee3c16f31a26275299e2f1a61e7d3ae0b42037dc571d64755fd4790c60`)
  - `DataTables/cj-ext.cin` (SHA-256: `9304afe835bdfa530596e1e67a39a04b4bfdfd61b4800b2a11644a5e244f6a23`)
  - `DataTables/simplex-ext.cin` (SHA-256: `8d925bfbd524dbc6042a1ce89912aadc17d8aa34109410a22948fd07c2d006e9`)
  - `DataTables/bpmf-ext.cin` (SHA-256: `5242c6e813cf42710c82378376aa59df14047db2f13fd446ffe2e64f636dae1f`; also carries `# License：Public Domain` in its upstream file header within the MIT `openvanilla/OpenVanilla` repository)
  - `DataTables/bpmf.cin` (SHA-256: `ea999e843d99c96bfd185b49939865849a1d8004dc5725722a2cf5ac042aff94`)
  - `DataTables/punctuations.cin` (SHA-256: `3da4de4e15a736533915c403df6da3b857a721fce54605ff0a9d90112003dc8d`)
- **License:** MIT License

```text
MIT License

Copyright (c) 2004-2026 The OpenVanilla Project

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 2. Rime Cantonese Dictionary (`CC-BY-4.0`)

- **Upstream:** `rime/rime-cantonese` (commit `259f0e48bba840c3a2e0d117539e96937f3d89bc`, derived from `CanCLID/rime-cantonese-upstream`)
- **Files Used:**
  - `jyut6ping3.chars.dict.yaml` (SHA-256: `9b053a594c80eae76545bcdd83239884a49b1ba48b89ca0ab9e8daac79f33013`)
  - `jyut6ping3.words.dict.yaml` (SHA-256: `54d174ad2bb997e4a678b7b076b84e4dc5914481b32467cdea3b43e88b7d5474`)
- **Copyright / Attribution:** Cantonese Computational Linguistics Infrastructure Development Workgroup (CanCLID) and Rime Cantonese contributors.
- **License:** Creative Commons Attribution 4.0 International (CC BY 4.0)
  - License text: https://creativecommons.org/licenses/by/4.0/
- **Changes Made:** Filtered and normalized into canonical Jyutping unigram, tone-indexed, initial-abbreviation, reverse-lookup, and compound bigram records inside KeyKeyWin's `KeyKey.db` and `KeyKeyLexicon.klm` databases.
- **Explicit Exclusions:** `jyut6ping3.maps.dict.yaml` (`ODbL-1.0`), `essay-cantonese.txt`, `jyut6ping3.phrase.dict.yaml`, and `CanCLID/rime-cantonese-schemes` (`LGPL-3.0`) are **NOT** included or used.

---

## 3. YuetYam / Jyutping Frequency & 5-Stroke Data (`CC0-1.0`)

- **Upstream:** `yuetyam/jyutping` (commit `d9bcc17fa49ae3398b68cae81e2188d568f7c614`)
- **Files Used:**
  - `Modules/Preparing/Sources/Preparing/Resources/jyutping.txt` (SHA-256: `30d6722f0c4ba651e3d9cc0ac19bb9f60d7f1b6badc8cbbdfbe5b0449a32915a`)
  - `Modules/Preparing/Sources/Preparing/Resources/stroke.txt` (SHA-256: `293309af6dd642fb9c26ebe5b1dadc136cd4a52113c83389ce44d0c3cefb542a`)
- **License:** CC0 1.0 Universal (Public Domain Dedication)
  - License text: https://creativecommons.org/publicdomain/zero/1.0/
- **Explicit Exclusions:** `Resources/wordshk.txt` (containing `words.hk` Non-Commercial definitions) is **NOT** downloaded, inspected by the cooker, or included.

---

## 4. Jackchows / Cangjie5 Hong Kong Character Table (`MIT`)

- **Upstream:** `Jackchows/Cangjie5` (commit `c9b64e77951cba48bdfa5de8eaedd1a908666b9b`)
- **Attribution:** Packaged and maintained by Jackchows and Cangjie5 contributors.
- **Files Used:**
  - `Cangjie5_HK.txt` (SHA-256: `2339b7dfc11d6675c6efe5e1d42ace576f4663328d6ef63f6d96a90a6f5f2252`)
- **License:** MIT License

```text
MIT License

Copyright (c) 2025 朱邦復（發明）/倉頡之友·馬來西亞（修訂）/倉頡五代補完計劃（修訂）

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 5. McBopomofo Traditional Chinese Lexicon (`MIT`)

- **Upstream:** `openvanilla/McBopomofo` (commit `34fad8208fade9b6f99fe9961baaeb007c1f1bc4`)
- **Attribution:** OpenVanilla and McBopomofo contributors.
- **Files Used:**
  - `Source/Data/BPMFBase.txt` (SHA-256: `0acea11158afb2d4bf6e81729b427c3807c377c9656f6438221ac510ccae29bd`)
  - `Source/Data/BPMFMappings.txt` (SHA-256: `0972cc95cce2fe50fb933a304305203def87e09361f0f7b9b23195cda7801a78`)
  - `Source/Data/phrase.occ` (SHA-256: `a58542861974bb1284988e989c1ef3cf28a358a5461ebf57e1b21db916fd3f47`)
  - `Source/Data/exclusion.txt` (SHA-256: `d0d72eb220d31d5800658de8d788a9e2531b504e9f05ffe633fb11d43d217a3d`)
- **License:** MIT License

```text
MIT License

Copyright (c) 2011-2026 Mengjuei Hsieh et al.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 6. OpenFormosa Common Voice 25 Traditional Chinese Bigrams (`CC0-1.0` via `ChiaKey-Lexicon`, `CC-BY-4.0`)

- **Upstream:** `chiakich/ChiaKey-Lexicon` (commit `53ffead237c292ae75ad3e62efb13351e0ee980a`; repository packaging attributed under `CC-BY-4.0`)
- **Files Used (Strictly Single-File SHA-256 Pin):**
  - `sources/openformosa-common-voice-25-zh-tw/bigrams.tsv` (SHA-256: `c08cc0c7d04eca2a0a893cf2586b4977920c655366f5627966fad6c5896475b8`)
- **License:** CC0 1.0 Universal (Public Domain Dedication) for the OpenFormosa Common Voice 25 dataset; repository attribution credited to `chiakich/ChiaKey-Lexicon` (`CC-BY-4.0`). All sibling folders under `chiakich/ChiaKey-Lexicon` (including `ODbL-1.0` and `CC BY-NC` datasets) are strictly excluded.
  - License text: https://creativecommons.org/publicdomain/zero/1.0/
  - Repository license: https://creativecommons.org/licenses/by/4.0/

---

## 7. OpenCC Traditional-to-Simplified Dictionaries (`Apache-2.0`)

- **Upstream:** `BYVoid/OpenCC` (commit `4a864b33bb70ebd3254a05e332e8a8c64d3895b5`)
- **Files Used:**
  - `data/dictionary/TSCharacters.txt` (SHA-256: `9ff46a7d30e5765375eb13d33f2b03a34d298913caf2b120380679f33ae1642d`)
  - `data/dictionary/TSPhrases.txt` (SHA-256: `1b1e60a3d50492bc088bcd4372152570b5f0ccbe2ded0b66c90b6b8eeb5f849f`)
  - `data/dictionary/TWVariantsRevPhrases.txt` (SHA-256: `222cb0ad3088bedf95ebafb7e21ac15a8290c0b591731d654499a2db7308e536`)
- **Copyright:** Carbo Kuo (BYVoid) and OpenCC contributors
- **License:** Apache License, Version 2.0
  - License text: https://www.apache.org/licenses/LICENSE-2.0

```text
Apache License
Version 2.0, January 2004
http://www.apache.org/licenses/

TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

1. Definitions.

"License" shall mean the terms and conditions for use, reproduction, and distribution as defined by Sections 1 through 9 of this document.

"Licensor" shall mean the copyright owner or entity authorized by the copyright owner that is granting the License.

"Legal Entity" shall mean the union of the acting entity and all other entities that control, are controlled by, or are under common control with that entity. For the purposes of this definition, "control" means (i) the power, direct or indirect, to cause the direction or management of such entity, whether by contract or otherwise, or (ii) ownership of fifty percent (50%) or more of the outstanding shares, or (iii) beneficial ownership of such entity.

"You" (or "Your") shall mean an individual or Legal Entity exercising permissions granted by this License.

"Source" form shall mean the preferred form for making modifications, including but not limited to software source code, documentation source, and configuration files.

"Object" form shall mean any form resulting from mechanical transformation or translation of a Source form, including but not limited to compiled object code, generated documentation, and conversions to other media types.

"Work" shall mean the work of authorship, whether in Source or Object form, made available under the License, as indicated by a copyright notice that is included in or attached to the work (an example is provided in the Appendix below).

"Derivative Works" shall mean any work, whether in Source or Object form, that is based on (or derived from) the Work and for which the editorial revisions, annotations, elaborations, or other modifications represent, as a whole, an original work of authorship. For the purposes of this License, Derivative Works shall not include works that remain separable from, or merely link (or bind by name) to the interfaces of, the Work and Derivative Works thereof.

"Contribution" shall mean any work of authorship, including the original version of the Work and any modifications or additions to that Work or Derivative Works thereof, that is intentionally submitted to Licensor for inclusion in the Work by the copyright owner or by an individual or Legal Entity authorized to submit on behalf of the copyright owner. For the purposes of this definition, "submitted" means any form of electronic, verbal, or written communication sent to the Licensor or its representatives, including but not limited to communication on electronic mailing lists, source code control systems, and issue tracking systems that are managed by, or on behalf of, the Licensor for the purpose of discussing and improving the Work, but excluding communication that is conspicuously marked or otherwise designated in writing by the copyright owner as "Not a Contribution."

"Contributor" shall mean Licensor and any individual or Legal Entity on behalf of whom a Contribution has been received by Licensor and subsequently incorporated within the Work.

2. Grant of Copyright License. Subject to the terms and conditions of this License, each Contributor hereby grants to You a perpetual, worldwide, non-exclusive, no-charge, royalty-free, irrevocable copyright license to reproduce, prepare Derivative Works of, publicly display, publicly perform, sublicense, and distribute the Work and such Derivative Works in Source or Object form.

3. Grant of Patent License. Subject to the terms and conditions of this License, each Contributor hereby grants to You a perpetual, worldwide, non-exclusive, no-charge, royalty-free, irrevocable (except as stated in this section) patent license to make, have made, use, offer to sell, sell, import, and otherwise transfer the Work, where such license applies only to those patent claims licensable by such Contributor that are necessarily infringed by their Contribution(s) alone or by combination of their Contribution(s) with the Work to which such Contribution(s) was submitted. If You institute patent litigation against any entity (including a cross-claim or counterclaim in a lawsuit) alleging that the Work or a Contribution incorporated within the Work constitutes direct or contributory patent infringement, then any patent licenses granted to You under this License for that Work shall terminate as of the date such litigation is filed.

4. Redistribution. You may reproduce and distribute copies of the Work or Derivative Works thereof in any medium, with or without modifications, and in Source or Object form, provided that You meet the following conditions:

   1. You must give any other recipients of the Work or Derivative Works a copy of this License; and

   2. You must cause any modified files to carry prominent notices stating that You changed the files; and

   3. You must retain, in the Source form of any Derivative Works that You distribute, all copyright, patent, trademark, and attribution notices from the Source form of the Work, excluding those notices that do not pertain to any part of the Derivative Works; and

   4. If the Work includes a "NOTICE" text file as part of its distribution, then any Derivative Works that You distribute must include a readable copy of the attribution notices contained within such NOTICE file, excluding those notices that do not pertain to any part of the Derivative Works, in at least one of the following places: within a NOTICE text file distributed as part of the Derivative Works; within the Source form or documentation, if provided along with the Derivative Works; or, within a display generated by the Derivative Works, if and wherever such third-party notices normally appear. The contents of the NOTICE file are for informational purposes only and do not modify the License. You may add Your own attribution notices within Derivative Works that You distribute, alongside or as an addendum to the NOTICE text from the Work, provided that such additional attribution notices cannot be construed as modifying the License.

You may add Your own copyright statement to Your modifications and may provide additional or different license terms and conditions for use, reproduction, or distribution of Your modifications, or for any such Derivative Works as a whole, provided Your use, reproduction, and distribution of the Work otherwise complies with the conditions stated in this License.

5. Submission of Contributions. Unless You explicitly state otherwise, any Contribution intentionally submitted for inclusion in the Work by You to the Licensor shall be under the terms and conditions of this License, without any additional terms or conditions. Notwithstanding the above, nothing herein shall supersede or modify the terms of any separate license agreement you may have executed with Licensor regarding such Contributions.

6. Trademarks. This License does not grant permission to use the trade names, trademarks, service marks, or product names of the Licensor, except as required for reasonable and customary use in describing the origin of the Work and reproducing the content of the NOTICE file.

7. Disclaimer of Warranty. Unless required by applicable law or agreed to in writing, Licensor provides the Work (and each Contributor provides its Contributions) on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied, including, without limitation, any warranties or conditions of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A PARTICULAR PURPOSE. You are solely responsible for determining the appropriateness of using or redistributing the Work and assume any risks associated with Your exercise of permissions under this License.

8. Limitation of Liability. In no event and under no legal theory, whether in tort (including negligence), contract, or otherwise, unless required by applicable law (such as deliberate and grossly negligent acts) or agreed to in writing, shall any Contributor be liable to You for damages, including any direct, indirect, special, incidental, or consequential damages of any character arising as a result of this License or out of the use or inability to use the Work (including but not limited to damages for loss of goodwill, work stoppage, computer failure or malfunction, or any and all other commercial damages or losses), even if such Contributor has been advised of the possibility of such damages.

9. Accepting Warranty or Additional Liability. While redistributing the Work or Derivative Works thereof, You may choose to offer, and charge a fee for, acceptance of support, warranty, indemnity, or other liability obligations and/or rights consistent with this License. However, in accepting such obligations, You may act only on Your own behalf and on Your sole responsibility, not on behalf of any other Contributor, and only if You agree to indemnify, defend, and hold each Contributor harmless for any liability incurred by, or claims asserted against, such Contributor by reason of your accepting any such warranty or additional liability.

END OF TERMS AND CONDITIONS
```

---

## 8. Bundled RelaxHK Cantonese Table (`DataTables/Relaxhk.cin`, `MIT`)

- **Author:** Keith Li (`https://keithli.com`, `https://www.linkedin.com/in/keithlihk/`)
- **File Bundled:** `DataTables/Relaxhk.cin` (SHA-256: `a71a0b5b20e058a3ac337848d49c834e3e6e821e653fb6638ea7aad926c03530`, 11,671 `%chardef` definitions)
- **Origin & Description:** Keith Li's personal Cantonese `.cin` table (`鬆馳粵拼 / RelaxHK`), modified and maintained by him with relaxed spelling tolerance accepting common Cantonese lazy-sound (`懶音`) variants.
- **License:** MIT License (distributed under KeyKeyWin's `LICENSE.txt`).

---

## 9. ECDICT English-to-Chinese Dictionary (`MIT`) & OpenCC S2HK (`Apache-2.0`) — Used to Build `DataTables/En2Zh.cin` (`翻譯`)

- **Upstream:** `skywind3000/ECDICT` (https://github.com/skywind3000/ECDICT) — `ecdict.csv` (**MIT License**)
- **Additional OpenCC Files (`BYVoid/OpenCC`, commit `4a864b33bb70ebd3254a05e332e8a8c64d3895b5`, Apache-2.0):**
  - `data/dictionary/STPhrases.txt`
  - `data/dictionary/STCharacters.txt`
  - `data/dictionary/HKVariants.txt`
- **Role:** `Tools/BuildEn2Zh.py` selects ~3,800 high-frequency everyday English words (Oxford 3000 + top Collins/BNC entries) from `ECDICT`, converts definitions to Hong Kong Traditional Chinese via OpenCC `S2HK`, merges curated core entries, and outputs `DataTables/En2Zh.cin` (`Generic-en2zh-cin` / `翻譯`).

```text
MIT License

Copyright (c) 2017 skywind3000

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 10. `objc2` Rust Apple Framework Bindings (`MIT`)

- **Upstream:** `madsmtm/objc2` (https://github.com/madsmtm/objc2)
- **Crates Used in `KeyKeyMacIM/`:** `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-input-method-kit`, `objc2-core-foundation` (and transitive `objc2-*` / `block2` / `dispatch2` crates).
- **License:** MIT License (and dual Apache-2.0 / MIT / Zlib where noted in upstream crates).

---

## 11. Explicitly Excluded Non-Permissive / Legacy Sources

The following upstream datasets and repositories are **strictly excluded** from KeyKeyWin to maintain clean **MIT** redistribution compatibility:
- Legacy `BSD-3-Clause` upstream archives and binary seed blobs (no legacy source trees or `KeyKeySource.db` files are included).
- `LGPL-3.0` / `LGPL-2.1+` / `GPL-3.0`: `CanCLID/rime-cantonese-schemes`, `rime/rime-stroke`, `rime/rime-cangjie`, `rime/rime-essay`, `chewing/libchewing-data`.
- `ODbL-1.0`: `rime/rime-cantonese` `jyut6ping3.maps.dict.yaml`, `chiakich/ChiaKey-Lexicon` `chiaki-tw-homophone-bigram-clean` sibling folder.
- Non-Commercial / Share-Alike: `words.hk` (`wordshk.txt`), `chiakich/ChiaKey-Lexicon` `chiaki-tw-homophone-bigram` and `chiaki-tw-pmi-bigram` sibling folders, `CC BY-NC`, `CC BY-SA`.
