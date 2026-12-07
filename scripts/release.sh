#!/usr/bin/env bash
set -euo pipefail

# Build, optionally notarize, package (.zip + .dmg), and optionally publish a GitHub Release.
#
# Usage:
#   ./scripts/release.sh 0.2.0                # Build + package dist/fishpr-macos.zip & .dmg
#   ./scripts/release.sh 0.2.0 --notarize     # Also notarize & staple (requires Developer ID + notarytool profile)
#   ./scripts/release.sh 0.2.0 --publish      # Also create/upload GitHub release via `gh`
#
# Environment variables for notarization:
#   FISHPR_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)"
#   FISHPR_NOTARY_PROFILE="fishpr-notary"     # Created via `xcrun notarytool store-credentials`

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${1:-0.2.0}"
shift || true

DO_NOTARIZE=0
DO_PUBLISH=0
for arg in "$@"; do
  case "$arg" in
    --notarize) DO_NOTARIZE=1 ;;
    --publish)  DO_PUBLISH=1 ;;
    *) echo "Unknown flag: $arg" >&2; exit 1 ;;
  esac
done

export FISHPR_VERSION="$VERSION"
"$ROOT/scripts/build-app.sh"

APP_DIR="$ROOT/dist/fishpr.app"
ZIP_PATH="$ROOT/dist/fishpr-macos.zip"
DMG_PATH="$ROOT/dist/fishpr-v${VERSION}.dmg"

rm -f "$ZIP_PATH" "$DMG_PATH"
echo "Creating $ZIP_PATH..."
ditto -c -k --keepParent "$APP_DIR" "$ZIP_PATH"

if [[ "$DO_NOTARIZE" -eq 1 ]]; then
  PROFILE="${FISHPR_NOTARY_PROFILE:-fishpr-notary}"
  echo "Submitting $ZIP_PATH for Apple notarization (profile: $PROFILE)..."
  xcrun notarytool submit "$ZIP_PATH" --keychain-profile "$PROFILE" --wait
  echo "Stapling notarization ticket to $APP_DIR..."
  xcrun stapler staple "$APP_DIR"
  rm -f "$ZIP_PATH"
  ditto -c -k --keepParent "$APP_DIR" "$ZIP_PATH"
fi

echo "Creating $DMG_PATH..."
STAGING="$(mktemp -d)"
cp -R "$APP_DIR" "$STAGING/fishpr.app"
ln -s /Applications "$STAGING/Applications"
hdiutil create -volname "fishpr" -srcfolder "$STAGING" -ov -format UDZO "$DMG_PATH" >/dev/null
rm -rf "$STAGING"

if [[ "$DO_NOTARIZE" -eq 1 ]]; then
  PROFILE="${FISHPR_NOTARY_PROFILE:-fishpr-notary}"
  echo "Notarizing and stapling $DMG_PATH..."
  xcrun notarytool submit "$DMG_PATH" --keychain-profile "$PROFILE" --wait
  xcrun stapler staple "$DMG_PATH"
fi

echo "Release artifacts ready:"
ls -lh "$ZIP_PATH" "$DMG_PATH"

if [[ "$DO_PUBLISH" -eq 1 ]]; then
  TAG="v${VERSION}"
  echo "Publishing GitHub release $TAG..."
  gh release create "$TAG" "$ZIP_PATH" "$DMG_PATH" \
    --title "fishpr ${TAG}" \
    --generate-notes
fi
