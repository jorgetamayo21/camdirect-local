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
- Timeline viva compartida con el vídeo:
  - `LiveTimeline` en `cam-core` extrapola el PTS del último paquete de vídeo.
  - Audio apunta a `live_pts - target ms` adaptativo: base 300 ms (jitter 320 ms, offset 20 ms), sube hasta 550 ms ante underruns y baja lento tras 120 s estables. Vídeo sigue el mismo target.
  - Vídeo se elige por PTS contra el mismo timeline visible.
- Audio con catch-up y WSOLA:
  - Cola PCM con PTS; sin target adaptativo ratcheteado ni `trim_to_frames` de segundos.
  - Deriva chica: micro-resampling ±3 %.
  - Atraso > 50 ms: catch-up; velocidad suave hasta 1.25× con WSOLA (preserva tono) en `stretch.rs`.
  - Catch-up se suspende si el buffer baja del 65 % del target o tras un underrun (cooldown de 15 callbacks).
  - Salida con histéresis cuando skew vuelve a ~15 ms; vuelve a 1.0×.
  - Solo descarta audio vencido por PTS si el atraso supera 650 ms; con fade.
  - Reloj audible real vía `OutputCallbackInfo::playback` de cpal; underruns/silencios cuentan para métricas.
- Vídeo sincronizado:
  - La UI elige el frame cuyo PTS coincide con el audio audible (±20 ms).
  - Si el audio aún no arrancó o falla, usa el último frame disponible: no se congela.
  - `frame_tx` acotado a 4 y `try_send` para que red no se bloquee por vídeo.
- Logs nuevos:
  - `net: audio_packets=… max_gap_ms=…` cada 5 s
  - `stream: sin datos, reconectando`
  - `stream: Principal inestable, cambiando a Substream`
  - `audio: chunks=… queue_ms=… target_ms=… ema_ms=… err_ms=… underrun_delta_ms=… dropped_delta_ms=… startup_dropped_ms=… dropped_total_ms=… rate=… catchup=… catchup_pct=… device_ms=… seeks=…`
  - `display: fps=… age_ms=… queue=… av_skew_ms=…`

## Verificado

- `./scripts/check.sh`: fmt, clippy `-D warnings`, tests de audio (precarga, tiempo real, catch-up tras stall, exceso de fuente con WSOLA, stall largo, reset, estéreo) y WSOLA (alineación/overlap).
- Prueba en vivo HD: `|av_skew_ms|` ~5–20 ms, `age_ms` ~100–200 ms, cola ~150–350 ms, catch-up activo tras ráfagas y vuelta a 1.0×.
- Sin resync de 500 ms; `seeks=0` salvo descarte de audio vencido >650 ms.
- Cambios de generación/reconexión limpian cola, timeline, decoder y reloj de audio.

## Evidencia previa

En la prueba anterior, a las 21:30:30 el contador de la conexión cayó de 11 MB a 133 bytes. La conexión nueva recibió solo la cabecera y no media. Eso explica el congelamiento.

## Pendiente

- Prueba de 30 minutos HD/SD con interrupciones controladas.
- Reducir latencia PTZ y mostrar feedback de comandos.
- Medir en red con menos jitter (Ethernet/canal WiFi) y, si baja, reducir el jitter buffer adaptativo.
- Mejorar la red: host por Ethernet, ubicación/canal de cámara.
- Persistir o no el fallback según preferencia del usuario.
