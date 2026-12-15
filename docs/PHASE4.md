# Fase 4 — Estabilidad HD

Fecha: 2026-12-13 (actualizado 2026-12-14)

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

- `./scripts/check.sh`: fmt, clippy `-D warnings`, tests de audio (precarga, tiempo real, catch-up, exceso de fuente con WSOLA, stall, reset, estéreo, adaptación de target) y WSOLA.
- Sincronía A/V estable en pruebas: `|av_skew_ms|` mediana ~11–13 ms, p95 ~18–19 ms.
- `v0.1.0` (target fijo 200 ms): 5 min dio underrun ~5.2 %, drops ~1.2 s de arranque, seeks 2, `age_ms` ~50–340 ms.
- `0.1.1-dev` pre-adaptativo (target fijo 300 ms): 5 min dio underrun 15.57 s (5.26 %), dropped 4.75 s, seeks 8, `age_ms` mediana 257 ms.
- `0.1.1-dev` adaptativo (target 300→550 ms): 5 min dio underrun 14.06 s (4.76 %), dropped 3.70 s, startup_dropped 0.60 s, seeks 5, `age_ms` mediana 490 ms, p95 567 ms.
- Diagnóstico de red en vivo: `net max_gap_ms` mediana 365 ms, p95 972 ms, máx 1638 ms; los peores underruns coinciden con gaps de 1.4–1.6 s.
- Conclusión: gestión de cola/WSOLA funciona y mantiene sincronía, pero la entrega en ráfagas de cámara/WiFi domina la continuidad. El buffer adaptativo a 550 ms no alcanza para gaps >1 s y sube demasiado la latencia.
- Detalle completo de experimentos, mediciones y decisiones en `docs/AUDIO.md`.
- Cambios de generación/reconexión limpian cola, timeline, decoder y reloj de audio.

## Evidencia previa

En la prueba anterior, a las 21:30:30 el contador de la conexión cayó de 11 MB a 133 bytes. La conexión nueva recibió solo la cabecera y no media. Eso explica el congelamiento.

## Pendiente

- Medir red con mismo equipo por Ethernet / cámara cerca del AP; comparar `net max_gap_ms`.
- Instrumentar motivo de underrun (`queue_empty`, `wait_ahead`, lookahead WSOLA, piso catch-up).
- Decidir tope de target/latencia (evaluar cap ~400 ms) tras prueba de red.
- Prueba de 30 minutos HD/SD con interrupciones controladas y reconexión.
- Validación auditiva de WSOLA (voz/música, pitch/artefactos).
- Reducir latencia PTZ y mostrar feedback de comandos.
- Persistir o no el fallback según preferencia del usuario.
- `0.1.1` no está publicado: los commits `704ef8a` y `18abaa1` están en `main` pendientes de evaluación/release.
