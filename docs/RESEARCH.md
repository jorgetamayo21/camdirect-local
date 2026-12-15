# Investigación

## Repos revisados

- `jingle-jew/esee-cloud-home-assistant`: integración local para Home Assistant.
  Usa Bubble/go2rtc, snapshots NetSDK y CGI local para PTZ. Requiere HA y host.
  Sirvió como referencia de endpoints PTZ.
- `Smeagolworms4/ha-eseecloud`: integración para cámaras a batería por kp2p/nube.
  No aplica a este modelo con HTTP local.
- `dooxlait/hiseeu-kp2p`: kp2p local para NVRs con WebSocket en puerto 10000.
  No aplica: esta cámara solo expone HTTP 80.
- `natureglass/haven-tizen-ha`: cliente Samsung Tizen para cámaras de HA por HLS.
  Requiere HA y host.
- `go2rtc` con source `eseecloud://`: lee el stream, pero solo soporta audio
  G711. Esta cámara envía AAC.
- `Frigate`/`Jellyfin`: NVR y clientes de medios; no integran esta cámara directo.

## Decisión

La ruta con Home Assistant se descartó porque exige un host. La app será directa:

- Rust para protocolo, red y UI.
- FFmpeg embebido para decode.
- cpal para audio.
- Sin navegador, sin servidor, sin `ffplay`.

## Audio y entrega del stream

- La cámara entrega audio AAC en ráfagas y con jitter variable (gaps p95
  ~288–330 ms y máx 408–617 ms en captura cruda HD/SD; en pruebas con app se
  observaron `net max_gap_ms` de hasta 1.6 s).
- El timestamp RTP de audio/vídeo está en microsegundos, pero no conviene mapear
  PTS a reloj de pared: en arranque la cámara manda ráfagas con PTS adelantados.
  Se usa `LiveTimeline` del último paquete de vídeo.
- Alternativas evaluadas:
  - resync destructivo de 500 ms: descartado por cortes cíclicos;
  - buffer FIFO grande/trim por longitud: descartado porque descarta audio válido;
  - WSOLA con micro-resampling y buffer adaptativo: elegido; preserva tono y
    mantiene sincronía, aunque la continuidad depende del jitter de red.
- Detalle de experimentos, métricas y bugs en `docs/AUDIO.md`.
