# Linux

Build:

```bash
../ffmpeg/build-lgpl.sh
./build-appimage.sh
```

El script:

- Compila `camdirect-local` contra el FFmpeg LGPL de `../ffmpeg/out`.
- Arma `AppDir` con binario, libs, icono y desktop.
- Descarga `appimagetool` si falta.
- Genera `dist/CamDirectLocal-<versión>-x86_64.AppImage`.
- No deja rutas locales en lo que se distribuye:
  - Rust compila con `--remap-path-prefix`: `$HOME` → `/home/builder`,
    `~/.cargo` → `/cargo` y el repo → `/build/camdirect-local`. Usa
    `target/appimage` para no invalidar la caché de `target/release`.
  - FFmpeg se configura con `--prefix=/opt/camdirect-ffmpeg` y se reubica en
    `../ffmpeg/out` con `DESTDIR`, porque guarda la línea de `configure` dentro
    de las librerías.
  - Antes de empaquetar, el script falla si el binario o las libav* contienen
    `$HOME`.

Resultado verificado:

- AppImage: **12 MB**.
- Binario: 23 MB con strip.
- Libs FFmpeg incluidas: ~5,2 MB.
- `ldd` carga las libav* desde `AppDir/usr/lib`.
- Arranca con `env -i` (sin FFmpeg del sistema en `LD_LIBRARY_PATH`).
- Vídeo, audio y ventana funcionando.

La AppImage usa `libasound` del sistema para audio. No requiere `ffplay`,
Python ni servidor.
