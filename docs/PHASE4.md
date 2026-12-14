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
- Audio:
  - Buffer reducido a 0.5 s.
  - Si el reloj de audio no avanza por 1 s, el vídeo usa el último frame en vez de congelarse.
- Logs nuevos:
  - `stream: sin datos, reconectando`
  - `stream: Principal inestable, cambiando a Substream`

## Verificado

- 2 min 21 s en HD: vídeo y audio continuos, sin fallback.
- Cierre con `TERM`: sin procesos ni sockets al finalizar.
- AppImage reconstruida y probada.

## Evidencia previa

En la prueba anterior, a las 21:30:30 el contador de la conexión cayó de 11 MB a 133 bytes. La conexión nueva recibió solo la cabecera y no media. Eso explica el congelamiento.

## Pendiente

- Prueba de 30 minutos HD/SD con interrupciones controladas.
- Reducir latencia PTZ y mostrar feedback de comandos.
- Mejorar la red: host por Ethernet, ubicación/canal de cámara.
- Persistir o no el fallback según preferencia del usuario.
