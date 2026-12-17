# Arch Linux

Stable package using the system FFmpeg and ALSA.

## Dependencies

- `base-devel` (for `makepkg`)
- `rust`
- `pkgconf`
- `ffmpeg` 9.1+
- `alsa-lib`

## Build and install

```bash
cd packaging/arch
makepkg -si
```

The package downloads the `v$pkgver` release tarball from GitHub and verifies
its `sha256`. For a new version, update `pkgver` and the checksum with
`updpkgsums` after publishing the release.

## Verify without installing

```bash
namcap PKGBUILD
makepkg --cleanbuild --force
sudo pacman -U camdirect-local-*.pkg.tar.zst
```

## Usage

```bash
camdirect-local
```

It also shows up in the menu as **CamDirect Local**.

Configuration: `~/.config/camdirect-local/config.toml` (mode 600).
The first run opens Settings; it migrates from `~/.config/wifi_cam.env` if it
exists.

## Uninstall

```bash
sudo pacman -Rns camdirect-local
```

## Notes

- Stable releases only; there is no rolling `-git` package.
- The package dynamically links the system `ffmpeg`; it does not include the
  LGPL FFmpeg build.
- If Arch changes FFmpeg's major SONAME, update/rebuild the package.
- Full release process in `docs/RELEASING.md`.
