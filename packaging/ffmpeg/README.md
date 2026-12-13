# FFmpeg LGPL

Build mínima para empaquetar con la app:

- Decoders: H.264 y AAC.
- Parser: H.264.
- Librerías: avcodec, avutil, swscale, swresample.
- Sin encoders, sin avformat, sin red, sin GPL.

Build reproducible:

```bash
./build-lgpl.sh
```

El script descarga FFmpeg 9.1, lo configura sin componentes opcionales y lo
instala en `out/`. Resultado verificado:

- `libavcodec` 2,1 MB
- `libavformat` 300 KB
- `libavutil` 891 KB
- `libswscale` 1,8 MB
- `libswresample` 159 KB
- Solo depende de libc/libm además de las libs FFmpeg.

Opciones principales:

```bash
--disable-everything --disable-programs --disable-doc --disable-network
--disable-avdevice --disable-avfilter --disable-autodetect
--disable-x86asm
--enable-decoder=h264 --enable-decoder=aac --enable-parser=h264
--enable-swscale --enable-swresample --enable-shared --disable-static
--disable-xlib --disable-zlib --disable-bzlib --disable-lzma
--disable-vaapi --disable-vdpau --disable-libdrm --disable-vpl
--disable-vulkan --disable-opencl
```

`--disable-x86asm` evita depender de nasm. Si se habilita asm, swscale puede
usar conversiones aceleradas.

No versionar `work/` ni `out/`. Solo el script, el README y las licencias.
