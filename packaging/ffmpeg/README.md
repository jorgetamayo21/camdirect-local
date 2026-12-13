# FFmpeg LGPL

Build mínima para empaquetar con la app:

- Decoders: H.264 y AAC.
- Parser: H.264.
- Librerías: avcodec, avutil, swscale, swresample.
- Sin encoders, sin avformat, sin red, sin GPL.

Base de configuración:

```bash
./configure \
  --prefix="$PWD/out" \
  --disable-everything \
  --disable-programs \
  --disable-doc \
  --disable-network \
  --disable-avdevice \
  --disable-avfilter \
  --disable-avformat \
  --enable-decoder=h264 \
  --enable-decoder=aac \
  --enable-parser=h264 \
  --enable-swscale \
  --enable-swresample \
  --enable-shared \
  --disable-static
```

No versionar el código fuente ni los binarios de FFmpeg. Solo el script de build
y las licencias.
