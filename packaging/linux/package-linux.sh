#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:?Usage: package-linux.sh <version> [binary_path] [out_dir]}"
BINARY="${2:-target/release/music-player-app}"
OUT_DIR="${3:-artifacts/release-assets}"

if [[ ! -f "$BINARY" ]]; then
  echo "Binary not found: $BINARY" >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p "$OUT_DIR"

# 1. Portable tar.gz archive
TAR_ROOT="$STAGE_DIR/MusicPlayer-${VERSION}-linux-x86_64"
mkdir -p "$TAR_ROOT"
cp "$BINARY" "$TAR_ROOT/music-player-app"
chmod +x "$TAR_ROOT/music-player-app"
cp packaging/linux/music-player.desktop "$TAR_ROOT/music-player.desktop"
if [[ -f crates/app/assets/MusicPlayer-dark.png ]]; then
  cp crates/app/assets/MusicPlayer-dark.png "$TAR_ROOT/music-player.png"
fi
cp LICENSE "$TAR_ROOT/LICENSE" 2>/dev/null || true

TAR_NAME="MusicPlayer-${VERSION}-linux-x86_64.tar.gz"
tar -C "$STAGE_DIR" -czf "$OUT_DIR/$TAR_NAME" "MusicPlayer-${VERSION}-linux-x86_64"

# 2. AppImage (when appimagetool is available)
APPDIR="$STAGE_DIR/MusicPlayer.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/256x256/apps"
cp "$BINARY" "$APPDIR/usr/bin/music-player-app"
chmod +x "$APPDIR/usr/bin/music-player-app"
cp packaging/linux/music-player.desktop "$APPDIR/music-player.desktop"
cp packaging/linux/music-player.desktop "$APPDIR/usr/share/applications/music-player.desktop"
if [[ -f crates/app/assets/MusicPlayer-dark.png ]]; then
  cp crates/app/assets/MusicPlayer-dark.png "$APPDIR/music-player.png"
  cp crates/app/assets/MusicPlayer-dark.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/music-player.png"
fi

cat > "$APPDIR/AppRun" <<'APPRUN'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "$HERE/usr/bin/music-player-app" "$@"
APPRUN
chmod +x "$APPDIR/AppRun"

APPIMAGE_NAME="MusicPlayer-${VERSION}-linux-x86_64.AppImage"
if command -v appimagetool >/dev/null 2>&1; then
  ARCH=x86_64 appimagetool --appimage-extract-and-run "$APPDIR" "$OUT_DIR/$APPIMAGE_NAME"
fi

(
  cd "$OUT_DIR"
  sha256sum "$TAR_NAME" > "${TAR_NAME}.sha256"
  if [[ -f "$APPIMAGE_NAME" ]]; then
    sha256sum "$APPIMAGE_NAME" > "${APPIMAGE_NAME}.sha256"
  fi
)
echo "Linux packages written to $OUT_DIR"
