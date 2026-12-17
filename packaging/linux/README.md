# Linux

Build:

```bash
../ffmpeg/build-lgpl.sh
./build-appimage.sh
```

The script:

- Builds `camdirect-local` against the LGPL FFmpeg in `../ffmpeg/out`.
- Assembles an `AppDir` with the binary, libs, icon and desktop file.
- Downloads `appimagetool` if missing.
- Produces `dist/CamDirectLocal-<version>-x86_64.AppImage`.
- Leaves no local paths in what is distributed:
  - Rust builds with `--remap-path-prefix`: `$HOME` → `/home/builder`,
    `~/.cargo` → `/cargo` and the repo → `/build/camdirect-local`. It uses
    `target/appimage` so the `target/release` cache is not invalidated.
  - FFmpeg is configured with `--prefix=/opt/camdirect-ffmpeg` and relocated to
    `../ffmpeg/out` with `DESTDIR`, because it stores the `configure` line
    inside the libraries.
  - Before packaging, the script fails if the binary or the libav* libraries
    contain `$HOME`.

Verified result:

- AppImage: **12 MB**.
- Binary: 23 MB stripped.
- Bundled FFmpeg libs: ~5.2 MB.
- `ldd` loads the libav* libraries from `AppDir/usr/lib`.
- Starts with `env -i` (no system FFmpeg in `LD_LIBRARY_PATH`).
- Video, audio and window working.

The AppImage uses the system `libasound` for audio. It needs no `ffplay`,
Python or server.
