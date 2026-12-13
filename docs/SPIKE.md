# Spike Fase 0

Fecha: 2026-12-13

## Objetivo

Validar protocolo, decode FFmpeg y sincronía antes de la UI.

## Implementado

- `cam-core`: config, HTTP Basic, SDP, RTP, H.264 Annex B, ADTS, reloj PTS.
- `camdesktop/examples/probe.rs`: conexión directa y decode.
- 10 tests unitarios en `cam-core`.

## Comando

```bash
cargo run -p camdesktop --example probe
```

Requiere `~/.config/wifi_cam.env` con `CAM_USER` y `CAM_PASS`.

## Resultado

```text
conectado: video_pt=96 audio_pt=Some(104)
video: 640x360 frames=179 pts=Some(132129)..Some(12846129)
audio: 8000 Hz channels=1 frames=100 pts=Some(152129)..Some(12812129)
```

- FFmpeg 9 + `ffmpeg-next` 9.1.0 funcionan.
- H.264 in-band SPS/PPS decodifica sin intervención.
- AAC ADTS 8 kHz mono decodifica.
- PTS monotónicos y en microsegundos.
- Diferencia A/V inicial: ~20 ms.
- Sin escritura de archivos, sin host, cámara intacta.

## Hallazgos

- El timestamp RTP es microsegundos (1 MHz), no 90 kHz / 8 kHz.
- Cada paquete RTP de vídeo es un access unit completo.
- El audio ADTS trae `AudioSpecificConfig` derivable del header.
- El primer PTS no arranca en cero; conviene normalizar en la app.

## Pendiente

- Resample y salida `cpal`.
- Video a textura `egui`.
- PTZ y presets.
- Ventana de ajustes.
- Empaquetado LGPL.
