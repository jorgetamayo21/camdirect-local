# CamDirect Local — Plan de implementación

## Decisiones cerradas

- Nombre: **CamDirect Local**.
- Paquete/binario: `camdirect-local`.
- Config: `~/.config/camdirect-local/config.toml` (modo 600).
- Plataforma v1: **Linux**.
- App autocontenida: sin `ffplay`, sin Python, sin navegador, sin host y sin servidor.
- Conexión directa a la cámara por HTTP Basic.
- Ventana de ajustes incluida.
- PTZ con presets incluidos.
- FFmpeg LGPL embebido en la app.

## Objetivo v1

App de escritorio que:

- Conecta directo a la cámara.
- Ve vídeo H.264 con audio AAC.
- Mueve la cámara por PTZ.
- Guarda, usa y borra presets.
- No requiere servicios externos ni procesos auxiliares.

## Estado actual reutilizable

Prototipos Python que sirven como referencia:

- `prototypes/python/tools/live_demux.py`: parser SDP/RTP, separación H.264/AAC, PTS.
- `prototypes/python/tools/ts_mux.py`: muxer MPEG-TS con PTS.
- `prototypes/python/tools/direct_player.py`: reproducción directa sin host.
- `prototypes/python/ptz.sh`: endpoints PTZ ya verificados.
- `AGENTS.md`: protocolo, formato del stream, reloj RTP en microsegundos.

El port a Rust reutiliza la lógica, no el código Python.

## Arquitectura

```text
Cámara HTTP
  -> cam-core (Rust)
     -> HTTP Basic
     -> parser SDP/RTP
     -> H.264 access units
     -> AAC/ADTS
     -> PTS (1 MHz)
     -> PTZ / snapshot
     -> reconexión
  -> camdesktop
     -> decoder FFmpeg
     -> vídeo: RGBA -> textura egui
     -> audio: swresample -> cpal
     -> UI, ajustes y presets
```

### Crates

- `crates/cam-core`: protocolo y red. Sin UI ni decoders.
- `crates/camdesktop`: app `egui`, FFmpeg, `cpal`, hilos, configuración.

El núcleo queda reusable para Android/Android TV en una fase posterior.

## Stack

- Rust estable.
- `eframe`/`egui` para UI.
- `ffmpeg-next` 9.x contra FFmpeg LGPL.
- `cpal` para salida de audio.
- `ureq` para HTTP Basic.
- `crossbeam-channel` para hilos.
- `serde` + `toml` para configuración.
- `anyhow` / `thiserror`.
- `log` + `env_logger`.

## Funciones v1

### Ventana principal

- Vídeo 16:9.
- Pantalla completa.
- Estado: conectando / en vivo / reconectando / error.
- Mute.
- Selector Principal/Substream.

### Ventana de ajustes

- IP y puerto.
- Usuario y contraseña.
- Stream por defecto.
- Dispositivo de audio.
- Velocidad PTZ por defecto.
- Guardar configuración.
- Validar conexión con `/custom/OEM` o `/snapshot`.
- Primera ejecución: abrir ajustes si no hay configuración.

### PTZ

- Flechas: pulso corto con auto-stop.
- Mantener presionado: movimiento continuo y `stop` al soltar.
- Stop y Giro continuo.
- Slider de velocidad 1–63.
- Presets:
  - Número, etiqueta y estado.
  - Guardar, ir y borrar.
  - Presets 1–8; Home no se expone.
  - Etiquetas guardadas en la configuración local.

### Audio y vídeo

- Decode H.264 con FFmpeg.
- Parser ADTS propio y extradata para AAC.
- Resample con `swresample` al formato del dispositivo.
- Salida con `cpal`.
- Reloj maestro de audio; vídeo por PTS.
- Descarte de frames atrasados.
- Reconexión con backoff.

## Configuración propuesta

```toml
[camera]
host = "192.0.2.10"
port = 80
username = "admin"
password = "<device_password>"
stream = 12

[audio]
enabled = true
device = "default"

[ptz]
speed = 20

[[ptz.presets]]
number = 1
label = "Entrada"
```

La contraseña se guarda en el archivo con modo 600. No se registra en logs.

## Empaquetado Linux

- Binario release.
- FFmpeg LGPL mínimo:
  - Decoders H.264 y AAC.
  - Parser H.264.
  - `libswscale`.
  - `libswresample`.
  - Sin encoders, sin red, sin avformat.
- Librerías en `lib/` junto al binario.
- `rpath=$ORIGIN/lib`.
- Entregas: AppImage y `.tar.gz`.
- Incluir licencia de FFmpeg y la licencia propia.
- Peso objetivo: **15–25 MB**.

## Peso estimado

| Entrega | FFmpeg mínimo | FFmpeg completo |
|---|---|---|
| Linux AppImage | 15–25 MB | 30–45 MB |
| Linux binario + libs | 12–20 MB | 25–40 MB |
| Windows ZIP | 12–20 MB | 25–40 MB |

Desglose Linux típico:

- Binario Rust + egui: 6–10 MB.
- FFmpeg mínimo: 5–8 MB.
- Runtime/libs: 2–3 MB.
- Compresión AppImage: total 15–25 MB.

## Fases

### Fase 0 — Spike (completada)

- Workspace Rust creado.
- `cam-core`: conexión, SDP/RTP, extracción H.264/AAC, PTS.
- Probe en `crates/camdesktop/examples/probe.rs`.
- Verificado: 640x360, AAC 8 kHz mono, PTS monotónicos.
- `ffmpeg-next` 9.1.0 funciona con FFmpeg 9.

Resultados en `docs/SPIKE.md`.

### Fase 1 — Decode y audio (completada)

- Decoder de vídeo a RGBA.
- Parser ADTS y decoder AAC.
- Resample y salida `cpal`.
- Ventana mínima `egui`.
- Prueba de sincronía de 5 minutos.
- CPU y memoria medidos en debug.

Resultados en `docs/PHASE1.md`.

### Fase 2 — UI y PTZ (completada)

- Ventana `egui` con vídeo.
- Ventana de ajustes y persistencia.
- PTZ con watchdog y presets.
- Selector Principal/Substream.
- Reconexión con generación de stream.

Resultados en `docs/PHASE2.md`.

### Fase 3 — Empaquetado (completada)

- Build LGPL mínima de FFmpeg.
- AppImage con binario, libs, icono y desktop.
- Prueba en entorno limpio sin FFmpeg ni `ffplay`.

Resultados en `docs/PHASE3.md`.

### Fase 4 — Validación (en curso, release v0.1.0)

- Watchdog de media y fallback HD→SD.
- Cierre limpio de pipeline.
- Audio con `LiveTimeline`, catch-up WSOLA que preserva tono, micro-resampling,
  buffer adaptativo 300→550 ms y vídeo por PTS con fallback en vivo.
- Empaquetado Arch estable y release `v0.1.0` publicado; política estable SemVer
  en `docs/RELEASING.md`.
- Pendiente: diagnóstico de red/underrun (ver `docs/AUDIO.md`), 30 minutos
  continuos, apagar/encender cámara, PTZ/presets. `0.1.1` sin publicar.

### Fase 5 — Windows (futura)

- Mismo núcleo `cam-core`; shell escritorio y empaquetado MSVC/FFmpeg DLL.
- Instalador o ZIP firmado; build y prueba en Windows 11.
- Mismo tag estable `vX.Y.Z` que Linux.

### Fase 6 — Android (futura)

- Reutilizar `cam-core`; shell Android/JNI y audio AAudio, permisos, foreground
  service y UI táctil.
- APK/AAB firmado bajo el mismo tag `vX.Y.Z` cuando esté disponible.

## Fuera de alcance v1

- Android y Android TV (plan futuro, no v1).
- Samsung Tizen.
- Grabaciones.
- Nube.
- Host o servidor local.
- `ffplay` o cualquier reproductor externo.

## Riesgos

- Compatibilidad de `ffmpeg-next` con FFmpeg 9.
- Construcción del extradata AAC/ADTS.
- Sincronía audio/vídeo y latencia de ALSA.
- Peso y licencia de FFmpeg.
- Build y pruebas en Windows.

## Criterio de aceptación v1

- Abre en Linux sin `ffplay` instalado.
- Conecta directo a la cámara.
- Vídeo y audio estables.
- PTZ y presets funcionan.
- No abre puertos ni usa red externa.
- Cierra limpio y no deja procesos.
