#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:?Usage: package-macos.sh <version> <arch> [binary_path] [out_dir]}"
ARCH="${2:?Usage: package-macos.sh <version> <arch> [binary_path] [out_dir]}"
BINARY="${3:-target/release/music-player-app}"
OUT_DIR="${4:-artifacts/release-assets}"

if [[ ! -f "$BINARY" ]]; then
  echo "Binary not found: $BINARY" >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

APP_NAME="Music Player.app"
APP_DIR="$STAGE_DIR/$APP_NAME"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources" "$APP_DIR/Contents/Frameworks" "$OUT_DIR"

cp "$BINARY" "$APP_DIR/Contents/MacOS/music-player-app"
chmod +x "$APP_DIR/Contents/MacOS/music-player-app"

# Build AppIcon.icns from the PNG asset if available
ICON_SRC="crates/app/assets/MusicPlayer-dark.png"
if [[ -f "$ICON_SRC" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET="$STAGE_DIR/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$ICON_SRC" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

# Bundle LibVLC runtime if VLC.app is installed on the runner
VLC_APP="/Applications/VLC.app/Contents/MacOS"
if [[ -d "$VLC_APP/lib" ]]; then
  cp -a "$VLC_APP/lib/"libvlc*.dylib "$APP_DIR/Contents/MacOS/" 2>/dev/null || true
  if [[ -d "$VLC_APP/plugins" ]]; then
    cp -a "$VLC_APP/plugins" "$APP_DIR/Contents/MacOS/plugins"
  fi
fi

cat > "$APP_DIR/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Music Player</string>
  <key>CFBundleExecutable</key>
  <string>music-player-app</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>com.kalabhaftu.music-player</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Music Player</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.music</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

# Ad-hoc self-sign all bundled dylibs and the .app bundle
if command -v codesign >/dev/null 2>&1; then
  find "$APP_DIR/Contents" -type f -name '*.dylib' -print0 | while IFS= read -r -d '' dylib; do
    codesign --force --sign - "$dylib"
  done
  codesign --force --deep --sign - "$APP_DIR"
  codesign --verify --deep --strict "$APP_DIR"
fi

# Package into a compressed DMG with an Applications symlink
DMG_STAGE="$STAGE_DIR/dmg"
mkdir -p "$DMG_STAGE"
cp -a "$APP_DIR" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"

DMG_NAME="MusicPlayer-${VERSION}-macos-${ARCH}.dmg"
DMG_PATH="$OUT_DIR/$DMG_NAME"
rm -f "$DMG_PATH"
hdiutil create \
  -volname "Music Player ${VERSION}" \
  -srcfolder "$DMG_STAGE" \
  -ov -format UDZO \
  "$DMG_PATH"

(
  cd "$OUT_DIR"
  shasum -a 256 "$DMG_NAME" > "${DMG_NAME}.sha256"
)
echo "Created $DMG_PATH"
