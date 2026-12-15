# Releases

Política: versionado SemVer con tags estables `vX.Y.Z`. `main` es desarrollo y
no se publica como paquete rolling.

## Versionado

- `v0.1.x`: fixes compatibles.
- `v0.2.0`: features o cambios de configuración/protocolo.
- Opcional: `vX.Y.Z-rc.N` antes de estable.
- Un tag = un GitHub Release con todos los artefactos disponibles.

## Antes de tag

1. Actualizar `pkgver` en `packaging/arch/PKGBUILD` y, si corresponde,
   `Cargo.toml` y documentación.
2. Pasar `./scripts/check.sh`.
3. Probar app real: vídeo, audio, PTZ y reconexión.
4. Commitear todos los cambios.

## Tag y release

Crear tag anotado y subirlo:

```bash
git tag -a v0.1.0 -m "CamDirect Local 0.1.0"
git push origin v0.1.0
```

Con el árbol limpio y `HEAD` en el tag, ejecutar:

```bash
./scripts/release.sh
```

El script:

- verifica `HEAD == tag`;
- corre `./scripts/check.sh`;
- construye la AppImage desde ese tag y genera `.sha256`;
- crea `camdirect-local-<version>.tar.gz` con `git archive` desde el tag;
- crea/actualiza el GitHub Release con AppImage, checksum y tarball;
- actualiza `sha256sums` del PKGBUILD estable.

Después commitear el checksum del PKGBUILD:

```bash
git add packaging/arch/PKGBUILD
git commit -m "build(arch): pin 0.1.0 release checksums"
git push origin main
```

## Arch Linux

`packaging/arch/PKGBUILD` instala `camdirect-local` desde el tarball del release.
Verificar con:

```bash
cd packaging/arch
updpkgsums
makepkg --cleanbuild --force
namcap PKGBUILD
```

No se mantiene paquete `-git`; los releases estables son la única vía oficial.

## Windows / Android futuro

Cuando existan, sus artefactos se adjuntan al mismo tag `vX.Y.Z` (instalador
Windows, APK/AAB Android) y se documentan en las notas del release. Si una
plataforma se atrasa, el release incluye los assets disponibles.
