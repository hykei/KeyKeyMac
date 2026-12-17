#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SRC_BUNDLE="$REPO_ROOT/dist/KeyKey.app"
DEST_DIR="$HOME/Library/Input Methods"
DEST_BUNDLE="$DEST_DIR/KeyKey.app"

if [[ ! -d "$SRC_BUNDLE" ]]; then
    echo "[Install-KeyKeyMac] dist/KeyKey.app not found. Run Tools/Build-KeyKeyMac.sh first." >&2
    exit 1
fi

mkdir -p "$DEST_DIR"
killall KeyKey 2>/dev/null || true
rm -rf "$DEST_BUNDLE"
cp -R "$SRC_BUNDLE" "$DEST_BUNDLE"

# Register the input source bundle with macOS Text Input Sources (Carbon TISRegisterInputSource)
/usr/bin/python3 - "$DEST_BUNDLE" <<'PY'
import ctypes, sys
bundle_path = sys.argv[1].encode("utf-8")
cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
carbon = ctypes.CDLL("/System/Library/Frameworks/Carbon.framework/Carbon")

cf.CFURLCreateFromFileSystemRepresentation.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_long, ctypes.c_bool]
cf.CFURLCreateFromFileSystemRepresentation.restype = ctypes.c_void_p
cf.CFRelease.argtypes = [ctypes.c_void_p]
carbon.TISRegisterInputSource.argtypes = [ctypes.c_void_p]
carbon.TISRegisterInputSource.restype = ctypes.c_int32

url = cf.CFURLCreateFromFileSystemRepresentation(None, bundle_path, len(bundle_path), True)
if not url:
    sys.exit("Failed to create CFURL")
rc = carbon.TISRegisterInputSource(url)
cf.CFRelease(url)
print(f"[Install-KeyKeyMac] TISRegisterInputSource returned {rc}")
PY

echo ""
echo "[Install-KeyKeyMac] Installed to: $DEST_BUNDLE"
echo "Next steps:"
echo "  1. Open System Settings -> Keyboard -> Text Input -> Input Sources -> Edit..."
echo "  2. Click '+' -> Chinese, Traditional -> select 'KeyKey' -> Add."
echo "  3. If 'KeyKey' does not appear immediately, log out and log back in once."
