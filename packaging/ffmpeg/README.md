# FFmpeg LGPL

Minimal build to package with the app:

- Decoders: H.264 and AAC.
- Parser: H.264.
- Libraries: avcodec, avutil, swscale, swresample.
- No encoders, no avformat, no network, no GPL.

Reproducible build:

```bash
./build-lgpl.sh
```

The script downloads FFmpeg 9.1, configures it without optional components and
installs it into `out/`. Verified result:

- `libavcodec` 2.1 MB
- `libavformat` 300 KB
- `libavutil` 891 KB
- `libswscale` 1.8 MB
- `libswresample` 159 KB
- Depends only on libc/libm besides the FFmpeg libs.

Main options:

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

`--disable-x86asm` avoids depending on nasm. With asm enabled, swscale can use
accelerated conversions.

Do not version `work/` or `out/`. Only the script, the README and the licenses.
