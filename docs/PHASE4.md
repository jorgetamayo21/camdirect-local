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
- Vídeo con prioridad de latencia:
  - La UI muestra siempre el frame más nuevo; la cola no acumula atraso.
- Audio:
  - Buffer de 0.5 s.
  - Si el audio va más de 500 ms atrasado, se descarta el buffer y se resincroniza al PTS actual.
  - Puede haber microcortes de audio para mantener la imagen en vivo.
- Logs nuevos:
  - `stream: sin datos, reconectando`
  - `stream: Principal inestable, cambiando a Substream`

## Verificado

- HD con vídeo en vivo: `age_ms=18–77`, `queue=0`.
- Audio: resync cada ~5 s con lag de 500–650 ms.
- 2 min 21 s en HD: sin cortes de stream ni fallback.
- Cierre con `TERM`: sin procesos ni sockets al finalizar.
- AppImage reconstruida y probada.

## Evidencia previa

En la prueba anterior, a las 21:30:30 el contador de la conexión cayó de 11 MB a 133 bytes. La conexión nueva recibió solo la cabecera y no media. Eso explica el congelamiento.

## Pendiente

- Prueba de 30 minutos HD/SD con interrupciones controladas.
- Reducir latencia PTZ y mostrar feedback de comandos.
- Evaluar umbral de resync de audio (500 ms actual) para reducir microcortes.
- Mejorar la red: host por Ethernet, ubicación/canal de cámara.
- Persistir o no el fallback según preferencia del usuario.
