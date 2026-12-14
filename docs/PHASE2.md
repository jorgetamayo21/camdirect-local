# Fase 2 — Ajustes, PTZ, presets, HD/SD y reconexión

Fecha: 2026-12-13

## Implementado

- Ventana de ajustes:
  - IP, puerto, usuario y contraseña.
  - Stream Substream/Principal.
  - Audio on/off y dispositivo de salida.
  - Velocidad PTZ por defecto.
  - Alta, edición y borrado de presets.
- Persistencia en `~/.config/camdirect-local/config.toml` (600).
- Migración inicial desde `~/.config/wifi_cam.env` si no hay config propia.
- PTZ:
  - Flechas con movimiento continuo y stop al soltar.
- Flechas del teclado (↑↓←→) con el mismo hold/release.
  - Watchdog: stop automático si no hay refresco en 2 s.
  - Stop y Giro continuo.
  - Velocidad 1–63.
- Presets:
  - Ir, guardar y borrar.
  - Presets 1–8; Home de la cámara no se expone.
- Selector rápido Substream/Principal en la barra superior.
- Reconexión automática:
  - Backoff de 2 s.
  - Generación de stream para resetear decoder, resampler, reloj de audio y cola de vídeo.

## Configuración

```toml
[camera]
host = "192.0.2.10"
port = 80
username = "admin"
password = "<device_password>"
stream = 12

[audio]
enabled = true
# device = "Nombre exacto del dispositivo"; omitir usa el predeterminado

[ptz]
speed = 20

[[ptz.presets]]
number = 1
label = "Entrada"
```

No versionar la configuración real.

## Verificado

- `cargo test --workspace --all-targets`: 14 tests.
- `PtzClient` Rust contra la cámara: `stop` respondió OK.
- App release: vídeo + audio + ajustes + PTZ visibles.
- Serialización TOML y guardado de archivo probados.
- Substream por defecto; Principal disponible por selector.

## Corrección UI

- Panel PTZ en layout vertical con scroll.
- Cruz 3x3: arriba, izquierda, stop, derecha, abajo.
- Stop al centro con tooltip; no corta el vídeo.
- Giro continuo, velocidad y presets debajo.
- Teclado: flechas para mover; soltar detiene.

## Limitaciones

- La reconexión no se probó cortando la cámara físicamente.
- HD no se probó en la app; el SDP confirma 1280x720 en `/livestream/11`.
- Si la red cae mientras la cámara se mueve, el stop puede fallar; el watchdog
  reintenta el stop al recuperar el worker.
- Sin empaquetado FFmpeg todavía.

## Siguiente

Fase 3: FFmpeg LGPL mínimo, AppImage, prueba en entorno limpio.
