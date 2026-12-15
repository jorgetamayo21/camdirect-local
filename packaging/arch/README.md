# Arch Linux

Paquete nativo usando FFmpeg y ALSA del sistema.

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

`makepkg` clona el repo local en `src/` y usa el último commit de `HEAD`.
Antes de empaquetar cambios locales, commitearlos.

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

- El paquete enlaza dinámicamente `ffmpeg` del sistema; no incluye FFmpeg LGPL.
- Si Arch cambia el SONAME mayor de FFmpeg, actualizar/recompilar el paquete.
- Para publicar en AUR o compilar desde otra máquina, cambiar `source` por el
  tarball o URL `git+https://` del repositorio.
