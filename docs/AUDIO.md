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

## Simulador de trazas (2026-12-14)

Herramientas para evaluar cambios con datos reales y en segundos, sin escuchar
ni esperar 5 minutos por prueba:

```bash
# 1) grabar una traza: solo llegada + cabecera RTP; sin vídeo ni audio
cargo run -p cam-core --example record_trace -- --stream 12 --seconds 300 --out traces/sd.csv
# 2) reproducirla contra el AudioSink real en tiempo simulado
cargo run --release -p camdesktop --example audio_sim -- traces/sd.csv [--period-ms 21]
```

- `traces/` está en `.gitignore`. Las trazas no tienen media ni credenciales.
- `audio_sim` usa el mismo `AudioSink` que la app (`camdesktop` ahora es
  lib + bin) y compara cuatro variantes de entrada: `live=raw|smooth`
  (ancla por paquete de vídeo vs. reloj suavizado) y `pts=raw|cont` (PTS de
  audio de la cámara vs. continuo por conteo de muestras).
- Los cortes se clasifican por motivo (`UnderrunReason`): `empty` (cola vacía),
  `wait` (hay audio pero va por delante del objetivo) y `wsola` (falta
  lookahead). El log de la app también muestra el desglose.
- Latencia = `playback - audible_pts - tránsito mínimo`. Métricas desde t=5 s.

### Resultados con trazas de 5 min (misma red, 2026-12-14, periodo 10 ms)

| Traza | Variante | corte % | vacía ms | espera ms | cortes/min | lat p50 ms |
|-------|----------|---------|----------|-----------|------------|------------|
| SD | `live=raw pts=raw` (app actual) | 0.98 | 356 | 2540 | 26.8 | 610 |
| SD | `live=smooth pts=raw` | 0.37 | 1099 | 0 | 2.2 | 474 |
| SD | `live=smooth pts=cont` | 0.34 | 709 | 280 | 1.8 | 532 |
| HD | `live=raw pts=raw` (app actual) | 2.20 | 254 | 6230 | 31.7 | 594 |
| HD | `live=smooth pts=raw` | 0.74 | 2188 | 0 | 2.4 | 550 |
| HD | `live=smooth pts=cont` | 0.70 | 1693 | 370 | 2.6 | 545 |

Trazas: vídeo a **14 fps** (Δpts 71 ms) en SD y HD; Δpts de audio 102–174 ms
(mediana 120) para 128 ms de contenido; jitter de tránsito vídeo p99 400–506 ms,
máx 775–937 ms; 46–77 saltos atrás >80 ms del ancla por minuto.

Conclusiones:

- **Causa principal confirmada:** `LiveTimeline` se reancla con cada paquete de
  vídeo y arrastra el jitter de red al control. La mayoría del silencio de la
  app actual es `wait` (espera por adelanto), no cola vacía. Con el reloj
  suavizado, `wait` cae a 0 y los cortes pasan de ~27–32/min a ~2/min, con
  menos latencia.
- El PTS continuo de audio aporta poco por sí solo.
- Lo que queda con reloj suavizado es `empty`: huecos reales de red (p99 de
  tránsito > target). Eso lo decide la política de target/huecos, no el reloj.
- Con periodo de callback de 21 ms (1024 frames a 48 kHz) aparece además
  `wsola` en la app actual (~1.3–2 s en 5 min) y catch-up 46–55 % del tiempo.
- El simulador da ~1–2 % de corte contra ~5 % en los logs reales de otro día
  (gaps de hasta 1.6 s). Falta calibrarlo: grabar traza y log de la app a la
  vez, y comprobar el periodo real del callback de cpal/PipeWire.

### `PlayoutClock` implementado (2026-12-15)

- `cam_core::clock::PlayoutClock`: `offset = pts - llegada`; referencia = máximo
  del offset en ventana de 10 s (tránsito mínimo); slew ≤5 % del tiempo de
  pared (50 ms/s); reinicio si el offset salta >2 s. Un paquete tardío no
  mueve el reloj. `pipeline.rs` lo alimenta con cada paquete de vídeo.
- `audio_sim` usa la misma estructura (`live=smooth`). Alimentarlo también
  con audio (`smooth-av`) no mejora y suma ~25 ms de latencia: descartado.
- App real, SD, 90 s (2026-12-15): primeros ~20 s con 810 ms de corte
  (640 ms `wait` en la primera ventana + catch-up mientras converge); después
  14 ventanas seguidas (70 s) con `underrun_delta_ms=0`, `rate≈1.000`,
  `catchup_pct=0`, `av_skew` 9–18 ms, `age_ms` 300–390, target 420 ms.
- Pendiente: transitorio de arranque (la primera ventana parte del offset del
  primer paquete); política de huecos reales `empty` > target; revisar si el
  target adaptativo debe partir del jitter medido; prueba larga HD/SD.

### Pruebas de 5 min con `PlayoutClock` y reconexión (2026-12-15)

| Prueba (SD, 5 min) | corte % | ventanas con corte | `wait` ms | descartado ms | `age_ms` p50 | A/V p50/p95 |
|--------------------|---------|--------------------|-----------|---------------|--------------|-------------|
| `18abaa1` (antes, otro día) | 4.76 | 57/58 | mayoría | 3700 | 490 | 13/19 |
| `PlayoutClock` #1 | 2.69 | 7/58 | 512 | 0 | 430 | 12/18 |
| `PlayoutClock` + reconexión #2 | 0.81 | 7/59 | 299 | 896 | 401 | 11/18 |

- #1: el 75 % del corte (5.9 s) fue una reconexión silenciosa del stream a los 40 s
  (el target volvió a 300 por `reset_stream`). El resto ≈ `hueco de red - target`
  (p. ej. 802 ms de hueco con target 550 → 247 ms de corte).
- Cambios tras #1:
  - `CameraStream::recv` descarta un RTP inválido bien delimitado (cuenta
    `skipped_packets`) en vez de tirar la conexión; una marca `$` inválida
    (desincronización) sigue reconectando.
  - `pipeline.rs` registra la causa: `stream: desconexión (timeout de lectura |
    la cámara cerró la conexión | protocolo | …) tras N s…`,
    `stream: reconectado, N ms sin media`, `stream: no se pudo conectar`.
  - Reintento inmediato si la conexión anterior entregó media; si no,
    0.5 s → 1 s → 2 s (antes 2 s fijos).
  - `net max_gap_ms` se mide también a través de reconexiones.
- #2: sin reconexiones, así que la ruta nueva solo está cubierta por tests. Los
  cortes vienen de huecos reales de red (máx. 987 ms). A los 215 s un hueco
  causó 1425 ms de corte + 896 ms descartados (3 seeks): la política de huecos
  (corte + descarte por PTS vencido) es lo siguiente a revisar.

### Eventos de audio, arranque y reset duplicado (2026-12-15)

- Registro de eventos (`audio-event: t=… …`), emitido por el hilo de audio:
  `silencio N ms (motivo) cola_antes err_antes`, `descarte N ms atraso=…`,
  `salto_pts delta=… cola_vaciada=…`, `target A->B ms`, `reset del stream`.
  En el simulador: `--events`. Cortes <1 ms no se registran.
- Simulador: `--inject-gap SEG:MS[:DRENAJE_MS]` y `--timeline DESDE:HASTA`.
  Un hueco deja ~`hueco - cola real` de silencio (la cola real es ~100 ms menor
  que el target, porque se mide contra el tránsito mínimo). Luego hay catch-up
  1.25× durante ~2 s, o un descarte si el atraso supera 650 ms (hueco ≳1.2 s).
  El evento real de 1425 ms de corte + 896 ms descartados con un hueco de
  987 ms no se reprodujo con huecos únicos, dobles ni con drenaje lento;
  sospecha: salto atrás de PTS (`salto_pts`), ahora registrado.
- 5 min SD con eventos: 0.22 % de corte (3 silencios: 85 ms de arranque,
  61 ms y 506 ms por huecos de red), 0 descartes, `age_ms` p50 286, A/V 9/18 ms.
  Arranque malo: la cola empezó en 1.4 s (`age_ms` 1296) y tardó ~20 s en bajar.
- Causa del arranque: al conectar, la cámara envía una ráfaga atrasada
  (40–400 ms en las trazas, ~1.1 s en la app). `PlayoutClock` se anclaba ahí y
  subía a 50 ms/s. Corrección: 3 s de warmup en los que el offset puede subir
  sin límite; el atraso inicial cae como descarte de arranque. Simulado con
  ráfaga de 1.1 s: en vivo a los 2 s (antes cola de 530 ms a los 19 s). Régimen
  estable sin cambios (SD 0.38 %, HD 0.73 %). App real, dos arranques de 60 s:
  `age_ms` 122–260 ms desde la primera ventana.
- El "doble pipeline" era un doble `sink.reset()`: la UI (`app.rs`) también
  reseteaba al ver una generación nueva, dependiendo del repintado. Quitado:
  solo resetea el hilo de audio, en orden con los datos. Un `reset` por conexión.

### Latencia elástica para huecos de red (2026-12-15)

- Política anterior (fija): cada hueco paga dos veces. Primero silencio
  (`hueco - cola`) y después catch-up a 1.25× durante ~2 s, o un descarte si el
  atraso pasa de 650 ms (hueco ≳1.2 s).
- `GapPolicy` (por defecto en la app):
  - Cada tramo de silencio por falta de audio (`empty`, `wsola`; no `wait`) se
    suma como atraso elástico, hasta 800 ms. El audio retoma donde se cortó,
    sin saltar ni acelerar.
  - El atraso se devuelve con un empuje fijo del 2.5 % (feedforward sobre el
    micro-resampling, tope 1.03): unos 32 s para 800 ms. Solo con el buffer
    sobre el piso; el lazo de error corrige el resto.
  - `audible_pts_us` incluye el atraso, así que el vídeo lo sigue (A/V sin
    cambios).
  - El silencio que excede el tope sigue la política anterior (catch-up o
    descarte).
- Log: `elastic_ms=` en `audio:` y `absorbido=N ms` en `audio-event: … silencio`.
- Simulador: `--elastic-max-ms 0` (latencia fija) y `--elastic-recover R`.

| Traza (5 min, periodo 21 ms) | política | corte % | descartado ms | seeks | catch % | lat p50/p95 ms |
|------------------------------|----------|---------|---------------|-------|---------|----------------|
| SD | fija | 0.37 | 0 | 0 | 3 | 503/561 |
| SD | elástica 2.5 % | 0.35 | 0 | 0 | 0 | 529/662 |
| HD | fija | 0.71 | 0 | 0 | 6 | 551/557 |
| HD | elástica 2.5 % | 0.67 | 0 | 0 | 0 | 553/836 |
| SD + 4 huecos¹ | fija | 1.28 | 1411 | 3 | 7 | 562/574 |
| SD + 4 huecos¹ | elástica 2.5 % | 1.12 | 0 | 0 | 13 | 572/1223 |
| HD + 4 huecos¹ | fija | 1.70 | 1304 | 3 | 9 | 551/557 |
| HD + 4 huecos¹ | elástica 2.5 % | 1.30 | 0 | 0 | 15 | 560/1205 |

¹ `--inject-gap 60:800 --inject-gap 120:1000 --inject-gap 180:1500 --inject-gap 240:1200:600`.
El catch-up que queda con huecos es el exceso sobre el tope (hueco de 1500 ms).
Con recuperación al 3 % el empuje toca el tope 1.03 y el lazo de error se
queda sin margen (más catch-up); 2 % alarga la p95 sin bajar el corte.

- App real, SD, 5 min: red peor que en pruebas anteriores (`net max_gap_ms`
  p50 312, p95 913, máx 1558).
  - 1.19 % de corte y 0 ms descartados.
  - 11 silencios: 640 ms absorbidos por completo; 1003 y 933 ms topados a 800
    ms (el exceso pasó por catch-up).
  - A/V p50/p95 9/19 ms; `age_ms` p50 463, p95 1050. `elastic_ms` > 0 en 28 de
    59 ventanas.
  - Cada atraso volvió a 0 en ~30 s a rate ~1.028, sin cortes nuevos (salvo un
    segundo hueco a los 260 s).
  - No es comparable 1:1 con las pruebas anteriores, porque la red no es la
    misma; la comparación limpia es la del simulador.
- Matiz: si el exceso sobre el tope activa el catch-up, WSOLA sigue activo
  durante toda la recuperación (1.03 con tono preservado) y `catchup_pct` marca
  ~100 aunque el rate sea ~1.03. Sin el exceso, la recuperación va por
  micro-resampling (2.5 % de tono, ~0.4 semitonos).
- Lo que no resuelve: el silencio del hueco en sí (`hueco - cola`). Solo un
  buffer mayor lo reduce, y la latencia elástica lo da temporalmente tras cada
  hueco (huecos en racha cortan menos). Coste: más latencia durante ~30 s tras
  cada hueco grande.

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
