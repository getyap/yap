#!/usr/bin/env bash
# Runs the XCUITest suite against a real Yap build. Needs full Xcode, not just the Command Line Tools.
#
#   YAP_BINARY=.build/release/yap YAP_CLOUD_URL=http://127.0.0.1:8765 run_xcuitest.sh
#
# The last line of stdout is the result as JSON. Everything else goes to stderr. "status" is
#   passed | failed      the tests ran, or should have
#   skipped_*            nothing ran: no Xcode, or no YAP_TEST_ACTIVATE_UI=1. This is not a pass.
#
# These tests take over the screen, so they need YAP_TEST_ACTIVATE_UI=1 and a Mac nobody is using.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../../.." && pwd)"

finish() { # status, detail
  printf '{"status": "%s", "detail": "%s"}\n' "$1" "$2"
  [[ "$1" != failed ]]
  exit
}

if ! xcodebuild -version >&2; then
  finish skipped_no_xcode "xcodebuild needs Xcode; $(xcode-select -p 2>/dev/null || echo 'nothing') is selected"
fi

if [[ "${YAP_TEST_ACTIVATE_UI:-}" != 1 && "${1:-}" != "--prepare-only" ]]; then
  finish skipped_ui_not_allowed "it takes over the screen, which needs YAP_TEST_ACTIVATE_UI=1"
fi

BINARY="${YAP_BINARY:-$ROOT/.build/release/yap}"
[[ -x "$BINARY" ]] || finish failed "no Yap build at $BINARY"
[[ -n "${YAP_CLOUD_URL:-}" ]] || finish failed "YAP_CLOUD_URL is not set"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# XCUITest launches app bundles. This one has its own identifier, so macOS keeps its permissions and
# preferences apart from an installed Yap.
APP="$WORK/YapUITest.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BINARY" "$APP/Contents/MacOS/yap"
cp -R "$(dirname "$BINARY")/yap_Yap.bundle" "$APP/Contents/Resources/" >&2
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>yap</string>
  <key>CFBundleIdentifier</key><string>io.github.mohiwalla.yap.uitest</string>
  <key>CFBundleName</key><string>YapUITest</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.8.0</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSAppTransportSecurity</key>
  <dict><key>NSAllowsArbitraryLoads</key><true/></dict>
</dict>
</plist>
PLIST
codesign --force --deep --sign - "$APP" >&2 || finish failed "couldn't sign the test app"
[[ "${1:-}" == "--prepare-only" ]] && { cp -R "$APP" "$2"; finish passed "prepared $2, ran no tests"; }

# xcodebuild hands TEST_RUNNER_* variables to the tests without the prefix.
export TEST_RUNNER_YAP_APP_PATH="$APP" TEST_RUNNER_YAP_CLOUD_URL="$YAP_CLOUD_URL"
LOG="$WORK/xcodebuild.log"
xcodebuild test \
  -project "$HERE/YapXCUITest.xcodeproj" -scheme YapUITests -destination 'platform=macOS' \
  -derivedDataPath "$WORK/derived" 2>&1 | tee "$LOG" >&2
CODE="${PIPESTATUS[0]}"

# "Executed 4 tests, with 0 failures". A run that executed nothing must not pass.
SUMMARY="$(grep -Eo 'Executed [0-9]+ tests?, with .*failures?' "$LOG" | tail -1)"
if [[ "$CODE" -eq 0 && "$SUMMARY" =~ Executed\ [1-9] ]]; then
  finish passed "$SUMMARY"
fi
finish failed "xcodebuild exited with $CODE: ${SUMMARY:-no tests ran}"
