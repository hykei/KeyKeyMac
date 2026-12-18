#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="${1:-1.0.8}"
ARCH="$(uname -m)"
DIST_DIR="$REPO_ROOT/dist"
APP_BUNDLE="$DIST_DIR/KeyKey.app"
STAGE_NAME="KeyKeyMac-${VERSION}-macos-${ARCH}"
STAGE_DIR="$DIST_DIR/$STAGE_NAME"
ZIP_PATH="$DIST_DIR/${STAGE_NAME}.zip"
SUMS_PATH="$DIST_DIR/SHA256SUMS.txt"

if [[ ! -d "$APP_BUNDLE" ]]; then
    echo "[Stage-Release] $APP_BUNDLE not found. Run Tools/Build-KeyKeyMac.sh first." >&2
    exit 1
fi

rm -rf "$STAGE_DIR" "$ZIP_PATH" "$SUMS_PATH"
mkdir -p "$STAGE_DIR"

cp -R "$APP_BUNDLE" "$STAGE_DIR/KeyKey.app"
cp "$REPO_ROOT/Packaging/macOS/Install-KeyKeyMac.sh" "$STAGE_DIR/Install-KeyKeyMac.sh"
chmod +x "$STAGE_DIR/Install-KeyKeyMac.sh"
cp "$REPO_ROOT/LICENSE.txt" "$STAGE_DIR/LICENSE.txt"
cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$STAGE_DIR/THIRD_PARTY_NOTICES.md"
cp "$REPO_ROOT/README.md" "$STAGE_DIR/README.md"

echo "[Stage-Release] Creating macOS archive $ZIP_PATH..."
ditto -c -k --sequesterRsrc --keepParent "$STAGE_DIR" "$ZIP_PATH"
rm -rf "$STAGE_DIR"

(
    cd "$DIST_DIR"
    shasum -a 256 "${STAGE_NAME}.zip" > "$SUMS_PATH"
)

echo "[Stage-Release] Staged release artifacts:"
ls -lh "$ZIP_PATH" "$SUMS_PATH"
cat "$SUMS_PATH"
