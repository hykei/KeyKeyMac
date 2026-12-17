#!/usr/bin/env bash
set -euo pipefail

export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_BUNDLE="$REPO_ROOT/dist/KeyKey.app"
PREFS_BUNDLE="$APP_BUNDLE/Contents/Helpers/KeyKeyPreferences.app"
DATA_DIR="$REPO_ROOT/build/data/Databases"

echo "[Build-KeyKeyMac] 1/4 Building release Rust engine staticlib & KeyKey IMK binary..."
cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml" -p keykey_engine --lib
cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml" -p keykey-mac-im

if [[ ! -f "$DATA_DIR/KeyKeyLexicon.klm" ]]; then
    echo "[Build-KeyKeyMac] Lexicon missing at $DATA_DIR/KeyKeyLexicon.klm; cooking full 19-artifact corpus..."
    cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml" -p keykey_engine --bin KeyKeyDbCooker
    python3 "$REPO_ROOT/Tools/BuildDatabase.py" \
        --cooker "$REPO_ROOT/target/release/KeyKeyDbCooker" \
        --repo-root "$REPO_ROOT" \
        --output "$DATA_DIR/KeyKey.db" \
        --version "1.0.8-macos-2026"
fi

echo "[Build-KeyKeyMac] 2/4 Compiling SwiftUI KeyKeyPreferences (linked with libkeykey_engine.a)..."
mkdir -p "$REPO_ROOT/build/prefs"
SDK_PATH="$(xcrun --show-sdk-path)"
ARCH="$(uname -m)"
swiftc -O \
    -parse-as-library \
    -sdk "$SDK_PATH" \
    -target "${ARCH}-apple-macosx14.0" \
    -import-objc-header "$REPO_ROOT/KeyKeyPreferences/KeyKeyBridge.h" \
    -L "$REPO_ROOT/target/release" \
    -lkeykey_engine \
    -lsqlite3 \
    -framework CoreFoundation \
    -framework AppKit \
    -framework SwiftUI \
    -framework UniformTypeIdentifiers \
    "$REPO_ROOT/KeyKeyPreferences/Sources/KeyKeyStore.swift" \
    "$REPO_ROOT/KeyKeyPreferences/Sources/PreferencesViews.swift" \
    "$REPO_ROOT/KeyKeyPreferences/Sources/KeyKeyPreferencesApp.swift" \
    -o "$REPO_ROOT/build/prefs/KeyKeyPreferences"

echo "[Build-KeyKeyMac] 3/4 Assembling $APP_BUNDLE (with embedded KeyKeyPreferences.app)..."
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS"
mkdir -p "$APP_BUNDLE/Contents/Resources/Data/Databases"
mkdir -p "$PREFS_BUNDLE/Contents/MacOS"

cp "$REPO_ROOT/Packaging/macOS/Info.plist" "$APP_BUNDLE/Contents/Info.plist"
cp "$REPO_ROOT/target/release/KeyKey" "$APP_BUNDLE/Contents/MacOS/KeyKey"
chmod +x "$APP_BUNDLE/Contents/MacOS/KeyKey"

cp "$REPO_ROOT/KeyKeyPreferences/Info.plist" "$PREFS_BUNDLE/Contents/Info.plist"
cp "$REPO_ROOT/build/prefs/KeyKeyPreferences" "$PREFS_BUNDLE/Contents/MacOS/KeyKeyPreferences"
chmod +x "$PREFS_BUNDLE/Contents/MacOS/KeyKeyPreferences"

cp "$DATA_DIR/KeyKeyLexicon.klm" "$APP_BUNDLE/Contents/Resources/Data/Databases/KeyKeyLexicon.klm"
if [[ -f "$DATA_DIR/KeyKey.db" ]]; then
    cp "$DATA_DIR/KeyKey.db" "$APP_BUNDLE/Contents/Resources/Data/Databases/KeyKey.db"
fi

if [[ -f "$REPO_ROOT/Packaging/macOS/KeyKeyMenu.png" ]]; then
    cp "$REPO_ROOT/Packaging/macOS/KeyKeyMenu.png" "$APP_BUNDLE/Contents/Resources/KeyKeyMenu.png"
fi

echo "[Build-KeyKeyMac] 4/4 Validating plists & ad-hoc signing..."
plutil -lint "$APP_BUNDLE/Contents/Info.plist"
plutil -lint "$PREFS_BUNDLE/Contents/Info.plist"

codesign --force --sign - "$PREFS_BUNDLE"
codesign --force --deep --sign - "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

echo "[Build-KeyKeyMac] Done! Bundle ready at: $APP_BUNDLE"
du -sh "$APP_BUNDLE" "$PREFS_BUNDLE"
