# Phase 3 — AppImage with LGPL FFmpeg

Date: 2026-12-13

## Implemented

- Minimal FFmpeg 9.1 build:
  - H.264 and AAC decoders.
  - H.264 parser.
  - swscale and swresample.
  - No GPL, no encoders, no network, no hwaccel.
- `packaging/ffmpeg/build-lgpl.sh`.
- `packaging/linux/build-appimage.sh`.
- AppImage with:
  - `camdirect-local` binary.
  - FFmpeg libs in `usr/lib`.
  - AppRun with `LD_LIBRARY_PATH`.
  - Icon and `.desktop`.
  - MIT and LGPL licenses.

## Sizes

```text
libavcodec     2.1 MB
libavformat    300 KB
libavutil      891 KB
libswscale     1.8 MB
libswresample  159 KB
stripped bin    23 MB
AppImage        12 MB
```

## Verified

- `ldd` loads `libav*` from `AppDir/usr/lib`, not from the system.
- The extracted AppImage starts with `env -i`.
- The AppImage run directly with `APPIMAGE_EXTRACT_AND_RUN=1` starts.
- 640x360 video and 44.1 kHz audio working.
- Needs no `ffplay`, Python or server.
- Expected external dependency: the system `libasound` for audio.
- SHA256 generated next to the AppImage.

## Warning

```text
No accelerated colorspace conversion found from yuv420p to rgba
```

Expected: FFmpeg was built with `--disable-x86asm` to avoid depending on nasm.
It works anyway; enabling asm lowers CPU usage.

## Pending

- Test the AppImage on another clean Linux machine.
- Release signing.
- Windows.
