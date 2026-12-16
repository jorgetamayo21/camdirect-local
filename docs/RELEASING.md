# Releases

Política: versionado SemVer con tags estables `vX.Y.Z`. `main` es desarrollo y
no se publica como paquete rolling.


## Estado publicado

- `v0.1.2` (2026-12-16): latencia elástica para huecos de red (`GapPolicy`):
  el silencio de un hueco queda como atraso (tope 800 ms) y se recupera al
  2.5 %, sin descartar audio ni acelerar a 1.25×; el vídeo sigue al audio.
  Mismos assets que `v0.1.1` con la versión nueva.
- `v0.1.1` (2026-12-15): primer release del repositorio público.
  - Assets: `CamDirectLocal-0.1.1-x86_64.AppImage`, su `.sha256` y
    `camdirect-local-0.1.1.tar.gz` (fuente para el PKGBUILD).
  - Audio: reloj de reproducción suavizado (`PlayoutClock`) con warmup de
    arranque, registro de eventos de audio, reconexión inmediata con causa en
    el log y descarte de paquetes RTP inválidos sin cortar la conexión.
- `v0.1.0` (2026-12-14): el tag existe, pero su release se publicó en el
  repositorio privado anterior, antes de reescribir el historial. Este
  repositorio no tiene release `v0.1.0`.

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
git tag -a vX.Y.Z -m "CamDirect Local X.Y.Z"
git push origin vX.Y.Z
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
git commit -m "build(arch): pin X.Y.Z release checksums"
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
