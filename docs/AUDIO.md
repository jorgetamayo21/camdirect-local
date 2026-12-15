# Audio: investigación, ensayos y estado

Documento de memoria técnica del subsistema de audio. Resume arquitectura,
mediciones, hipótesis descartadas, bugs encontrados y resultados negativos.

## Problema inicial

- Commit `2adc51c`: vídeo en vivo, audio con buffer de 500 ms y resync por umbral.
- Síntoma: audio 500–650 ms atrasado, resync cada ~5 s, microcortes y desfase A/V.
- Causa observada: el reloj de audio contaba muestras entregadas a cpal, no audio
  audible; ignoraba buffer del dispositivo, underruns y descartes por overflow.
- Primer parche `2a0ed70`: reloj audible con `OutputCallbackInfo::playback`,
  cola con PTS, micro-resampling, vídeo alineado al audio. Mejoró sincronía pero
  dejó latencia ~350–400 ms y drops grandes durante ráfagas.

## Arquitectura actual

```text
Cámara HTTP -> cam-core (RtpClock, LiveTimeline, AAC ADTS)
  -> pipeline:
     red (video_tx bounded 4 try_send; audio_tx bounded 128)
     decode H.264 -> VideoFrame(received_at, PTS)
     decode AAC -> swresample -> AudioSink.push(chunk_pts, PCM)
  -> audio.rs:
     cola PCM [f32;2] con spans PTS
     reloj audible = LiveTimeline - target_ms
     catch-up con WSOLA (stretch.rs) + micro-resampling
     salida cpal
  -> app.rs:
     muestra frame cuyo PTS coincide con el audio audible (±20 ms)
     fallback a último frame si audio no arrancó
```

### Timeline viva

- `cam_core::clock::LiveTimeline` se actualiza con cada paquete de vídeo:
  `(received_at, pts_us)` y extrapola `live_pts(now)`.
- Audio objetivo: `desired_pts = live.pts_at(wall) - jitter_target + 20 ms`.
- `jitter_target` base 320 ms (latencia de presentación 300 ms).
- Target adaptativo: sube +30 ms (+60 ms si underrun de ventana ≥200 ms) por
  ventana de 5 s con underrun ≥30 ms, hasta jitter 570 ms (latencia 550 ms).
- Baja −10 ms cada 120 s estables (24 ventanas de 5 s), mínimo 300 ms.
- `audible_pts_us(now) = live.pts_at(now) - (jitter_target - 20 ms)`; vídeo usa
  ese valor, así sigue automáticamente el target adaptativo.

### Catch-up y calidad

- Catch-up activo si error `front_pts - desired_pts <= -50 ms`; sale con
  histéresis a −15 ms.
- Velocidad suave hasta 1.25×; por debajo de 1.03× se usa interpolación lineal
  (micro-resampling ±3 % para deriva chica).
- Desde 1.03× se usa WSOLA en `crates/camdesktop/src/stretch.rs`:
  - hop de síntesis 10 ms, ventana Hann 20 ms, overlap-add 50 %;
  - búsqueda de correlación en mono dentro de ±(delta/2) para no sesgar la
    velocidad efectiva;
  - desempate hacia el centro de la ventana para evitar quedarse en el mínimo;
  - `block0` sin ventana; bloques siguientes OLA; crossfade/fade-in al entrar.
- Piso de catch-up dinámico: 65 % de la latencia objetivo actual. Si el buffer
  baja del piso, se suspende catch-up y se vuelve a 1.0×.
- Tras un underrun: cooldown de 15 callbacks sin catch-up.
- Descarte solo por PTS vencido: si `desired - front > 650 ms`, se descarta
  audio hasta dejar 50 ms de margen, con fade. Cuenta `seeks`.
- `startup_dropped_frames` separa descartes de los primeros 5 s; no suman a
  `dropped_frames` ni a `seeks`.
- Reloj de salida: `AudioClock` real vía `OutputCallbackInfo::playback` de cpal
  se usa solo para `playback_wall` de cada callback; el tiempo audible se modela
  con `LiveTimeline`.

### Por qué no `StreamClock` de pared

Se probó un `StreamClock` global `PTS≈pared` (aún presente en `clock.rs` como
utilidad/tests). Falló en vivo: la cámara entrega audio en ráfagas de arranque
con PTS adelantados a la pared; la cola creció a ~1.8 s y el objetivo de pared
no drenaba. Se reemplazó por `LiveTimeline` basada en el PTS del último paquete
de vídeo, que sigue la línea temporal real de la cámara.

## Mediciones de entrega cruda

Captura directa HTTP con Python (misma LAN, sin app):

### HD `/livestream/11` (20 s)
- Paquetes audio: 156; pared 19.7 s; contenido 19.97 s; ratio 1.0148.
- Gaps entre paquetes audio (ms): p50 134, p90 257, p95 288, p99 330, máx 408.
- Ráfagas ≤50 ms: tamaño máx 3, promedio 1.33.

### SD `/livestream/12` (20 s)
- Paquetes audio: 156; pared 19.8 s; contenido 19.97 s; ratio 1.0072.
- Gaps (ms): p50 103, p90 308, p95 330, p99 481, máx 617.
- Ráfagas ≤50 ms: tamaño máx 4, promedio 1.64.

Conclusión: el stream entrega en ráfagas y con gaps muy variables. No es solo
la cola de la app. `BufReader` se redujo a 512 B en `cam-core` para suavizar
lectura; `net: audio_packets=… max_gap_ms=…` lo registra en vivo.

## Historial de ensayos

### `2adc51c` — resync 500 ms (v0.1.0)
- Buffer FIFO 500 ms; resync limpia todo si lag >500 ms.
- Resultado: latencia cíclica 0–500 ms, cortes cada ~5 s. Insuficiente.

### `2a0ed70` / `ebb85d9` — PTS + WSOLA
- Se reemplazó el trim de 500 ms por cola con PTS, target fijo y catch-up WSOLA.
- Pruebas 48 s: sync 5–19 ms, age 115–230 ms; pero latencia ~350–400 ms y
  drops por ráfagas.
- Prueba larga 12 min: `underrun` 1.67 s (0.23 %), `dropped` 15.1 s (2.1 %),
  eventos de 1.4–3.1 s con ráfagas de contenido 5.38 s entregado en 2 s.
- Aprendizaje: `trim_to_frames` por longitud de cola borra audio válido; el
  objetivo debe basarse en PTS/live, no solo en tamaño de cola.

### `704ef8a` — piso fijo 140 ms y target 300 ms
- Target base 300 ms, piso 140 ms, cooldown no existía aún.
- Log de 5 min de `0.1.1-dev` (antes de adaptativo): `underrun` 15.57 s
  (5.26 %), `dropped` 4.75 s, `seeks` 8, `age_ms` mediana 257 ms, p95 323.
- `net max_gap_ms` en ese entorno: mediana 365 ms, p95 972 ms, máx 1638 ms.
- El arranque limpio funcionó (`startup_dropped=0`), pero había underruns
  estables y eventos grandes.

### `18abaa1` — buffer adaptativo
- Target sube hasta 550 ms; piso 65 %; cooldown 15 callbacks; clasificación de
  drops de primeros 5 s.
- Log de 5 min `0.1.1-dev` adaptativo:
  - target: 300→330→390→450→480→510→540→550 ms (queda al máximo);
  - `underrun` 14.06 s (~4.76 %), 57/58 intervalos, mediana 124 ms/5 s;
  - `dropped` 3.70 s en 5 eventos; `startup_dropped` 0.60 s; `seeks` 5;
  - `queue_ms` mediana 625 ms, p95 870, máx 1195;
  - `age_ms` mediana 490 ms, p95 567; `av_skew` mediana 13 ms, p95 19;
  - `net max_gap_ms` mediana 365, p95 972, máx 1638 ms;
  - peores underruns coinciden con gaps de 1.4–1.6 s.
- Veredicto: adaptativo reduce un poco underrun/drops pero duplica latencia y
  no resuelve gaps mayores que 550 ms. No publicar `0.1.1` así.

## Bugs y decisiones registradas

- `swr_convert_frame`: se usan las muestras reales de `output.samples()` y no
  se asume padding de +256; en pruebas 1024 muestras AAC @8k dieron ~5645
  frames @44.1k (128 ms).
- Backpressure de vídeo: `video_tx` pasó de 64 con `send_timeout` a 4 con
  `try_send`, para que un decoder lento no bloquee el hilo de red ni agrupe
  audio en ráfagas artificiales. `frame_tx` sigue acotado a 8.
- El vídeo no se congela: si audio no arrancó/falla, se muestra último frame.
- `ureq` se compiló sin TLS (`default-features=false, features=["gzip"]`): la
  app solo habla HTTP local. Evita `rustls/ring` y el link roto observado al
  empaquetar en Arch; también acelera build.
- Reloj/target auditable: log cada 5 s con `target_ms`, `queue_ms`, `ema_ms`,
  `err_ms`, `underrun_delta_ms`, `dropped_delta_ms`, `catchup_pct`; red con
  `net: max_gap_ms`.

## Pendiente / próximos experimentos

- Medir red con host por Ethernet o cámara más cerca del AP; comparar
  `net max_gap_ms` en mismas condiciones.
- Instrumentar motivo de underrun: cola vacía, `wait_ahead`, lookahead WSOLA,
  piso de catch-up. Hoy `underrun_frames` agrupa todos los silencios.
- Evaluar si conviene cap de target menor (p. ej. 400 ms) para no duplicar
  latencia cuando la red no puede garantizar continuidad.
- Prueba de 30 min HD/SD con interrupciones controladas y reconexión.
- Validación auditiva de WSOLA en voz/música y spectrograma; tests de
  continuidad/RMS/pitch.
- Windows y Android: mismo `cam-core`; empaquetado por plataforma y tags
  estables compartidos; ver `docs/RELEASING.md`.
