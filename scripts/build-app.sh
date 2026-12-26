#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Yap"
BIN_NAME="yap"
BUNDLE_ID="io.github.mohiwalla.yap"
VERSION="${YAP_VERSION:-0.9.0}"
APP_DIR="$ROOT/dist/$APP_NAME.app"

echo "Building release binary..."
cd "$ROOT"
swift build -c release --product "$BIN_NAME"

BIN_PATH="$(swift build -c release --show-bin-path)/$BIN_NAME"
BUNDLE_RES="$(swift build -c release --show-bin-path)/yap_Yap.bundle"
RAW_SDK_VER="$(xcrun --show-sdk-version 2>/dev/null || echo 26.0)"
if [[ "${RAW_SDK_VER%%.*}" -lt 26 ]]; then
  SDK_VER="26.0"
else
  SDK_VER="$RAW_SDK_VER"
fi

echo "Assembling $APP_DIR (SDK $SDK_VER)..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/$BIN_NAME"
# Drop the symbols (half of the binary once FluidAudio is linked). The dSYM beside the app names every
# function in a crash log: atos -o dist/yap.dSYM -l <load address> <address>
strip -x "$APP_DIR/Contents/MacOS/$BIN_NAME"
if [[ -d "$BIN_PATH.dSYM" ]]; then
  rm -rf "$ROOT/dist/$BIN_NAME.dSYM"
  cp -R "$BIN_PATH.dSYM" "$ROOT/dist/$BIN_NAME.dSYM"
fi
# Stamp the real macOS SDK version into LC_BUILD_VERSION so macOS 26+ enables Liquid Glass UI
# instead of falling back to legacy macOS 14 compatibility chrome.
if command -v vtool >/dev/null 2>&1; then
  vtool -set-build-version macos 14.0 "$SDK_VER" -replace \
    -output "$APP_DIR/Contents/MacOS/$BIN_NAME" "$APP_DIR/Contents/MacOS/$BIN_NAME"
fi

if [[ -d "$BUNDLE_RES" ]]; then
  cp -R "$BUNDLE_RES" "$APP_DIR/Contents/Resources/"
fi

ICON_SRC="$ROOT/Sources/Yap/Resources/icon.png"
if [[ -f "$ICON_SRC" ]]; then
  ICONSET="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
  rm -rf "$(dirname "$ICONSET")"
fi

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>$APP_NAME</string>
  <key>CFBundleExecutable</key>
  <string>$BIN_NAME</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>$APP_NAME</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$VERSION</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>LSEnvironment</key>
  <dict>
    <!-- Has the allocator return freed memory; see useSpaceEfficientHeap in main.swift. -->
    <key>MallocSpaceEfficient</key>
    <string>1</string>
  </dict>
  <key>NSMicrophoneUsageDescription</key>
  <string>Yap records audio from your microphone while you hold the dictation shortcut.</string>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>Yap uses Apple's on-device Speech Recognition when you pick Apple Speech in Models, or as the offline fallback when Yap Cloud is unreachable.</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

# Prefer Developer ID Application (for notarized distribution), then Apple Development
# (so macOS TCC preserves Microphone/Accessibility across rebuilds), else ad-hoc.
SIGN_ID="${YAP_SIGN_IDENTITY:-}"
if [[ -z "$SIGN_ID" ]]; then
  SIGN_ID="$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/Developer ID Application:/ {print $2; exit}' || true)"
fi
if [[ -z "$SIGN_ID" ]]; then
  SIGN_ID="$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/Apple Development:/ {print $2; exit}' || true)"
fi
if [[ -n "$SIGN_ID" ]]; then
  echo "Signing $APP_DIR with '$SIGN_ID'..."
  if [[ "$SIGN_ID" == Developer\ ID\ Application:* ]]; then
    codesign --force --deep --options runtime --timestamp --sign "$SIGN_ID" "$APP_DIR"
  else
    codesign --force --deep --sign "$SIGN_ID" "$APP_DIR"
  fi
else
  echo "Ad-hoc signing $APP_DIR..."
  codesign --force --deep --sign - "$APP_DIR"
fi

if [[ "${1:-}" == "--install" ]]; then
  echo "Installing to /Applications/$APP_NAME.app..."
  rm -rf "/Applications/$APP_NAME.app"
  cp -R "$APP_DIR" "/Applications/$APP_NAME.app"
  echo "Installed /Applications/$APP_NAME.app"
else
  echo "Built $APP_DIR (pass --install to copy to /Applications)"
fi
