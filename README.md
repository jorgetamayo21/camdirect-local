# CamDirect Local

Cliente de escritorio local para cámaras EseeCloud/JUAN con API HTTP compatible.
La app conecta directo a la cámara: sin nube, sin host y sin servidor.

## Estado

Release estable `v0.1.2`: Linux AppImage con FFmpeg LGPL y paquete Arch
([Releases](https://github.com/jorgetamayo21/camdirect-local/releases)). Audio con
reloj de reproducción suavizado, latencia elástica ante huecos de red, catch-up
WSOLA, buffer adaptativo y registro de
eventos de audio/red. La app es Rust + egui + FFmpeg, con PTZ por mouse y flechas del
teclado. Los prototipos Python/JS quedan como referencia.

Objetivo v1 (Linux):

- Ver vídeo H.264 con audio AAC.
- Mover la cámara por PTZ.
- Guardar y usar presets.
- Ventana de ajustes.
- App autocontenida, sin `ffplay` externo.

## Estructura

```text
crates/cam-core/       protocolo, red, demux, PTS, PTZ
crates/camdesktop/     app de escritorio
docs/                  plan, protocolo, audio, releases, seguridad
packaging/             FFmpeg LGPL, AppImage, Arch
prototypes/python/     scripts Python/JS de referencia
assets/                iconos e imágenes
scripts/               helpers de desarrollo
```

## Configuración

`~/.config/wifi_cam.env` (modo 600, fuera del repo):

```bash
CAM_USER=admin
CAM_PASS=<device_password>
CAM_IP=<IP local de tu cámara>
```

Sin `CAM_IP` se usa `192.0.2.10`, una IP de documentación que no responde.
Cómo obtener la `device_password`: runbook en `AGENTS.md`.

## Prototipos

Requieren `~/.config/wifi_cam.env` (ver arriba).

```bash
./prototypes/python/watch.sh
./prototypes/python/watch.sh --stream 11
./prototypes/python/ptz.sh up
./prototypes/python/snapshot.sh
```

El visor HLS con host queda como prototipo opcional:

```bash
./prototypes/python/live.sh
```

No es necesario para la app final.

`prototypes/python/capture-playback.sh` guarda grabaciones de la microSD
reproducidas en el portal web del fabricante. Inicias sesión tú, a mano, y solo
captura lo que tu navegador ya recibe. Úsalo solo con tu propia cuenta y tus
propias grabaciones, y revisa los términos de servicio del portal.

## Instalación Linux

Releases estables: [GitHub Releases](https://github.com/jorgetamayo21/camdirect-local/releases).

Arch Linux:

```bash
cd packaging/arch
makepkg -si
```

También hay AppImage autocontenida en cada release. Proceso de publicación en
`docs/RELEASING.md`.

## Desarrollo

```bash
cargo check
./scripts/check.sh
```

Estado de audio y ensayos: `docs/AUDIO.md`. Plan y roadmap: `docs/PLAN.md`.
Releases: `docs/RELEASING.md`.

## Seguridad

- No versionar credenciales, capturas, HAR, PCAP ni vídeo.
- La contraseña de la cámara vive fuera del repo, en `~/.config/wifi_cam.env` (600).
- Config de la app: `~/.config/camdirect-local/config.toml` (600).

Ver `SECURITY.md`.

## Licencia

MIT para el código de CamDirect Local.

Terceros:

- FFmpeg: LGPL, enlazado dinámicamente en la distribución.
- hls.js: Apache-2.0, solo en prototipos.
