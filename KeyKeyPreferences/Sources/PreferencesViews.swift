import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum PreferencePane: String, CaseIterable, Identifiable {
    case general = "一般"
    case cantonese = "智慧粵語"
    case cangjieCin = "倉頡・速成・碼表"
    case phonetic = "注音"
    case appearance = "外觀"
    case phrases = "自訂詞彙"
    case about = "關於"

    var id: String { rawValue }

    var symbolName: String {
        switch self {
        case .general: return "gearshape"
        case .cantonese: return "character.bubble"
        case .cangjieCin: return "square.grid.3x3"
        case .phonetic: return "textformat.abc"
        case .appearance: return "paintbrush"
        case .phrases: return "book.closed"
        case .about: return "info.circle"
        }
    }
}

struct PreferencesRootView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    private var selectionBinding: Binding<PreferencePane> {
        Binding(
            get: { PreferencePane(rawValue: model.selectedPaneId) ?? .cantonese },
            set: { model.selectedPaneId = $0.rawValue }
        )
    }

    var body: some View {
        NavigationSplitView {
            List(PreferencePane.allCases, selection: selectionBinding) { pane in
                Label(pane.rawValue, systemImage: pane.symbolName)
                    .tag(pane)
            }
            .listStyle(.sidebar)
            .navigationSplitViewColumnWidth(min: 170, ideal: 190, max: 220)
        } detail: {
            VStack(spacing: 0) {
                Group {
                    switch PreferencePane(rawValue: model.selectedPaneId) ?? .cantonese {
                    case .general: GeneralPaneView(model: model)
                    case .cantonese: CantonesePaneView(model: model)
                    case .cangjieCin: CangjieCinPaneView(model: model)
                    case .phonetic: PhoneticPaneView(model: model)
                    case .appearance: AppearancePaneView(model: model)
                    case .phrases: UserPhrasesPaneView(model: model)
                    case .about: AboutPaneView(model: model)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)

                if !model.statusBanner.isEmpty {
                    Divider()
                    HStack {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                        Text(model.statusBanner)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Spacer()
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(.bar)
                }
            }
        }
        .frame(minWidth: 740, minHeight: 520)
    }
}

private struct GeneralPaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    var body: some View {
        Form {
            Section("預設輸入法與模式") {
                Picker("目前使用輸入法", selection: $model.primaryInputMethod) {
                    ForEach(model.allInputMethods) { im in
                        Text(im.name).tag(im.id)
                    }
                }
                .onChange(of: model.primaryInputMethod) { model.saveGeneralAndAppearance() }

                Picker("啟動時預設模式", selection: $model.initialInputMode) {
                    Text("中文模式").tag("Chinese")
                    Text("英文模式").tag("English")
                }
                .pickerStyle(.segmented)
                .onChange(of: model.initialInputMode) { model.saveGeneralAndAppearance() }
            }

            Section("中英切換與快捷鍵") {
                Toggle("停用單按 Shift 切換中英文", isOn: $model.ignoreShiftToggle)
                    .onChange(of: model.ignoreShiftToggle) { model.saveGeneralAndAppearance() }

                Toggle("使用 Caps Lock 切換英文模式", isOn: $model.capsLockAlphanumeric)
                    .onChange(of: model.capsLockAlphanumeric) { model.saveGeneralAndAppearance() }

                Toggle("Ctrl + \\ 循環切換已啟用輸入法", isOn: $model.toggleImWithCtrlBackslash)
                    .onChange(of: model.toggleImWithCtrlBackslash) { model.saveGeneralAndAppearance() }

                Toggle("輸出簡體中文（OpenCC 繁轉簡）", isOn: $model.simplifiedChinese)
                    .onChange(of: model.simplifiedChinese) { model.saveGeneralAndAppearance() }

                Toggle("啟用聯想字預測（依前字詞自動顯示後續字詞，⇧1–9 或點擊選字）", isOn: $model.enableAssocPhrase)
                    .onChange(of: model.enableAssocPhrase) { model.saveGeneralAndAppearance() }

                Toggle("輸入錯誤時播放系統提示音", isOn: $model.playSoundOnError)
                    .onChange(of: model.playSoundOnError) { model.saveGeneralAndAppearance() }

                Picker("一點通觸發鍵 (One-Key)", selection: $model.oneKeyTrigger) {
                    Text("停用（推薦，不影響寫程式）").tag("")
                    Text("反引號 `").tag("`")
                    Text("波浪號 ~").tag("~")
                }
                .onChange(of: model.oneKeyTrigger) { model.saveGeneralAndAppearance() }
            }

            Section("用戶資料") {
                HStack {
                    Text(model.userDir.path)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer()
                    Button("在 Finder 打開…") {
                        model.openUserFolderInFinder()
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("一般設定")
    }
}

private struct CantonesePaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    var body: some View {
        Form {
            Section("粵語拼音方案") {
                Picker("拼音方案", selection: $model.cantoScheme) {
                    Text("耶魯粵語 (Yale，預設，支援低調 -h)").tag("Yale")
                    Text("香港語言學學會粵拼 (LSHK Jyutping)").tag("Jyutping")
                    Text("劉錫祥 / 香港慣用拼音 (Sidney Lau)").tag("SidneyLau")
                    Text("教育學院拼音 (EduHK / ILE)").tag("EduHK")
                }
                .onChange(of: model.cantoScheme) { model.saveCantonese() }
            }

            Section("香港口語增強（可選）") {
                Toggle("懶音模糊容錯（n/l、ng/∅、gw/g、-n/-ng、-t/-k）", isOn: $model.cantoFuzzyLazySounds)
                    .onChange(of: model.cantoFuzzyLazySounds) { model.saveCantonese() }

                Toggle("聲母簡拼（例：mgs → 唔該晒、gdw → 廣東話）", isOn: $model.cantoInitialAbbrev)
                    .onChange(of: model.cantoInitialAbbrev) { model.saveCantonese() }

                Toggle("容許數字聲調輸入 (1–6)", isOn: $model.cantoNumericTone)
                    .onChange(of: model.cantoNumericTone) { model.saveCantonese() }
            }

            Section("按鍵與學習行為") {
                Toggle("空白鍵直接送出首位候選字（關閉則空白鍵翻下一頁）", isOn: $model.cantoSpaceSendsFirst)
                    .onChange(of: model.cantoSpaceSendsFirst) { model.saveCantonese() }

                Toggle("動態詞頻學習（越常用越靠前）", isOn: $model.cantoDynamicFreq)
                    .onChange(of: model.cantoDynamicFreq) { model.saveCantonese() }

                Toggle("Shift + 字母直接輸出大寫英文", isOn: $model.cantoShiftUppercase)
                    .onChange(of: model.cantoShiftUppercase) { model.saveCantonese() }

                Toggle("Esc 清空組字緩衝區", isOn: $model.cantoClearOnEsc)
                    .onChange(of: model.cantoClearOnEsc) { model.saveCantonese() }

                HStack {
                    Text("最大組字緩衝長度：\(Int(model.cantoBufferSize)) 字")
                    Slider(value: $model.cantoBufferSize, in: 6...30, step: 1) {
                        EmptyView()
                    } onEditingChanged: { editing in
                        if !editing { model.saveCantonese() }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("智慧粵語")
    }
}

private struct CangjieCinPaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    var body: some View {
        Form {
            Section("選擇要設定的字形 / 碼表輸入法") {
                Picker("碼表模組", selection: $model.selectedGenericModuleId) {
                    ForEach(model.genericConfigurableModules) { mod in
                        Text(mod.name).tag(mod.id)
                    }
                }
                .onChange(of: model.selectedGenericModuleId) {
                    model.loadGenericModuleConfig(for: model.selectedGenericModuleId)
                }

                Toggle("打字時即時顯示候選字 (Compose While Typing)", isOn: $model.genericConfig.composeWhileTyping)
                    .onChange(of: model.genericConfig.composeWhileTyping) { model.saveGenericModuleConfig() }

                Toggle("動態使用頻率排序 (MRU / Dynamic Frequency)", isOn: $model.genericConfig.useDynamicFrequency)
                    .onChange(of: model.genericConfig.useDynamicFrequency) { model.saveGenericModuleConfig() }

                Toggle("空白鍵送出高亮候選字（關閉則優先翻頁）", isOn: $model.genericConfig.useSpaceAsFirstCandidate)
                    .onChange(of: model.genericConfig.useSpaceAsFirstCandidate) { model.saveGenericModuleConfig() }

                Toggle("達最大字根數時自動上字", isOn: $model.genericConfig.shouldCommitAtMaxRadicalLength)
                    .onChange(of: model.genericConfig.shouldCommitAtMaxRadicalLength) { model.saveGenericModuleConfig() }

                Toggle("僅顯示 Big5 / CP950 常用字（隱藏 HKSCS 擴展字）", isOn: $model.genericConfig.big5Only)
                    .onChange(of: model.genericConfig.big5Only) { model.saveGenericModuleConfig() }
            }

            Section("自訂 .cin 碼表管理") {
                HStack {
                    Text("支援 UTF-8、UTF-16 與 Big5 / CP950 格式 .cin 檔案")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("匯入 .cin 檔案…") {
                        pickAndImportCin()
                    }
                }

                if model.customCins.isEmpty {
                    Text("尚未匯入自訂 .cin 碼表。")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(model.customCins) { entry in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(entry.fileName)
                                Text(entry.moduleId)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button(role: .destructive) {
                                model.removeCustomCin(entry)
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("倉頡・速成・碼表")
    }

    private func pickAndImportCin() {
        let panel = NSOpenPanel()
        panel.title = "選擇 .cin 碼表檔案"
        panel.allowedContentTypes = [UTType(filenameExtension: "cin") ?? .plainText]
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        if panel.runModal() == .OK {
            for url in panel.urls {
                model.importCinFile(from: url)
            }
        }
    }
}

private struct PhoneticPaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    private let layouts: [(String, String)] = [
        ("Standard", "標準大千 (Standard)"),
        ("ETen", "倚天傳統 (ETen)"),
        ("ETen26", "倚天 26 鍵 (ETen26)"),
        ("Hsu", "許氏鍵盤 (Hsu)"),
        ("HanyuPinyin", "漢語拼音 (Hanyu Pinyin)"),
    ]

    var body: some View {
        Form {
            Section("注音鍵盤排列") {
                Picker("好打注音 (Smart Phonetic)", selection: $model.smartMandarinLayout) {
                    ForEach(layouts, id: \.0) { id, label in
                        Text(label).tag(id)
                    }
                }
                .onChange(of: model.smartMandarinLayout) { model.savePhonetic() }

                Picker("傳統注音 (Traditional Phonetic)", selection: $model.tradMandarinLayout) {
                    ForEach(layouts, id: \.0) { id, label in
                        Text(label).tag(id)
                    }
                }
                .onChange(of: model.tradMandarinLayout) { model.savePhonetic() }
            }

            Section("進階過濾器") {
                Toggle("啟用注音拼寫校正 (BopomofoCorrection)", isOn: $model.enableBpmfCorrection)
                    .onChange(of: model.enableBpmfCorrection) { model.savePhonetic() }

                Toggle("啟用聯想詞 (AssociatedPhrase)", isOn: $model.enableAssocPhrase)
                    .onChange(of: model.enableAssocPhrase) { model.savePhonetic() }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("注音設定")
    }
}

private struct AppearancePaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Form {
            Section("候選欄樣式") {
                Picker("主題風格", selection: $model.themeMode) {
                    Text("跟隨系統 (Auto)").tag("Auto")
                    Text("淺色 (Light)").tag("Light")
                    Text("深色 (Dark)").tag("Dark")
                    Text("經典 KeyKey 紫色 (Classic Purple)").tag("Classic")
                }
                .onChange(of: model.themeMode) { model.saveGeneralAndAppearance() }

                Picker("候選排列方向", selection: $model.horizontalCandidates) {
                    Text("直排 (Vertical)").tag(false)
                    Text("橫排 (Horizontal)").tag(true)
                }
                .pickerStyle(.segmented)
                .onChange(of: model.horizontalCandidates) { model.saveGeneralAndAppearance() }

                HStack {
                    Text("候選字體大小：\(Int(model.candidateFontSize)) pt")
                    Slider(value: $model.candidateFontSize, in: 12...26, step: 1) {
                        EmptyView()
                    } onEditingChanged: { editing in
                        if !editing { model.saveGeneralAndAppearance() }
                    }
                }
            }

            Section("即時預覽") {
                CandidatePreviewCard(
                    themeMode: model.themeMode,
                    horizontal: model.horizontalCandidates,
                    fontSize: model.candidateFontSize,
                    systemDark: colorScheme == .dark
                )
                .frame(maxWidth: .infinity, alignment: .center)
                .padding(.vertical, 12)
            }
        }
        .formStyle(.grouped)
        .navigationTitle("外觀與預覽")
    }
}

private struct CandidatePreviewCard: View {
    let themeMode: String
    let horizontal: Bool
    let fontSize: Double
    let systemDark: Bool

    private let samples = ["香港", "香江", "香", "向", "響"]

    private var effectiveMode: String {
        if themeMode == "Auto" { return systemDark ? "Dark" : "Light" }
        return themeMode
    }

    private var bgColor: Color {
        switch effectiveMode {
        case "Classic": return Color(red: 0.29, green: 0.16, blue: 0.42)
        case "Dark": return Color(red: 0.14, green: 0.14, blue: 0.16)
        default: return Color(red: 0.98, green: 0.98, blue: 0.99)
        }
    }

    private var borderColor: Color {
        switch effectiveMode {
        case "Classic": return Color(red: 0.58, green: 0.41, blue: 0.78)
        case "Dark": return Color(red: 0.30, green: 0.31, blue: 0.35)
        default: return Color(red: 0.80, green: 0.82, blue: 0.86)
        }
    }

    private var textColor: Color {
        effectiveMode == "Light" ? Color(red: 0.11, green: 0.12, blue: 0.14) : .white
    }

    private var highlightBg: Color {
        effectiveMode == "Classic"
            ? Color(red: 0.96, green: 0.80, blue: 0.25)
            : Color(red: 0.13, green: 0.45, blue: 0.93)
    }

    private var highlightText: Color {
        effectiveMode == "Classic" ? Color(red: 0.14, green: 0.08, blue: 0.22) : .white
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if horizontal {
                HStack(spacing: 4) {
                    ForEach(Array(samples.enumerated()), id: \.offset) { idx, word in
                        candidateRow(index: idx, word: word)
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(samples.enumerated()), id: \.offset) { idx, word in
                        candidateRow(index: idx, word: word)
                            .frame(minWidth: 160, alignment: .leading)
                    }
                }
            }
            Text("耶魯: heung gong  ·  1/3")
                .font(.system(size: max(10, fontSize - 3)))
                .foregroundStyle(textColor.opacity(0.7))
                .padding(.horizontal, 6)
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 9).fill(bgColor))
        .overlay(RoundedRectangle(cornerRadius: 9).stroke(borderColor, lineWidth: 1))
        .shadow(color: .black.opacity(0.18), radius: 8, y: 4)
    }

    @ViewBuilder
    private func candidateRow(index: Int, word: String) -> some View {
        let isHi = index == 0
        HStack(spacing: 6) {
            Text("\(index + 1).")
                .font(.system(size: max(10, fontSize - 2.5)))
                .foregroundStyle((isHi ? highlightText : textColor).opacity(0.75))
            Text(word)
                .font(.system(size: fontSize))
                .foregroundStyle(isHi ? highlightText : textColor)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(
            RoundedRectangle(cornerRadius: 6)
                .fill(isHi ? highlightBg : Color.clear)
        )
    }
}

private struct UserPhrasesPaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    private var filtered: [UserPhraseEntry] {
        let q = model.phraseSearchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return model.userPhrases }
        return model.userPhrases.filter {
            $0.phrase.localizedCaseInsensitiveContains(q) || $0.reading.localizedCaseInsensitiveContains(q)
        }
    }

    var body: some View {
        VStack(spacing: 12) {
            HStack(spacing: 8) {
                TextField("詞彙（例：唔該晒）", text: $model.newPhraseText)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 160)
                TextField("讀音（例：m,goi,saai 或 ㄋㄧˇ,ㄏㄠˇ）", text: $model.newReadingText)
                    .textFieldStyle(.roundedBorder)
                Button("新增") {
                    if model.addUserPhrase(phrase: model.newPhraseText, reading: model.newReadingText) {
                        model.newPhraseText = ""
                        model.newReadingText = ""
                    }
                }
                .disabled(
                    model.newPhraseText.trimmingCharacters(in: .whitespaces).isEmpty
                        || model.newReadingText.trimmingCharacters(in: .whitespaces).isEmpty
                )
            }
            .padding(.horizontal, 16)
            .padding(.top, 12)

            HStack {
                TextField("搜尋已儲存詞彙…", text: $model.phraseSearchText)
                    .textFieldStyle(.roundedBorder)
                Button("匯入…") { importPhrases() }
                Button("匯出…") { exportPhrases() }
                Button("重新載入") { model.reloadUserPhrases() }
            }
            .padding(.horizontal, 16)

            List {
                if filtered.isEmpty {
                    Text("目前沒有自訂詞彙。你可以在上方新增，或在打字時使用 Ctrl+2..6 即時記詞。")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(filtered) { entry in
                        HStack {
                            Text(entry.phrase)
                                .font(.body.weight(.medium))
                                .frame(minWidth: 120, alignment: .leading)
                            Text(entry.reading)
                                .font(.callout.monospaced())
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button(role: .destructive) {
                                model.deleteUserPhrase(entry)
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
            }
            .listStyle(.inset)
        }
        .navigationTitle("自訂詞彙 (\(model.userPhrases.count))")
    }

    private func importPhrases() {
        let panel = NSOpenPanel()
        panel.title = "匯入用戶詞庫"
        panel.canChooseDirectories = false
        if panel.runModal() == .OK, let url = panel.url {
            if RustPhraseBridge.importFile(dbPath: model.userPhraseDbURL.path, filePath: url.path) {
                model.reloadUserPhrases()
                model.statusBanner = "已匯入詞庫：\(url.lastPathComponent)"
            } else {
                model.statusBanner = "匯入詞庫失敗"
            }
        }
    }

    private func exportPhrases() {
        let panel = NSSavePanel()
        panel.title = "匯出用戶詞庫"
        panel.nameFieldStringValue = "KeyKeyUserPhrases.txt"
        if panel.runModal() == .OK, let url = panel.url {
            if RustPhraseBridge.exportFile(dbPath: model.userPhraseDbURL.path, filePath: url.path) {
                model.statusBanner = "已匯出詞庫至：\(url.lastPathComponent)"
            } else {
                model.statusBanner = "匯出詞庫失敗"
            }
        }
    }
}

private struct AboutPaneView: View {
    @ObservedObject var model: KeyKeyPreferencesModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 14) {
                Image(systemName: "keyboard.badge.ellipsis")
                    .font(.system(size: 44))
                    .foregroundStyle(.purple)
                VStack(alignment: .leading, spacing: 4) {
                    Text("KeyKey for macOS")
                        .font(.title2.bold())
                    Text("版本 1.0.8 · 純 Rust 輸入法核心 + SwiftUI 偏好設定")
                        .foregroundStyle(.secondary)
                }
            }

            Divider()

            Text("100% 離線運作，零雲端遙測、零廣告。核心語言引擎移植自 Keith Li 開源 MIT 專案 KeyKeyWin，完整保留香港繁體字形、智慧粵語（耶魯 / 粵拼 / 劉錫祥 / 教院）、鬆馳粵拼、香港速成 / 倉頡（5代 & 3代）、五筆畫、注音與自訂 .cin 碼表支援。")
                .fixedSize(horizontal: false, vertical: true)

            GroupBox("系統路徑") {
                VStack(alignment: .leading, spacing: 6) {
                    LabeledContent("詞庫路徑", value: model.systemDbPath)
                    LabeledContent("設定目錄", value: model.userDir.path)
                    LabeledContent("用戶詞庫", value: model.userPhraseDbURL.path)
                }
                .font(.caption.monospaced())
                .padding(4)
            }

            Spacer()
        }
        .padding(20)
        .navigationTitle("關於 KeyKey")
    }
}
