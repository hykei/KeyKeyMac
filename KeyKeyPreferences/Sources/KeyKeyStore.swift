import AppKit
import Foundation

/// Atomic XML `.plist` v1.0 store matching `EngineRust/src/plist.rs` string-typed conventions.
struct KeyKeyPlistFile {
    let url: URL
    var dict: [String: Any]

    init(url: URL) {
        self.url = url
        if let data = try? Data(contentsOf: url),
           let obj = try? PropertyListSerialization.propertyList(from: data, options: [], format: nil) as? [String: Any] {
            self.dict = obj
        } else {
            self.dict = [:]
        }
    }

    func getString(_ key: String, default defaultValue: String = "") -> String {
        if let s = dict[key] as? String {
            return s
        }
        if let n = dict[key] as? NSNumber {
            return n.stringValue
        }
        return defaultValue
    }

    func getBool(_ key: String, default defaultValue: Bool) -> Bool {
        if let s = dict[key] as? String {
            let lower = s.lowercased()
            if lower == "true" || lower == "1" { return true }
            if lower == "false" || lower == "0" { return false }
        }
        if let b = dict[key] as? Bool {
            return b
        }
        return defaultValue
    }

    func getInt(_ key: String, default defaultValue: Int) -> Int {
        if let s = dict[key] as? String, let v = Int(s.trimmingCharacters(in: .whitespaces)) {
            return v
        }
        if let n = dict[key] as? Int {
            return n
        }
        return defaultValue
    }

    func getStringArray(_ key: String) -> [String] {
        (dict[key] as? [String]) ?? []
    }

    mutating func setString(_ key: String, _ value: String) {
        dict[key] = value
    }

    mutating func setBool(_ key: String, _ value: Bool) {
        dict[key] = value ? "true" : "false"
    }

    mutating func setInt(_ key: String, _ value: Int) {
        dict[key] = String(value)
    }

    mutating func setStringArray(_ key: String, _ values: [String]) {
        dict[key] = values
    }

    @discardableResult
    func saveAtomic() -> Bool {
        do {
            let dir = url.deletingLastPathComponent()
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let data = try PropertyListSerialization.data(fromPropertyList: dict, format: .xml, options: 0)
            let tmpURL = url.appendingPathExtension("\(ProcessInfo.processInfo.processIdentifier).tmp")
            try data.write(to: tmpURL, options: .atomic)
            _ = try FileManager.default.replaceItemAt(url, withItemAt: tmpURL)
            return true
        } catch {
            // Fallback atomic write if replaceItemAt fails on first creation
            do {
                let data = try PropertyListSerialization.data(fromPropertyList: dict, format: .xml, options: 0)
                try data.write(to: url, options: .atomic)
                return true
            } catch {
                return false
            }
        }
    }
}

struct UserPhraseEntry: Identifiable, Hashable {
    var id: String { "\(phrase)\u{001F}\(reading)" }
    let phrase: String
    let reading: String
}

/// Safe Swift wrapper around `libkeykey_engine.a`'s `kk_phrase_*` C-ABI functions.
enum RustPhraseBridge {
    static func getAll(dbPath: String) -> [UserPhraseEntry] {
        let dbBytes = Array(dbPath.utf8)
        let res: KkBytes = dbBytes.withUnsafeBufferPointer { buf in
            kk_phrase_get_all(buf.baseAddress, buf.count)
        }
        defer { kk_bytes_free(res) }
        guard let ptr = res.ptr, res.len >= 4 else { return [] }
        let data = Data(bytes: ptr, count: res.len)
        var offset = 0

        func readU32() -> UInt32? {
            guard offset + 4 <= data.count else { return nil }
            let val = data.subdata(in: offset..<(offset + 4)).withUnsafeBytes {
                $0.load(as: UInt32.self).littleEndian
            }
            offset += 4
            return val
        }

        func readString() -> String? {
            guard let len = readU32() else { return nil }
            let intLen = Int(len)
            guard offset + intLen <= data.count else { return nil }
            let sub = data.subdata(in: offset..<(offset + intLen))
            offset += intLen
            return String(data: sub, encoding: .utf8) ?? ""
        }

        guard let count = readU32() else { return [] }
        var out: [UserPhraseEntry] = []
        out.reserveCapacity(Int(count))
        for _ in 0..<count {
            guard let phrase = readString(), let reading = readString() else { break }
            out.append(UserPhraseEntry(phrase: phrase, reading: reading))
        }
        return out
    }

    static func addOrUpdate(dbPath: String, phrase: String, reading: String) -> Bool {
        let dbBytes = Array(dbPath.utf8)
        let pBytes = Array(phrase.utf8)
        let rBytes = Array(reading.utf8)
        return dbBytes.withUnsafeBufferPointer { dbBuf in
            pBytes.withUnsafeBufferPointer { pBuf in
                rBytes.withUnsafeBufferPointer { rBuf in
                    kk_phrase_add_or_update(
                        dbBuf.baseAddress, dbBuf.count,
                        pBuf.baseAddress, pBuf.count,
                        rBuf.baseAddress, rBuf.count
                    ) != 0
                }
            }
        }
    }

    static func delete(dbPath: String, phrase: String, reading: String) -> Bool {
        let dbBytes = Array(dbPath.utf8)
        let pBytes = Array(phrase.utf8)
        let rBytes = Array(reading.utf8)
        return dbBytes.withUnsafeBufferPointer { dbBuf in
            pBytes.withUnsafeBufferPointer { pBuf in
                rBytes.withUnsafeBufferPointer { rBuf in
                    kk_phrase_delete_phrase(
                        dbBuf.baseAddress, dbBuf.count,
                        pBuf.baseAddress, pBuf.count,
                        rBuf.baseAddress, rBuf.count
                    ) != 0
                }
            }
        }
    }

    static func importFile(dbPath: String, filePath: String) -> Bool {
        let dbBytes = Array(dbPath.utf8)
        let fBytes = Array(filePath.utf8)
        return dbBytes.withUnsafeBufferPointer { dbBuf in
            fBytes.withUnsafeBufferPointer { fBuf in
                kk_phrase_import_file(dbBuf.baseAddress, dbBuf.count, fBuf.baseAddress, fBuf.count) != 0
            }
        }
    }

    static func exportFile(dbPath: String, filePath: String) -> Bool {
        let dbBytes = Array(dbPath.utf8)
        let fBytes = Array(filePath.utf8)
        return dbBytes.withUnsafeBufferPointer { dbBuf in
            fBytes.withUnsafeBufferPointer { fBuf in
                kk_phrase_export_file(dbBuf.baseAddress, dbBuf.count, fBuf.baseAddress, fBuf.count) != 0
            }
        }
    }

    static func lookupReadings(sysDbPath: String, character: String) -> [String] {
        let dbBytes = Array(sysDbPath.utf8)
        let cBytes = Array(character.utf8)
        let res = dbBytes.withUnsafeBufferPointer { dbBuf in
            cBytes.withUnsafeBufferPointer { cBuf in
                kk_phrase_get_readings_for_char(dbBuf.baseAddress, dbBuf.count, cBuf.baseAddress, cBuf.count)
            }
        }
        defer { kk_bytes_free(res) }
        guard let ptr = res.ptr, res.len > 0 else { return [] }
        let s = String(bytes: UnsafeBufferPointer(start: ptr, count: res.len), encoding: .utf8) ?? ""
        return s.split(separator: "|").map(String.init)
    }
}

struct BuiltinInputMethod: Identifiable, Hashable {
    let id: String
    let name: String
}

struct CustomCinEntry: Identifiable, Hashable {
    var id: String { fileURL.path }
    let moduleId: String
    let fileName: String
    let fileURL: URL
}

struct GenericModuleConfig: Equatable {
    var composeWhileTyping: Bool
    var useDynamicFrequency: Bool
    var useSpaceAsFirstCandidate: Bool
    var shouldCommitAtMaxRadicalLength: Bool
    var big5Only: Bool
}

@MainActor
final class KeyKeyPreferencesModel: ObservableObject {
    static let loaderId = "com.keykeywin.KeyKey"

    static let builtinMethods: [BuiltinInputMethod] = [
        .init(id: "SmartCantonese", name: "智慧粵語 (Smart Cantonese)"),
        .init(id: "Generic-Relaxhk-cin", name: "鬆馳粵拼 (RelaxHK)"),
        .init(id: "Generic-en2zh-cin", name: "翻譯 (EN→ZH + 普通話 + 粵拼)"),
        .init(id: "Generic-simplex5-hk-cin", name: "速成五代（香港）"),
        .init(id: "Generic-cj5-hk-cin", name: "倉頡五代（香港）"),
        .init(id: "Generic-simplex-cin", name: "速成三代"),
        .init(id: "Generic-cj-cin", name: "倉頡三代"),
        .init(id: "Generic-stroke5-cin", name: "五筆畫 (5-Stroke)"),
        .init(id: "SmartMandarin", name: "好打注音 (Smart Phonetic)"),
        .init(id: "TraditionalMandarin", name: "傳統注音 (Traditional Phonetic)"),
    ]

    let userDir: URL
    let dataDir: URL

    // General settings
    @Published var primaryInputMethod: String = "SmartCantonese"
    @Published var initialInputMode: String = "Chinese"
    @Published var ignoreShiftToggle: Bool = false
    @Published var capsLockAlphanumeric: Bool = false
    @Published var toggleImWithCtrlBackslash: Bool = true
    @Published var simplifiedChinese: Bool = false
    @Published var converterToggleKey: String = "s"
    @Published var playSoundOnError: Bool = true
    @Published var oneKeyTrigger: String = ""

    // Appearance settings
    @Published var themeMode: String = "Auto"
    @Published var horizontalCandidates: Bool = false
    @Published var candidateFontSize: Double = 14

    // Smart Cantonese settings
    @Published var cantoScheme: String = "Yale"
    @Published var cantoFuzzyLazySounds: Bool = false
    @Published var cantoInitialAbbrev: Bool = false
    @Published var cantoSpaceSendsFirst: Bool = false
    @Published var cantoNumericTone: Bool = false
    @Published var cantoDynamicFreq: Bool = true
    @Published var cantoShiftUppercase: Bool = true
    @Published var cantoClearOnEsc: Bool = true
    @Published var cantoBufferSize: Double = 15

    // Generic / Cangjie / Quick / .cin settings
    @Published var selectedGenericModuleId: String = "Generic-simplex5-hk-cin"
    @Published var genericConfig = GenericModuleConfig(
        composeWhileTyping: true,
        useDynamicFrequency: true,
        useSpaceAsFirstCandidate: false,
        shouldCommitAtMaxRadicalLength: false,
        big5Only: false
    )
    @Published var customCins: [CustomCinEntry] = []

    // Phonetic & around-filter settings
    @Published var smartMandarinLayout: String = "Standard"
    @Published var tradMandarinLayout: String = "Standard"
    @Published var enableBpmfCorrection: Bool = true
    @Published var enableAssocPhrase: Bool = true

    // User phrases
    @Published var userPhrases: [UserPhraseEntry] = []
    @Published var phraseSearchText: String = ""
    @Published var newPhraseText: String = ""
    @Published var newReadingText: String = ""
    @Published var selectedPaneId: String = "智慧粵語"
    @Published var statusBanner: String = ""

    private var isLoading = false

    init(userDir: URL? = nil, dataDir: URL? = nil) {
        self.userDir = userDir ?? Self.defaultUserDir()
        self.dataDir = dataDir ?? Self.defaultDataDir()
        try? FileManager.default.createDirectory(at: self.userDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: self.customCinDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: self.userPhraseDbURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        reloadAll()
    }

    static func defaultUserDir() -> URL {
        if let override = ProcessInfo.processInfo.environment["KEYKEY_USER_DIR"], !override.isEmpty {
            return URL(fileURLWithPath: override, isDirectory: true)
        }
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/KeyKey", isDirectory: true)
    }

    static func defaultDataDir() -> URL {
        if let override = ProcessInfo.processInfo.environment["KEYKEY_DATA_DIR"], !override.isEmpty {
            return URL(fileURLWithPath: override, isDirectory: true)
        }
        // Embedded inside KeyKey.app/Contents/Helpers/KeyKeyPreferences.app
        let bundleURL = Bundle.main.bundleURL
        let parentResourcesData = bundleURL
            .deletingLastPathComponent() // Helpers
            .deletingLastPathComponent() // Contents
            .appendingPathComponent("Resources/Data", isDirectory: true)
        if FileManager.default.fileExists(atPath: parentResourcesData.appendingPathComponent("Databases").path) {
            return parentResourcesData
        }
        let installedData = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Input Methods/KeyKey.app/Contents/Resources/Data", isDirectory: true)
        if FileManager.default.fileExists(atPath: installedData.appendingPathComponent("Databases").path) {
            return installedData
        }
        return bundleURL.deletingLastPathComponent()
    }

    var loaderPlistURL: URL {
        userDir.appendingPathComponent("\(Self.loaderId).plist")
    }

    func modulePlistURL(_ moduleId: String) -> URL {
        userDir.appendingPathComponent("\(Self.loaderId).\(moduleId).plist")
    }

    var customCinDir: URL {
        userDir.appendingPathComponent("DataTables/Generic", isDirectory: true)
    }

    var userPhraseDbURL: URL {
        userDir.appendingPathComponent("OVIMMandarinPackage/SmartMandarinUserData.db")
    }

    var systemDbPath: String {
        let klm = dataDir.appendingPathComponent("Databases/KeyKeyLexicon.klm")
        if FileManager.default.fileExists(atPath: klm.path) {
            return klm.path
        }
        return dataDir.appendingPathComponent("Databases/KeyKey.db").path
    }

    var allInputMethods: [BuiltinInputMethod] {
        var list = Self.builtinMethods
        for cin in customCins {
            if !list.contains(where: { $0.id == cin.moduleId }) {
                list.append(BuiltinInputMethod(id: cin.moduleId, name: "自訂碼表: \(cin.fileName)"))
            }
        }
        return list
    }

    var genericConfigurableModules: [BuiltinInputMethod] {
        var list: [BuiltinInputMethod] = [
            .init(id: "Generic-simplex5-hk-cin", name: "速成五代（香港）"),
            .init(id: "Generic-cj5-hk-cin", name: "倉頡五代（香港）"),
            .init(id: "Generic-simplex-cin", name: "速成三代"),
            .init(id: "Generic-cj-cin", name: "倉頡三代"),
            .init(id: "Generic-stroke5-cin", name: "五筆畫"),
            .init(id: "Generic-Relaxhk-cin", name: "鬆馳粵拼 (RelaxHK)"),
            .init(id: "Generic-en2zh-cin", name: "翻譯 (EN→ZH + 普通話 + 粵拼)"),
        ]
        for cin in customCins {
            list.append(BuiltinInputMethod(id: cin.moduleId, name: cin.fileName))
        }
        return list
    }

    func reloadAll() {
        isLoading = true
        defer { isLoading = false }

        let loader = KeyKeyPlistFile(url: loaderPlistURL)
        primaryInputMethod = loader.getString("PrimaryInputMethod", default: "SmartCantonese")
        initialInputMode = loader.getString("InitialInputMode", default: "Chinese")
        ignoreShiftToggle = loader.getBool("IgnoreShiftAsAlphanumericModeToggleKey", default: false)
        capsLockAlphanumeric = loader.getBool("EnablesCapsLockAsAlphanumericModeToggle", default: false)
        toggleImWithCtrlBackslash = loader.getBool("ToggleInputMethodWithControlBackslash", default: true)
        converterToggleKey = loader.getString("ChineseConverterToggleKey", default: "s")
        playSoundOnError = loader.getBool("ShouldPlaySoundOnTypingError", default: true)
        oneKeyTrigger = loader.getString("OneKeyTriggerKey", default: "")

        let outFilters = loader.getStringArray("ActivatedOutputFilters")
        simplifiedChinese = outFilters.contains("ChineseCharacterConvertor-TC2SC")

        let hasAroundKey = loader.dict["ActivatedAroundFilters"] != nil
        let aroundFilters = loader.getStringArray("ActivatedAroundFilters")
        enableBpmfCorrection = !hasAroundKey || aroundFilters.contains("BopomofoCorrection")
        enableAssocPhrase = !hasAroundKey || aroundFilters.contains("AssociatedPhrase")

        themeMode = loader.getString("Win11ThemeMode", default: "Auto")
        horizontalCandidates = loader.getString("OneDimensionalCandidatePanelStyle", default: "vertical") == "horizontal"
        candidateFontSize = Double(max(12, min(26, loader.getInt("CandidateListFontSize", default: 14))))

        // SmartCantonese
        let canto = KeyKeyPlistFile(url: modulePlistURL("SmartCantonese"))
        cantoScheme = canto.getString("RomanizationScheme", default: "Yale")
        cantoFuzzyLazySounds = canto.getBool("FuzzyLazySounds", default: false)
        cantoInitialAbbrev = canto.getBool("EnableInitialAbbreviations", default: false)
        cantoSpaceSendsFirst = canto.getBool("UseSpaceAsFirstCandidateSelectionKey", default: false)
        cantoNumericTone = canto.getBool("AllowNumericToneInput", default: false)
        cantoDynamicFreq = canto.getBool("UseDynamicFrequency", default: true)
        cantoShiftUppercase = canto.getBool("ShiftKeyAlwaysCommitUppercaseCharacters", default: true)
        cantoClearOnEsc = canto.getBool("ClearComposingTextWithEsc", default: true)
        cantoBufferSize = Double(max(6, min(30, canto.getInt("ComposingTextBufferSize", default: 15))))

        // Mandarin layouts
        let sm = KeyKeyPlistFile(url: modulePlistURL("SmartMandarin"))
        smartMandarinLayout = sm.getString("KeyboardLayout", default: "Standard")
        let tm = KeyKeyPlistFile(url: modulePlistURL("TraditionalMandarin"))
        tradMandarinLayout = tm.getString("KeyboardLayout", default: "Standard")

        scanCustomCins()
        loadGenericModuleConfig(for: selectedGenericModuleId)
        reloadUserPhrases()
    }

    func saveGeneralAndAppearance() {
        guard !isLoading else { return }
        var loader = KeyKeyPlistFile(url: loaderPlistURL)
        loader.setString("PrimaryInputMethod", primaryInputMethod)
        loader.setString("InitialInputMode", initialInputMode)
        loader.setBool("IgnoreShiftAsAlphanumericModeToggleKey", ignoreShiftToggle)
        loader.setBool("EnablesCapsLockAsAlphanumericModeToggle", capsLockAlphanumeric)
        loader.setBool("ToggleInputMethodWithControlBackslash", toggleImWithCtrlBackslash)
        loader.setString("ChineseConverterToggleKey", converterToggleKey)
        loader.setBool("ShouldPlaySoundOnTypingError", playSoundOnError)
        loader.setString("OneKeyTriggerKey", oneKeyTrigger)

        var outFilters = loader.getStringArray("ActivatedOutputFilters")
            .filter { $0 != "ChineseCharacterConvertor-TC2SC" }
        if simplifiedChinese {
            outFilters.append("ChineseCharacterConvertor-TC2SC")
        }
        loader.setStringArray("ActivatedOutputFilters", outFilters)

        var aroundFilters = loader.getStringArray("ActivatedAroundFilters")
            .filter { $0 != "BopomofoCorrection" && $0 != "AssociatedPhrase" }
        if enableBpmfCorrection { aroundFilters.append("BopomofoCorrection") }
        if enableAssocPhrase { aroundFilters.append("AssociatedPhrase") }
        loader.setStringArray("ActivatedAroundFilters", aroundFilters)

        loader.setString("Win11ThemeMode", themeMode)
        loader.setString("OneDimensionalCandidatePanelStyle", horizontalCandidates ? "horizontal" : "vertical")
        loader.setInt("CandidateListFontSize", Int(candidateFontSize.rounded()))

        if loader.saveAtomic() {
            statusBanner = "已儲存設定（即時套用至 KeyKey）"
        }
    }

    func saveCantonese() {
        guard !isLoading else { return }
        var canto = KeyKeyPlistFile(url: modulePlistURL("SmartCantonese"))
        canto.setString("RomanizationScheme", cantoScheme)
        canto.setBool("FuzzyLazySounds", cantoFuzzyLazySounds)
        canto.setBool("EnableInitialAbbreviations", cantoInitialAbbrev)
        canto.setBool("UseSpaceAsFirstCandidateSelectionKey", cantoSpaceSendsFirst)
        canto.setBool("AllowNumericToneInput", cantoNumericTone)
        canto.setBool("UseDynamicFrequency", cantoDynamicFreq)
        canto.setBool("ShiftKeyAlwaysCommitUppercaseCharacters", cantoShiftUppercase)
        canto.setBool("ClearComposingTextWithEsc", cantoClearOnEsc)
        canto.setInt("ComposingTextBufferSize", Int(cantoBufferSize.rounded()))
        if canto.saveAtomic() {
            statusBanner = "已儲存智慧粵語設定"
        }
    }

    func savePhonetic() {
        guard !isLoading else { return }
        var sm = KeyKeyPlistFile(url: modulePlistURL("SmartMandarin"))
        sm.setString("KeyboardLayout", smartMandarinLayout)
        _ = sm.saveAtomic()

        var tm = KeyKeyPlistFile(url: modulePlistURL("TraditionalMandarin"))
        tm.setString("KeyboardLayout", tradMandarinLayout)
        _ = tm.saveAtomic()

        saveGeneralAndAppearance()
    }

    func loadGenericModuleConfig(for moduleId: String) {
        let pf = KeyKeyPlistFile(url: modulePlistURL(moduleId))
        let isEn2Zh = moduleId == "Generic-en2zh-cin"
        let defaultCompose = moduleId.contains("simplex") || moduleId.contains("Relaxhk") || isEn2Zh
        let defaultFreq = moduleId.contains("simplex") || moduleId.contains("Relaxhk") || isEn2Zh
        genericConfig = GenericModuleConfig(
            composeWhileTyping: pf.getBool("ComposeWhileTyping", default: defaultCompose),
            useDynamicFrequency: pf.getBool("UseDynamicFrequency", default: defaultFreq),
            useSpaceAsFirstCandidate: pf.getBool("UseSpaceAsFirstCandidateSelectionKey", default: isEn2Zh),
            shouldCommitAtMaxRadicalLength: pf.getBool("ShouldCommitAtMaximumRadicalLength", default: false),
            big5Only: pf.getString("UseCharactersSupportedByEncoding", default: "").uppercased() == "BIG-5"
        )
    }

    func saveGenericModuleConfig() {
        guard !isLoading else { return }
        var pf = KeyKeyPlistFile(url: modulePlistURL(selectedGenericModuleId))
        pf.setBool("ComposeWhileTyping", genericConfig.composeWhileTyping)
        pf.setBool("UseDynamicFrequency", genericConfig.useDynamicFrequency)
        pf.setBool("UseSpaceAsFirstCandidateSelectionKey", genericConfig.useSpaceAsFirstCandidate)
        pf.setBool("ShouldCommitAtMaximumRadicalLength", genericConfig.shouldCommitAtMaxRadicalLength)
        pf.setString("UseCharactersSupportedByEncoding", genericConfig.big5Only ? "BIG-5" : "")
        if pf.saveAtomic() {
            statusBanner = "已儲存碼表設定：\(selectedGenericModuleId)"
        }
    }

    func scanCustomCins() {
        guard let files = try? FileManager.default.contentsOfDirectory(
            at: customCinDir,
            includingPropertiesForKeys: nil
        ) else {
            customCins = []
            return
        }
        customCins = files
            .filter { $0.pathExtension.lowercased() == "cin" }
            .sorted { $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending }
            .map { url in
                let stem = url.deletingPathExtension().lastPathComponent
                let sanitized = stem.replacingOccurrences(of: " ", with: "-")
                return CustomCinEntry(
                    moduleId: "Generic-\(sanitized)-cin",
                    fileName: url.lastPathComponent,
                    fileURL: url
                )
            }
    }

    func importCinFile(from sourceURL: URL) {
        let destURL = customCinDir.appendingPathComponent(sourceURL.lastPathComponent)
        do {
            try FileManager.default.createDirectory(at: customCinDir, withIntermediateDirectories: true)
            if FileManager.default.fileExists(atPath: destURL.path) {
                try FileManager.default.removeItem(at: destURL)
            }
            try FileManager.default.copyItem(at: sourceURL, to: destURL)
            scanCustomCins()
            statusBanner = "已匯入自訂碼表：\(sourceURL.lastPathComponent)"
        } catch {
            statusBanner = "匯入失敗：\(error.localizedDescription)"
        }
    }

    func removeCustomCin(_ entry: CustomCinEntry) {
        try? FileManager.default.removeItem(at: entry.fileURL)
        scanCustomCins()
        statusBanner = "已移除自訂碼表：\(entry.fileName)"
    }

    func reloadUserPhrases() {
        userPhrases = RustPhraseBridge.getAll(dbPath: userPhraseDbURL.path)
    }

    func addUserPhrase(phrase: String, reading: String) -> Bool {
        let ok = RustPhraseBridge.addOrUpdate(
            dbPath: userPhraseDbURL.path,
            phrase: phrase.trimmingCharacters(in: .whitespacesAndNewlines),
            reading: reading.trimmingCharacters(in: .whitespacesAndNewlines)
        )
        if ok {
            reloadUserPhrases()
            statusBanner = "已儲存自訂詞彙：\(phrase)"
        } else {
            statusBanner = "讀音格式無效（支援粵語拼音如 m,goi,saai 或注音如 ㄋㄧˇ,ㄏㄠˇ）"
        }
        return ok
    }

    func deleteUserPhrase(_ entry: UserPhraseEntry) {
        if RustPhraseBridge.delete(dbPath: userPhraseDbURL.path, phrase: entry.phrase, reading: entry.reading) {
            reloadUserPhrases()
            statusBanner = "已刪除詞彙：\(entry.phrase)"
        }
    }

    func openUserFolderInFinder() {
        NSWorkspace.shared.open(userDir)
    }
}
