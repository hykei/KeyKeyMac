import AppKit
import SwiftUI

private func runPreferencesSelfTest() -> Int32 {
    let tmpDir = FileManager.default.temporaryDirectory
        .appendingPathComponent("keykey_prefs_selftest_\(ProcessInfo.processInfo.processIdentifier)", isDirectory: true)
    try? FileManager.default.removeItem(at: tmpDir)
    defer { try? FileManager.default.removeItem(at: tmpDir) }

    do {
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    } catch {
        fputs("[PrefsSelfTest] FAIL: could not create temp dir: \(error)\n", stderr)
        return 1
    }

    // 1. Plist XML atomic round-trip test (matching EngineRust string-typed plist convention)
    let plistURL = tmpDir.appendingPathComponent("com.keykeywin.KeyKey.plist")
    var pf = KeyKeyPlistFile(url: plistURL)
    pf.setString("PrimaryInputMethod", "SmartCantonese")
    pf.setString("Win11ThemeMode", "Classic")
    pf.setString("OneDimensionalCandidatePanelStyle", "horizontal")
    pf.setInt("CandidateListFontSize", 18)
    pf.setBool("ToggleInputMethodWithControlBackslash", true)
    pf.setStringArray("ActivatedOutputFilters", ["ChineseCharacterConvertor-TC2SC"])
    guard pf.saveAtomic() else {
        fputs("[PrefsSelfTest] FAIL: saveAtomic returned false\n", stderr)
        return 1
    }

    let reloaded = KeyKeyPlistFile(url: plistURL)
    guard reloaded.getString("PrimaryInputMethod") == "SmartCantonese",
          reloaded.getString("Win11ThemeMode") == "Classic",
          reloaded.getInt("CandidateListFontSize", default: 0) == 18,
          reloaded.getBool("ToggleInputMethodWithControlBackslash", default: false),
          reloaded.getStringArray("ActivatedOutputFilters") == ["ChineseCharacterConvertor-TC2SC"]
    else {
        fputs("[PrefsSelfTest] FAIL: plist roundtrip mismatch\n", stderr)
        return 1
    }
    print("[PrefsSelfTest] XML plist atomic roundtrip OK")

    // 2. Rust FFI User Phrase WAL SQLite CRUD test (Cantonese + Mandarin)
    let dbURL = tmpDir.appendingPathComponent("OVIMMandarinPackage/SmartMandarinUserData.db")
    try? FileManager.default.createDirectory(at: dbURL.deletingLastPathComponent(), withIntermediateDirectories: true)
    let okCanto = RustPhraseBridge.addOrUpdate(dbPath: dbURL.path, phrase: "唔該晒", reading: "m,goi,saai")
    let okMand = RustPhraseBridge.addOrUpdate(dbPath: dbURL.path, phrase: "測試詞", reading: "ㄘㄜˋ,ㄕˋ,ㄘˊ")
    guard okCanto && okMand else {
        fputs("[PrefsSelfTest] FAIL: kk_phrase_add_or_update failed (canto=\(okCanto), mand=\(okMand))\n", stderr)
        return 1
    }

    let rows = RustPhraseBridge.getAll(dbPath: dbURL.path)
    print("[PrefsSelfTest] User phrases stored via Rust FFI (\(rows.count)): \(rows.map { "\($0.phrase) [\($0.reading)]" })")
    guard rows.count == 2 else {
        fputs("[PrefsSelfTest] FAIL: expected 2 phrase rows, got \(rows.count)\n", stderr)
        return 1
    }

    let delOk = RustPhraseBridge.delete(dbPath: dbURL.path, phrase: "測試詞", reading: "ㄘㄜˋ,ㄕˋ,ㄘˊ")
    let rowsAfter = RustPhraseBridge.getAll(dbPath: dbURL.path)
    guard delOk && rowsAfter.count == 1 else {
        fputs("[PrefsSelfTest] FAIL: delete failed (delOk=\(delOk), count=\(rowsAfter.count))\n", stderr)
        return 1
    }
    print("[PrefsSelfTest] Rust FFI phrase CRUD + WAL sync OK")
    print("[PrefsSelfTest] ALL CHECKS PASSED!")
    return 0
}

@main
struct KeyKeyPreferencesApp: App {
    @StateObject private var model = KeyKeyPreferencesModel()

    init() {
        if CommandLine.arguments.contains("--self-test") {
            exit(runPreferencesSelfTest())
        }
        NSApplication.shared.setActivationPolicy(.regular)
        NSApplication.shared.activate(ignoringOtherApps: true)
    }

    var body: some Scene {
        Window("KeyKey 偏好設定", id: "preferences") {
            PreferencesRootView(model: model)
        }
        .defaultSize(width: 780, height: 560)
    }
}
