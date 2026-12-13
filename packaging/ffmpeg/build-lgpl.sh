#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
VERSION="${FFMPEG_VERSION:-9.1}"
PREFIX="${FFMPEG_PREFIX:-$HERE/out}"
WORK="${FFMPEG_WORK:-$HERE/work}"
SRC="$WORK/ffmpeg-$VERSION"
TARBALL="$WORK/ffmpeg-$VERSION.tar.xz"
URL="https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz"

mkdir -p "$WORK" "$PREFIX"

if [[ ! -d "$SRC" ]]; then
  if [[ ! -f "$TARBALL" ]]; then
    curl -fL --retry 3 --max-time 300 "$URL" -o "$TARBALL"
  fi
  tar -C "$WORK" -xf "$TARBALL"
fi

cd "$SRC"
make distclean >/dev/null 2>&1 || true

./configure \
  --prefix="$PREFIX" \
  --disable-everything \
  --disable-programs \
  --disable-doc \
  --disable-network \
  --disable-avdevice \
  --disable-avfilter \
  --disable-autodetect \
  --disable-debug \
  --disable-x86asm \
  --disable-xlib \
  --disable-zlib \
  --disable-bzlib \
  --disable-lzma \
  --disable-iconv \
  --disable-sdl2 \
  --disable-securetransport \
  --disable-vaapi \
  --disable-vdpau \
  --disable-libdrm \
  --disable-v4l2-m2m \
  --disable-d3d11va \
  --disable-dxva2 \
  --disable-amf \
  --disable-cuda-llvm \
  --disable-cuvid \
  --disable-nvdec \
  --disable-nvenc \
  --disable-vulkan \
  --disable-opencl \
  --disable-libvpl \
  --enable-decoder=h264 \
  --enable-decoder=aac \
  --enable-parser=h264 \
  --enable-swscale \
  --enable-swresample \
  --enable-shared \
  --disable-static

make -j"${JOBS:-$(nproc)}"
make install

echo "FFmpeg LGPL en $PREFIX"
