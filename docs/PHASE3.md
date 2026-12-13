# Fase 3 — AppImage con FFmpeg LGPL

Fecha: 2026-12-13

## Implementado

- Build mínimo de FFmpeg 9.1:
  - Decoders H.264 y AAC.
  - Parser H.264.
  - swscale y swresample.
  - Sin GPL, sin encoders, sin red, sin hwaccel.
- `packaging/ffmpeg/build-lgpl.sh`.
- `packaging/linux/build-appimage.sh`.
- AppImage con:
  - Binario `camdirect-local`.
  - Libs FFmpeg en `usr/lib`.
  - AppRun con `LD_LIBRARY_PATH`.
  - Icono y `.desktop`.
  - Licencias MIT y LGPL.

## Tamaños

```text
libavcodec     2,1 MB
libavformat    300 KB
libavutil      891 KB
libswscale     1,8 MB
libswresample  159 KB
binario strip   23 MB
AppImage        12 MB
```

## Verificado

- `ldd` carga `libav*` desde `AppDir/usr/lib`, no del sistema.
- AppImage extraída arranca con `env -i`.
- AppImage directa con `APPIMAGE_EXTRACT_AND_RUN=1` arranca.
- Vídeo 640x360 y audio 44,1 kHz funcionando.
- No requiere `ffplay`, Python ni servidor.
- Dependencia externa esperada: `libasound` del sistema para audio.
- SHA256 generado junto a la AppImage.

## Aviso

```text
No accelerated colorspace conversion found from yuv420p to rgba
```

Es esperable: FFmpeg se compiló con `--disable-x86asm` para no depender de nasm.
Funciona igual; si se habilita asm, baja CPU.

## Pendiente

- Probar la AppImage en otra máquina Linux limpia.
- Firma del release.
- Windows.
