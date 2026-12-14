# Fase 4 — Estabilidad HD

Fecha: 2026-12-13

## Objetivo

Evitar que HD quede congelado cuando la conexión se corta o deja de recibir media.

## Implementado

- Watchdog de media: si no entra vídeo/audio en 4 s, se reconecta.
- Fallback automático Principal → Substream:
  - Tras 2 intentos consecutivos sin media en `/livestream/11`.
  - Cambia a `/livestream/12` en memoria y muestra “Principal inestable: usando Substream”.
  - No persiste el cambio; se puede volver a Principal desde la barra.
- Cierre limpio del pipeline:
  - `Pipeline::shutdown` marca stop y une hilos.
  - Se cierra la conexión vieja antes de abrir otra.
- Audio sincronizado con PTS y reloj audible real:
  - Cola de PCM con PTS por chunk; objetivo inicial de precarga 120 ms.
  - Buffer de jitter adaptativo 200–350 ms según underruns; techo de recorte con margen para ráfagas.
  - Reloj audible anclado a `OutputCallbackInfo::playback` de cpal; los underruns pausan el timeline.
  - Deriva de reloj/relación PTS–muestras corregida con micro-resampling suave (±5 % máximo, sin cortes).
  - Solo se descarta audio con fade cuando la cola supera el techo o hay un salto/atraso grande; sin resync de 500 ms.
  - Flush completo solo al reconectar/cambiar generación.
  - `BufReader` de 512 bytes en `cam-core` para reducir ráfagas de lectura.
- Vídeo sincronizado con el audio audible:
  - La UI elige el frame cuyo PTS coincide con el audio audible (±20 ms).
  - Si el audio aún no arrancó o falla, usa el último frame disponible: no se congela.
  - `frame_tx` acotado a 4 y `try_send` para que el hilo de red nunca se bloquee por vídeo.
- Logs nuevos:
  - `stream: sin datos, reconectando`
  - `stream: Principal inestable, cambiando a Substream`
  - `audio: chunks=… queue_ms=… target_ms=… ema_ms=… err_ms=… underrun_ms=… dropped_ms=… step=… device_ms=… seeks=… reanchors=…`
  - `display: fps=… age_ms=… queue=… av_skew_ms=…`

## Verificado

- `./scripts/check.sh`: fmt, clippy `-D warnings`, tests de audio (precarga, tiempo real, exceso de fuente, deriva, stall/reanclaje, reset, estéreo).
- Pruebas en vivo HD: `av_skew_ms` acotado (~0–20 ms), cola de audio ~150–250 ms en red estable, sin resync de 500 ms.
- En red con ráfagas fuertes el jitter buffer adapta el objetivo; la latencia extra queda acotada por la ráfaga de la cámara/WiFi (~200–350 ms), no crece sin límite.
- Cambios de generación/reconexión limpian cola, reloj y decoder.
- Cierre con `TERM`: sin procesos ni sockets al finalizar.

## Evidencia previa

En la prueba anterior, a las 21:30:30 el contador de la conexión cayó de 11 MB a 133 bytes. La conexión nueva recibió solo la cabecera y no media. Eso explica el congelamiento.

## Pendiente

- Prueba de 30 minutos HD/SD con interrupciones controladas.
- Reducir latencia PTZ y mostrar feedback de comandos.
- Medir en red con menos jitter (Ethernet/canal WiFi) y, si baja, reducir el jitter buffer adaptativo.
- Mejorar la red: host por Ethernet, ubicación/canal de cámara.
- Persistir o no el fallback según preferencia del usuario.
