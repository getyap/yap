#!/usr/bin/env bash
set -euo pipefail

# Build a styled macOS DMG installer with a Retina HiDPI background, custom
# volume icon, and deterministic .DS_Store layout (no Finder AppleScript).
#
# Usage:
#   ./scripts/build-dmg.sh <app_path> <output_dmg> [volume_name]

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_PATH="${1:-$ROOT/dist/Yap.app}"
DMG_PATH="${2:-$ROOT/dist/yap.dmg}"
VOL_NAME="${3:-Yap}"

if [[ ! -d "$APP_PATH" ]]; then
  echo "App bundle not found: $APP_PATH" >&2
  exit 1
fi

BG_1X="$ROOT/assets/dmg/background.png"
BG_2X="$ROOT/assets/dmg/background@2x.png"
APP_ICON="$APP_PATH/Contents/Resources/AppIcon.icns"
SETTINGS="$ROOT/scripts/dmg-settings.py"

WORK_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

BG_ARG="$BG_2X"
if [[ -f "$BG_1X" && -f "$BG_2X" ]] && command -v tiffutil >/dev/null 2>&1; then
  tiffutil -cathidpicheck "$BG_1X" "$BG_2X" -out "$WORK_DIR/background-raw.tiff" >/dev/null
  tiffutil -lzw "$WORK_DIR/background-raw.tiff" -out "$WORK_DIR/background.tiff" >/dev/null 2>&1 || mv "$WORK_DIR/background-raw.tiff" "$WORK_DIR/background.tiff"
  BG_ARG="$WORK_DIR/background.tiff"
elif [[ -f "$BG_1X" && ! -f "$BG_2X" ]]; then
  BG_ARG="$BG_1X"
fi

# Use a compact volume icon (up to 256px) so we don't duplicate the 1.6 MB 1024px AppIcon.icns.
VOL_ICON="$APP_ICON"
ICON_PNG="$APP_PATH/Contents/Resources/icon.png"
if [[ -f "$ICON_PNG" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  VOL_ICONSET="$WORK_DIR/VolIcon.iconset"
  mkdir -p "$VOL_ICONSET"
  for size in 16 32 128 256; do
    sips -z "$size" "$size" "$ICON_PNG" --out "$VOL_ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$ICON_PNG" --out "$VOL_ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$VOL_ICONSET" -o "$WORK_DIR/VolIcon.icns"
  VOL_ICON="$WORK_DIR/VolIcon.icns"
fi

# Resolve dmgbuild runner: existing binary -> uvx -> ephemeral venv.
export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
DMGBUILD_CMD=()
if command -v dmgbuild >/dev/null 2>&1; then
  DMGBUILD_CMD=(dmgbuild)
elif command -v uvx >/dev/null 2>&1; then
  DMGBUILD_CMD=(uvx --from dmgbuild dmgbuild)
else
  VENV="$WORK_DIR/venv"
  python3 -m venv "$VENV"
  "$VENV/bin/pip" install --quiet --disable-pip-version-check dmgbuild
  DMGBUILD_CMD=("$VENV/bin/dmgbuild")
fi

mkdir -p "$(dirname "$DMG_PATH")"
rm -f "$DMG_PATH"

ARGS=(
  -s "$SETTINGS"
  -D "app=$APP_PATH"
  -D "background=$BG_ARG"
)
if [[ -f "$VOL_ICON" ]]; then
  ARGS+=(-D "icon=$VOL_ICON")
fi

"${DMGBUILD_CMD[@]}" "${ARGS[@]}" "$VOL_NAME" "$DMG_PATH"
echo "Created styled DMG: $DMG_PATH"
