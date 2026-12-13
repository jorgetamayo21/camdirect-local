# Fase 1 — Vídeo, audio y ventana mínima

Fecha: 2026-12-13

## Objetivo

Ver la cámara con audio sincronizado, sin ajustes ni PTZ.

## Implementado

- `crates/camdesktop/src/pipeline.rs`:
  - Hilo de red directo a la cámara.
  - Hilo de decode H.264.
  - Hilo de decode AAC + resample.
  - Canales acotados entre etapas.
- `crates/camdesktop/src/audio.rs`:
  - Salida `cpal` F32/I16/U16.
  - Ring buffer de 1 segundo.
  - Reloj de audio por muestras reproducidas.
- `crates/camdesktop/src/app.rs`:
  - Ventana `egui`.
  - Textura RGBA del vídeo.
  - Selección de frame por reloj de audio.
  - Estado y datos de audio.
- `crates/camdesktop/src/main.rs`: arranque de la app.

## Prueba

Comando:

```bash
cargo run -p camdesktop
```

Prueba continua debug de 5 min 26 s:

```text
video frames=4547
audio chunks=2514
audio clock=321002094 us
RSS=~278 MB
CPU debug=~89%
```

Prueba continua release de 5 min 38 s:

```text
video frames=4707
audio chunks=2637
audio clock=336596562 us
RSS=~224 MB
CPU release=~18.4%
```

- Sin errores, sin desconexiones.
- Audio activo en PipeWire: `float32le 2ch 44100Hz`.
- Ventana `CamDirect Local` visible.
- Vídeo renderizado distinto de negro.
- Stream SD por defecto: 640x360.
- Sin host, sin archivos, sin `ffplay`.

## Build release

- Binario release: 31 MB.
- Binario con `strip`: 23 MB.
- FFmpeg todavía del sistema; falta empaquetado LGPL.

## Limitaciones actuales

- Sin reconexión automática.
- Sin ajustes ni PTZ.
- Sin presets.
- Sin selector HD/SD.

## Siguiente

Fase 2: ajustes, PTZ, presets, selector HD/SD y reconexión.
