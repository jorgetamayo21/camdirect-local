# Arch Linux

Paquete estable usando FFmpeg y ALSA del sistema.

## Dependencias

- `base-devel` (para `makepkg`)
- `rust`
- `pkgconf`
- `ffmpeg` 9.1+
- `alsa-lib`

## Compilar e instalar

```bash
cd packaging/arch
makepkg -si
```

El paquete descarga el tarball del release `v$pkgver` desde GitHub y verifica su
`sha256`. Para una versión nueva, actualizar `pkgver` y el checksum con
`updpkgsums` después de publicar el release.

## Verificar sin instalar

```bash
namcap PKGBUILD
makepkg --cleanbuild --force
sudo pacman -U camdirect-local-*.pkg.tar.zst
```

## Uso

```bash
camdirect-local
```

También aparece en el menú como **CamDirect Local**.

Configuración: `~/.config/camdirect-local/config.toml` (modo 600).
La primera ejecución abre Ajustes; migra desde `~/.config/wifi_cam.env` si existe.

## Desinstalar

```bash
sudo pacman -Rns camdirect-local
```

## Notas

- Solo release estable; no hay paquete rolling `-git`.
- El paquete enlaza dinámicamente `ffmpeg` del sistema; no incluye FFmpeg LGPL.
- Si Arch cambia el SONAME mayor de FFmpeg, actualizar/recompilar el paquete.
- Proceso completo de release en `docs/RELEASING.md`.
