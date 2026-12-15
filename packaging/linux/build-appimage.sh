#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
FFMPEG_PREFIX="${FFMPEG_PREFIX:-$ROOT/packaging/ffmpeg/out}"
APP_NAME="camdirect-local"
VERSION="${VERSION:-0.1.0}"
FFMPEG_VERSION="${FFMPEG_VERSION:-9.1}"
APPDIR="$HERE/AppDir"
DIST="$HERE/dist"
TOOLS="$HERE/tools"
APPIMAGETOOL="$TOOLS/appimagetool-x86_64.AppImage"
OUT="${OUT:-$DIST/CamDirectLocal-$VERSION-x86_64.AppImage}"

if [[ ! -f "$FFMPEG_PREFIX/lib/libavcodec.so" ]]; then
  echo "Falta FFmpeg LGPL en $FFMPEG_PREFIX. Ejecutá packaging/ffmpeg/build-lgpl.sh" >&2
  exit 1
fi

export PKG_CONFIG_PATH="$FFMPEG_PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LD_LIBRARY_PATH="$FFMPEG_PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo build --release -p camdesktop

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" "$APPDIR/usr/share/applications"
mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
mkdir -p "$APPDIR/usr/share/doc/camdirect-local"

install -m755 "$ROOT/target/release/camdirect-local" "$APPDIR/usr/bin/camdirect-local"
install -m755 "$HERE/AppRun" "$APPDIR/AppRun"
install -m644 "$HERE/camdirect-local.desktop" "$APPDIR/camdirect-local.desktop"
install -m644 "$HERE/camdirect-local.desktop" "$APPDIR/usr/share/applications/camdirect-local.desktop"
install -m644 "$ROOT/assets/camdirect-local.png" "$APPDIR/camdirect-local.png"
install -m644 "$ROOT/assets/camdirect-local.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/camdirect-local.png"

for pattern in "libavcodec.so*" "libavformat.so*" "libavutil.so*" "libswscale.so*" "libswresample.so*"; do
  for lib in "$FFMPEG_PREFIX"/lib/$pattern; do
    [[ -e "$lib" ]] && cp -a "$lib" "$APPDIR/usr/lib/"
  done
done

install -m644 "$ROOT/LICENSE" "$APPDIR/usr/share/doc/camdirect-local/LICENSE"
install -m644 "$ROOT/THIRD_PARTY.md" "$APPDIR/usr/share/doc/camdirect-local/THIRD_PARTY.md"
install -m644 "$ROOT/docs/PLAN.md" "$APPDIR/usr/share/doc/camdirect-local/PLAN.md"
if [[ -f "$ROOT/packaging/ffmpeg/work/ffmpeg-$FFMPEG_VERSION/COPYING.LGPLv2.1" ]]; then
  install -m644 "$ROOT/packaging/ffmpeg/work/ffmpeg-$FFMPEG_VERSION/COPYING.LGPLv2.1" \
    "$APPDIR/usr/share/doc/camdirect-local/COPYING.LGPLv2.1"
fi

strip --strip-unneeded "$APPDIR/usr/bin/camdirect-local"
for lib in "$APPDIR"/usr/lib/libav*.so.*; do
  strip --strip-unneeded "$lib" 2>/dev/null || true
done

mkdir -p "$DIST" "$TOOLS"
if [[ ! -x "$APPIMAGETOOL" ]]; then
  curl -fL --retry 3 --max-time 300 \
    "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage" \
    -o "$APPIMAGETOOL"
  chmod +x "$APPIMAGETOOL"
fi

APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$APPIMAGETOOL" "$APPDIR" "$OUT"
(cd "$DIST" && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256")
echo "AppImage: $OUT"
echo "SHA256: $OUT.sha256"
