# AGENTS.md — Cámara WiFi EseeCloud en Linux

## Objetivo

Acceder a la cámara de vigilancia **directamente desde Linux en la red local**, sin depender de
la app Android **EseeCloud** ni de su nube P2P para ver el vídeo. El portal del fabricante se usa
como máximo una vez para obtener la `device_password`; después todo el vídeo sale por HTTP local.

Por orden:

1. Encontrar los servicios que expone la cámara (HTTP, RTSP, ONVIF, puertos propietarios).
2. Ver el vídeo en vivo con herramientas nativas (`ffplay`, `vlc`, `ffmpeg`).
3. Opcional: integrarla en un NVR local (go2rtc, Frigate) para grabar y ver desde el navegador.
4. Opcional: aislarla de internet (bloquear su salida a la nube) cuando ya funcione en local.

## Datos del dispositivo

| Campo                | Valor                                      |
|----------------------|--------------------------------------------|
| App del fabricante   | EseeCloud (JUAN / Esee)                    |
| Modelo               | GAD1012WT2 (etiqueta); `BY-C2L-Y-A` (API)  |
| ID del dispositivo   | <DEVICE_ID> (ID P2P/nube)                   |
| Versión de firmware  | 5.2.2.1 (app); `5.2.2.577015` (API)        |
| Dirección IP         | 192.0.2.10                             |
| Dirección MAC        | <MAC>                          |
| Red WiFi             | <SSID> (2.4 GHz)                          |
| Puerto local         | 80/tcp (`nginx`)                           |
| Usuario HTTP         | `admin`                                    |
| Password HTTP        | `device_password` (hash) en el env local   |
| Stream principal     | `/livestream/11` (HD)                      |
| Substream            | `/livestream/12` (SD)                      |
| Snapshot             | `/snapshot` (JPEG 640x360)                 |

La contraseña **no** va en este archivo. Se guarda en `~/.config/wifi_cam.env` (modo 600), fuera
del repo, con `CAM_USER` y `CAM_PASS`.

## Entorno del host

- SO: Arch Linux (Hyprland / Wayland).
- El host está en la misma subred: `192.0.2.25/24` en `wlan0`.
- Herramientas instaladas: `ffmpeg`, `ffprobe`, `vlc`, `curl`, `python3`, `docker`.
- **No instaladas** (instalar con `pacman` solo si hace falta y con permiso del usuario):
  `nmap`, `mpv`.

## Protocolo observado en este modelo

- Escaneo TCP completo: **solo el puerto 80 abierto**. No hay RTSP (`554`), ONVIF ni puertos
  propietarios accesibles. Tampoco responde a WS-Discovery, SSDP ni mDNS.
- El puerto 80 es `nginx`; `/` y las rutas comunes dan 404. No hay UI web, pero sí APIs JSON
  (`/NetSDK/...`) y el protocolo `/bubble/...` (ver "APIs locales adicionales").
- Rutas reales:
  - `/livestream/11`: stream principal, H.264 1280x720 25 fps.
  - `/livestream/12`: substream, H.264 640x360 25 fps.
  - `/snapshot`: JPEG 640x360.
- Autenticación: **HTTP Basic** `admin:<device_password>`. Alternativa: pasar
  `?auth=<base64(admin:device_password)>` en la URL.
- El 401 de estas rutas **no** trae cabecera `WWW-Authenticate`; es normal en este firmware.
- La `device_password` del portal puede ser un **hash de 32 caracteres**; se usa tal cual, no es la
  contraseña de la cuenta EseeCloud.
- El QR de la etiqueta es un código de alta (`<auth_code>_<device_id>`); **no** es la password HTTP.
- `ffprobe` avisa de SPS/PPS fuera de rango, pero `ffmpeg`/`ffplay` decodifican correctamente
  (ver "Formato del stream" para el motivo).
- go2rtc (>= v1.9.10) tiene source para este protocolo:
  `eseecloud://admin:<DEVICE_PASSWORD>@<CAM_IP>:80/livestream/12`.

### Formato del stream `/livestream/NN`

No es H.264 en bruto: es RTP intercalado estilo HiSilicon ("hisiinterleaved") dentro de una
respuesta HTTP. Analizado en `/livestream/12`; se asume el mismo formato en `/livestream/11`.

1. Petición `GET /livestream/NN` con HTTP Basic. Respuesta `200 OK`, `Server: nginx`,
   `Content-Type: application/octet-stream`, `Connection: close`, sin `Content-Length`
   (stream continuo).
2. El cuerpo empieza con una cabecera de texto tipo SDP, líneas terminadas en `\r\n` y cerrada
   con una línea vacía (`\r\n\r\n`):

   ```text
   Session: 8
   Cseq: 1
   m=video 96 H264/90000/640/360
   m=audio 104 AAC/8000/2
   Transport: RTP/AVP/TCP;unicast;hisiinterleaved=0-1;ssrc=00000008
   ```

   `Session` y `ssrc` cambian en cada conexión.
3. Tras la cabecera, una secuencia de tramas con cabecera de 8 bytes:

   | Offset | Tamaño | Contenido                                   |
   |--------|--------|---------------------------------------------|
   | 0      | 1      | `0x24` (`$`), marca de inicio               |
   | 1      | 1      | canal (observado siempre `0`)               |
   | 2      | 2      | reservado (observado `00 00`)               |
   | 4      | 4      | longitud del paquete RTP, big-endian        |
   | 8      | N      | paquete RTP (cabecera estándar de 12 bytes) |

   Difiere del intercalado RTSP estándar (RFC 2326), que usa `$` + canal + longitud de 2 bytes.
4. Payload types RTP observados:
   - **PT 96: vídeo H.264.** Un access unit completo por paquete, sin fragmentar en FU-A
     (keyframe de unos 23 KB en SD). Reloj de 90 kHz.
   - **PT 104: audio AAC**, 8 kHz, payload con cabecera ADTS (`ff f1`). **La cámara envía audio.**
   - **PT 103:** un paquete al inicio (80 bytes de trama), probablemente control o metadatos.
     Contenido sin descifrar.

El campo **timestamp** de la cabecera RTP no usa el reloj del SDP: en este modelo vídeo y audio
marcan **microsegundos (1 MHz)**. Verificado: deltas de ~71 ms entre frames de vídeo y ~120 ms entre
frames de audio. Muxear con 90 kHz / 8 kHz desincroniza el audio y ffmpeg termina descartándolo.

Consecuencias:

- `ffmpeg`/`ffplay` abren el stream como H.264 Annex B y buscan start codes entre bytes que no
  son vídeo (cabecera de texto, cabeceras de trama y RTP, audio). De ahí los avisos de SPS/PPS,
  "slice type too large" y "no frame". El vídeo se decodifica porque los frames llevan start codes,
  pero **el audio se pierde** y la lectura es frágil ante cortes.
- Para un consumo robusto (audio, reconexión), usar un cliente que entienda este formato: go2rtc
  (`eseecloud://`) o un demuxer propio que lea la cabecera, recorra las tramas de 8 bytes y separe
  PT 96 (H.264) y PT 104 (AAC/ADTS).

### APIs locales adicionales

Todo sondeado solo con `GET` de lectura. No se ha enviado ningún `PUT`/`POST` (cambiaría la
configuración: requiere confirmación explícita del usuario).

**NetSDK** (`/NetSDK/...`): API JSON (`text/json`) con HTTP Basic `admin:<device_password>`.
`/NetSDK/` como raíz da 404; solo responden rutas concretas.

| Ruta                               | Sin auth | Con auth | Contenido                                       |
|------------------------------------|----------|----------|-------------------------------------------------|
| `/NetSDK/System/deviceInfo`        | 401      | 200      | nombre, modelo, serial, firmware, MAC, eseeID   |
| `/NetSDK/System/capabilities`      | 401      | 200      | funciones soportadas (ver abajo)                |
| `/NetSDK/System/time/localTime`    | 401      | 200      | hora local ISO 8601 (zona horaria local)             |
| `/NetSDK/Video/input/channel/1`    | 401      | 200      | ajustes de imagen                               |
| `/NetSDK/Video/encode/channel/101` | 401      | 200      | ajustes del encoder HD (102 = SD, sin probar)   |
| `/NetSDK/Network/Interface/1`      | 401      | 200      | IP/DHCP, UPnP, PPPoE, DDNS, modo WiFi           |
| `/NetSDK/SDCard/status`            | **200**  | 200      | `"work"` = SD presente y operativa              |

- `Network/Interface/1` incluye campos `pppoePassword` y `ddnsPassword`: no volcar su contenido;
  mostrar solo nombres de campo.
- `capabilities` y `deviceInfo` incluyen MAC, `deviceID`, `eseeID` y un `nonce`: filtrar esos
  campos al mostrarlos.
- `SDCard/status` responde **sin autenticación** (solo revela el estado de la SD).
- Dan 404: `/NetSDK/Image/channel/1`, `/NetSDK/Network/interfaces`, `/NetSDK/Storage`,
  `/NetSDK/Storage/SDCard`, `/NetSDK/Storage/disk`, `/NetSDK/SDCard`, `/NetSDK/SDCard/info`,
  `/NetSDK/SDCard/list`, `/NetSDK/System/SDCard`, `/NetSDK/System/storage`,
  `/NetSDK/System/deviceInfo/sdcard`, `/NetSDK/TFCard`, `/NetSDK/Record`,
  `/NetSDK/Record/schedule`, `/NetSDK/Record/search`, `/NetSDK/Video/record`, `/NetSDK/Playback`,
  `/NetSDK/Alarm`.

Funciones declaradas en `capabilities` (no probadas):

- `sdCard: true`; audio `AAC` en el canal 101; encoders 101 (1280x720) y 102 (640x360).
- **PTZ**: `ptz`, `ptz_h`, `ptz_v` (giro horizontal/vertical), `spCruiseMode` (patrulla),
  `spGuardPos` (posición de guardia), `spMotionTrack` (seguimiento de movimiento).
- Alarma: `spAlarmSound` (sirena), `spAlarmWhiteLight` (luz blanca), control manual de sonido y luz,
  horario de alarma; `irControl` y `lightControl`.
- No soporta: audio bidireccional (`spTwowayTalk`), detección de personas o caras, PIR, zoom digital,
  ONVIF/GB28181.
- Alta por QR y BLE/WiFi; `spNewResolveP2P: true` (usa el P2P de la nube).

**Bubble** (`/bubble/live?ch=0&stream=N`, `N` = 0 HD, 1 SD): protocolo de streaming de JUAN.

- Responde `200` con `Content-Type: video/bubble` **incluso sin auth**, pero solo envía una cabecera
  XML con la lista de streams (`720p.264` 1280x720 y `360p.264` 640x360), un byte `00` y relleno
  `#` hasta 1024 bytes. Después espera: el login va en banda por la misma conexión TCP.
- Sin login no envía vídeo (verificado: 1024 bytes en 4 s). go2rtc tiene source `bubble://`.
- `/bubble/` como raíz da 404.

**Grabaciones de la SD:** no se ha encontrado ninguna ruta para listarlas o reproducirlas, ni en
NetSDK ni en bubble. La vía verificada es la captura del playback del portal (ver "Grabaciones en
la SD"). Siguiente paso propuesto: capturar con PCAPdroid la app EseeCloud mientras reproduce la SD
en la LAN, para ver si usa NetSDK, bubble o P2P (posiblemente UDP, que no se ha escaneado).

Otros modelos EseeCloud pueden exponer RTSP/ONVIF. En este no: no perder tiempo con RTSP antes de
comprobar los puertos.

## Obtener los datos desde v.dvr163.com (runbook general)

**Entrada:** usuario y contraseña de la cuenta EseeCloud (los mismos de la app).
**Salida:** `CAM_USER=admin`, `CAM_PASS=<device_password>` y la IP local de la cámara.

1. Abrir `https://v.dvr163.com/` en el navegador.
   - Si no aparecen los equipos, probar `https://v.dvr163.com/?type=hiseeu`.
   - Alternativa: `https://www.e-seenet.net/` (misma cuenta; elegir login por usuario/password,
     no por Cloud ID).
2. Abrir DevTools (F12) → **Network** → activar **Preserve log**.
3. Iniciar sesión con la cuenta EseeCloud.
4. Buscar la petición de lista de dispositivos:
   - `openapi.dvr163.com/device/device?method=list_v3`, o
   - otra respuesta JSON con `device`, `list`, `info`, `eseeid`, etc.
5. En la respuesta, identificar la cámara por `eseeid`/`device_id`/serial/nombre. Copiar el campo
   **`device_password`**.
   - Puede ser un hash de 32 caracteres; se usa tal cual como password de HTTP Basic.
   - No copiar `token`, cookies, la contraseña de la cuenta ni datos de otros dispositivos.
   - Si no aparece, revisar el detalle del dispositivo, `device/info`, `device/config` o endpoints
     equivalentes del portal.
6. Obtener la IP local de la cámara:
   - el propio JSON del portal puede traer `ip`/`lan_ip`; si no,
   - router/DHCP o la app, identificando la MAC;
   - o `ip neigh`/`arp` después de localizarla. No escanear toda la red sin permiso.
7. Probar sin escribir la clave en el historial de shell:

   ```bash
   set -a; . ~/.config/wifi_cam.env; set +a
   curl -u "$CAM_USER:$CAM_PASS" -o /dev/null -w '%{http_code}\n' \
     "http://<CAM_IP>/livestream/12"
   ```

   `200` = credencial válida. `/livestream/11` es HD y `/livestream/12` es SD; `/snapshot` da JPEG.
8. Guardar la credencial en local:

   ```bash
   umask 077
   read -rsp "device_password: " CAM_PASS; echo
   printf 'CAM_USER=admin\nCAM_PASS=%s\nCAM_IP=<CAM_IP>\n' "$CAM_PASS" > ~/.config/wifi_cam.env
   unset CAM_PASS
   chmod 600 ~/.config/wifi_cam.env
   ```

9. Borrar el HAR/PCAP utilizado para extraerla y no versionar el env.

Notas:

- El visor web puede funcionar por nube/P2P: es normal que el HAR **no** tenga peticiones a la IP
  local. Lo que se necesita es la `device_password` del JSON del dispositivo, no el tráfico de vídeo.
- Si el portal no muestra la password, alternativa local: PCAPdroid en el móvil, abrir el vivo en
  EseeCloud y capturar; buscar `Authorization: Basic` hacia la IP de la cámara o `device_password`.
  Procesar el PCAP en local y no subirlo a ningún servicio.
- Si la cuenta no entra en `v.dvr163.com`, usar el portal que acepte la cuenta EseeCloud
  (`e-seenet.net` u otro). El procedimiento es el mismo: DevTools → JSON del dispositivo →
  `device_password`.

## Uso local

```bash
./prototypes/python/watch.sh       # reproductor directo, sin host ni servidor
./prototypes/python/watch.sh --stream 11
./prototypes/python/watch.sh --test --seconds 8              # diagnóstico: solo demux/decode
./prototypes/python/live.sh        # opcional: HLS con audio + web en http://<IP>:8090/
./prototypes/python/live.sh --stream 11 --port 8090
./prototypes/python/play.sh        # HD (/livestream/11)
./prototypes/python/play.sh 12     # SD (/livestream/12)
./prototypes/python/snapshot.sh    # guarda snapshot-YYYYmmdd-HHMMSS.jpg
./prototypes/python/snapshot.sh foto.jpg
./prototypes/python/ptz.sh up      # pulso corto; también down/left/right
./prototypes/python/ptz.sh move left 20 2                    # 2 s a la izquierda y stop
./prototypes/python/ptz.sh home | stop | goto 1 | set 1 | clear 1
./prototypes/python/capture-playback.sh [--seconds N] [salida.mp4]   # ver "Grabaciones en la SD"
```

`watch.sh` es la app mínima: se conecta directo a la cámara, separa H.264 y AAC, muxea MPEG-TS y lo
reproduce con `ffplay`. No abre puertos, no sirve web, no escribe archivos. Requiere `python3` y
`ffplay`.

`live.sh` es opcional y sí levanta un host local para HLS/web. No es necesario para `watch.sh`.

`play.sh` y `snapshot.sh` requieren `~/.config/wifi_cam.env` con `CAM_USER` y `CAM_PASS` (modo 600);
leen el archivo en tiempo de ejecución y no contienen la clave. `capture-playback.sh` usa el login
manual del portal, no el env.

### Desarrollo Rust

- `cargo run -p camdesktop`: app con vídeo, audio, ajustes, PTZ (mouse y flechas), presets,
  HD/SD y reconexión.
- `cargo run -p cam-core --example record_trace -- --stream 12 --seconds 300 --out traces/x.csv`:
  graba una traza de temporización (llegada + cabecera RTP; sin media).
- `cargo run --release -p camdesktop --example audio_sim -- traces/x.csv`: reproduce la traza
  contra el `AudioSink` real y compara variantes de reloj/PTS. Ver `docs/AUDIO.md`.
- `cargo run -p camdesktop --example probe`: spike Fase 0; conecta directo, demuxea y decodifica
  100 frames de vídeo y audio. Requiere FFmpeg 9 dev y `~/.config/wifi_cam.env`.
- Resultados en `docs/SPIKE.md`, `docs/PHASE1.md`, `docs/PHASE2.md`, `docs/PHASE3.md` y
  `docs/PHASE4.md`;
  tests con `./scripts/check.sh`.
- Empaquetado Linux: `packaging/ffmpeg/build-lgpl.sh` + `packaging/linux/build-appimage.sh`.
  AppImage + `.sha256` en `packaging/linux/dist/`.
- Empaquetado Arch: `packaging/arch/PKGBUILD` estable (`makepkg -si`). Usa `ffmpeg` y
  `alsa-lib` del sistema, instala `/usr/bin/camdirect-local` + `.desktop` + icono.
- Releases: política estable SemVer con tags `vX.Y.Z` (sin paquete rolling `-git`).
  Flujo en `docs/RELEASING.md`; automatizado por `scripts/release.sh` (requiere tag
  en `HEAD`, árbol limpio, `gh` autenticado). El último release publicado es `v0.1.2`.
- El repo GitHub es público; los assets de los releases se descargan sin auth.
  No versionar datos reales del equipo: van en `AGENTS.local.md` (excluido por
  `.git/info/exclude`).
- AppImage directa puede requerir `fuse2`; en Arch usar
  `APPIMAGE_EXTRACT_AND_RUN=1` o extraer con `--appimage-extract`.
- `ureq` está sin TLS (`default-features=false, features=["gzip"]`): la app solo
  usa HTTP local. No reactivar TLS sin motivo (evita `rustls/ring`).
- La app final vive en `crates/camdesktop`; el protocolo en `crates/cam-core`.
- Memoria de audio/ensayos: `docs/AUDIO.md`; estado de fase: `docs/PHASE4.md`.

### Audio y diagnóstico

- Arquitectura: `PlayoutClock` (cam-core) suaviza `pts - llegada` del vídeo
  (máx. en ventana de 10 s, slew 50 ms/s, 3 s de warmup sin límite hacia adelante)
  y publica la `LiveTimeline`; audio objetivo
  `live_pts - target_ms - elastic_ms`; `target_ms` adaptativo 300→550 ms según underruns y
  baja lento tras 120 s estables.
- Catch-up con WSOLA que preserva tono (`stretch.rs`) hasta 1.25×; micro-resampling
  ±3 %; piso dinámico 65 % del target; cooldown 15 callbacks tras underrun.
- Latencia elástica (`GapPolicy`): el silencio por falta de audio se suma como
  atraso (tope 800 ms) y se devuelve al 2.5 %; el vídeo lo sigue.
- Descarte solo por PTS vencido >650 ms con fade; primeros 5 s se cuentan como
  `startup_dropped_ms`.
- Logs cada 5 s:
  - `net: audio_packets=… max_gap_ms=…`
  - `audio: chunks=… queue_ms=… target_ms=… elastic_ms=… ema_ms=… err_ms=… underrun_delta_ms=… (empty=… wait=… wsola=…) dropped_delta_ms=… startup_dropped_ms=… dropped_total_ms=… rate=… catchup=… catchup_pct=… seeks=…`
  - `display: fps=… age_ms=… queue=… av_skew_ms=…`
  - `stream: desconexión (causa) tras N s…`, `stream: reconectado, N ms sin media`
  - `audio-event: t=… silencio|descarte|salto_pts|target|reset …`
- Medición cruda HD/SD: entrega en ráfagas; gaps p95 ~288–330 ms, máx 408–617 ms;
  en pruebas reales con app llegaron a `net max_gap_ms` 1.6 s. No confundir
  latencia/underun con fallo de decode.
- Para pruebas de audio: correr AppImage o binario con stdout a archivo y analizar
  deltas de `underrun_delta_ms`, `dropped_delta_ms`, `net max_gap_ms` y `age_ms`.
- Pendiente: instrumentar motivo de underrun y medir Ethernet/cerca AP; ver
  `docs/AUDIO.md`.

### Reproductor directo, sin host

- `prototypes/python/tools/direct_player.py` hace `GET /livestream/NN` con HTTP Basic y parsea la cabecera SDP y las
  tramas de 8 bytes.
- Separa PT 96 (H.264) y PT 104 (AAC/ADTS); `prototypes/python/tools/ts_mux.py` arma MPEG-TS con PTS.
- El TS se escribe por `stdin` a `ffplay`; no hay archivos temporales, HLS, ni servidor.
- Verificado 8 s con `--test` (decode completo) y 12 s con `ffplay` (vídeo + audio).
- El campo timestamp RTP de esta cámara está en **microsegundos (1 MHz)**; usar
  `--rtp-clock 1000000`.
- Limitación: es una app de escritorio (Linux/Windows). Android y TVs necesitan una app nativa que
  lleve el demuxer y el decodificador adentro; no se resuelve con este script.

### Ver en vivo por HLS (gateway mínimo)

- `prototypes/python/tools/live_demux.py` lee `/livestream/11|12`, separa PT 96 (H.264) y PT 104 (AAC/ADTS), y muxea
  un MPEG-TS propio con PTS. ffmpeg remuxea ese TS a HLS; la cámara no se modifica.
- `prototypes/python/tools/serve_live.py` arranca el demuxer y publica la página en `prototypes/python/web/`, HLS en `/hls/` y hls.js
  local en `/vendor/`. `./prototypes/python/live.sh` es el envoltorio.
- Verificado 45 s: H.264 640x360 + AAC 8 kHz mono, sin pérdida de audio; segmentos HLS alineados a
  keyframes (~10 s). El primer segmento tarda ~10 s en aparecer.
- Requiere `python3` y `ffmpeg`. Sin auth propia: usar solo en LAN.
- El campo timestamp RTP de esta cámara está en **microsegundos (1 MHz)** para vídeo y audio; no
  usar los relojes del SDP (90 kHz / 8 kHz) para muxear.

## Control PTZ local (verificado 2026-12-13)

La cámara expone los CGI Hi3510 locales por HTTP Basic `admin:<device_password>`:

| Acción | Request |
|--------|---------|
| Mover / detener | `/cgi-bin/hi3510/ptzctrl.cgi?-step=N&-act=up\|down\|left\|right\|stop&-speed=1..63` |
| Presets / home | `/cgi-bin/hi3510/preset.cgi?-act=goto\|set&-number=0..255[&-status=1\|0]` |
| Capacidades | `/custom/OEM` (GET, solo lectura) |

- `-step=1` es pulso corto con auto-stop; `-step=0` es continuo y **exige** mandar `stop`.
- `-speed` va de 1 a 63. `-act=auto` inicia crucero horizontal.
- Mismo `ptzctrl.cgi` acepta `zoomin`, `zoomout`, `focusin`, `focusout`, `iris_o`, `iris_c`, `aux1`,
  `aux2`; dependen del hardware y este modelo probablemente rechaza lentes.
- Home es el preset 0 (`preset.cgi?-act=goto&-number=0`); la app no lo expone y usa presets 1–8.
  No hay diagonales nativas: emular
  alternando pulsos de dos ejes.
- `/custom/OEM` reporta `ptzHorizontal=true`, `ptzVertical=false`, ángulos H=270/V=90. El
  `ptzVertical=false` es engañoso: `down` funciona igual.
- Probado con pulsos cortos `up`, `down`, `left`, `right`: respuesta `[Success] ptz ok`, HTTP 200.
- Implementación de referencia: `jingle-jew/esee-cloud-home-assistant` (`client.py`). El proyecto
  `Smeagolworms4/ha-eseecloud` usa kp2p, no aplica a este modelo con HTTP local.

`./prototypes/python/ptz.sh` envuelve estos endpoints con `~/.config/wifi_cam.env`, valida `success` y deja los
motores detenidos en `move`. La autorización de movimiento requiere confirmación del usuario.

## Integración opcional en go2rtc/Frigate

go2rtc >= v1.9.10 soporta el source `eseecloud://`:

```yaml
streams:
  cam: eseecloud://admin:<DEVICE_PASSWORD>@<CAM_IP>:80/livestream/12
```

Sustituir los placeholders y **no** versionar el YAML con la clave dentro. Frigate puede consumir
el RTSP que expone go2rtc.

## Grabaciones en la SD (guía completa)

### Estado actual

- La cámara graba en su microSD. El portal `v.dvr163.com` reproduce esas grabaciones por
  **KP2P WebSocket** (`wss://*.kp2p.dvr163.com`), no por HTTP/HLS/MP4.
- En la cuenta de este dispositivo `cloud_status=0`: no hay grabación en nube activa; lo que se ve
  en Playback sale de la SD.
- No se encontró API HTTP/NetSDK local para listar o reproducir la SD. No insistir con RTSP/ONVIF.
- Un HAR del portal **no** contiene los frames WebSocket: solo el handshake `101`. Para capturar el
  vídeo hay que escuchar los WS con un navegador controlado.

### Captura de grabaciones SD (verificada)

Uso previsto: acceder a **tus propias** grabaciones con **tu** cuenta, iniciando sesión a mano.
La herramienta solo escucha lo que el navegador ya recibe del portal. Revisar los términos de
servicio del portal antes de usarla.

Requisitos: `node`, `playwright-core`, Chromium de Playwright, `python3`, `ffmpeg`.

```bash
./prototypes/python/capture-playback.sh                 # interactivo: Enter para detener
./prototypes/python/capture-playback.sh --seconds 60    # captura 60 s y corta
./prototypes/python/capture-playback.sh ~/Videos/clip.mp4
```

- El script abre un Chromium con perfil temporal. **El usuario inicia sesión manualmente** en
  `v.dvr163.com` (no pasar la contraseña al agente ni a los scripts).
- Abrir **Playback**, elegir cámara/fecha y reproducir. Para un clip limpio, una reproducción
  continua; los saltos de posición generan discontinuidades en el MP4.
- El script captura los frames WS de `*.kp2p.dvr163.com` y los convierte a MP4.
- Salida por defecto: `~/Videos/cam-playback-YYYYmmdd-HHMMSS.mp4` (modo 600).
- Los crudos (frames WS, `.h264`, perfil de Chromium) se borran por defecto. `KEEP_RAW=1` los
  conserva en un directorio temporal para depurar.
- Diagnóstico: `node prototypes/python/tools/capture_ws.js --check` imprime Playwright/Chromium; si faltan, definir
  `PLAYWRIGHT_CORE` y `CHROME_PATH`. `WS_MAX_BYTES`/`WS_MAX_MS` limitan la captura.
- Limitaciones: captura en **tiempo real**; **solo vídeo** (el audio aún no se extrae); no baja el
  archivo original de la SD. Para un día completo, capturar por tramos.

#### Formato WS observado

- `ce fa ef fe` + longitud little-endian: anuncia el tamaño del siguiente frame de media.
- `ab bc cd de` + header: bloque de media; dentro hay marcadores `NARF`/`MARF` y `H264`.
- El Annex B válido empieza en el primer `00 00 01`/`00 00 00 01` posterior a `H264`
  (offset 136 en los frames observados).
- `prototypes/python/tools/ws_to_mp4.py` extrae desde ese start code, concatena los frames con `H264` y remuxa:

  ```bash
  ffmpeg -fflags +genpts -r 25 -i playback.h264 -c copy playback.mp4
  ```

- Verificado: 53 s, 1280x720, H.264 25 fps, 1333 frames; frame con timestamp
  `2026/12/13 00:01:41`.

### Checklist para un agente

1. Confirmar IP/MAC de la cámara (`ping`, `ip neigh`).
2. Usar la captura del playback: el usuario inicia sesión manualmente en el Chromium; no pedir ni
   guardar la contraseña de la cuenta.
3. En Playback, elegir fecha/hora y reproducir el tramo; para clips limpios, sin saltos.
4. Detener la captura, verificar el MP4 con `ffprobe` y guardarlo fuera del repo con 600.
5. Borrar frames WS, `.h264` y perfil de Chromium. No volcar payloads ni credenciales.
6. Si falla la extracción: revisar magic `ab bc cd de`, presencia de `H264`, offset del start code y
   tamaños; no imprimir vídeo.

### Seguridad y limpieza

- El perfil de Chromium contiene cookies; los frames WS y `.h264` contienen vídeo privado; el MP4
  también. El script usa un directorio temporal 700 y borra crudos por defecto.
- No guardar credenciales de la cuenta EseeCloud en scripts ni en este archivo. El login es manual.
- `~/.config/wifi_cam.env` solo contiene la `device_password` para el stream HTTP local, no la
  cuenta del portal.

## Diagnóstico general

1. Conectividad: `ping -c3 <CAM_IP>` y comprobar la MAC con `ip neigh`.
2. Puertos: escanear **solo** la IP de la cámara. En este modelo, solo `80/tcp`.
3. HTTP: probar `/`, `/livestream/11`, `/livestream/12`, `/snapshot`. Un `401` sin
   `WWW-Authenticate` indica que existe la ruta y falta auth.
4. Auth: HTTP Basic `admin:<device_password>`; si falla, revisar la password del portal o capturar
   la app. No hacer fuerza bruta.
5. Vídeo: validar con `ffprobe`/`ffmpeg` y, si hay warnings de SPS/PPS, comprobar que se extrae un
   frame válido antes de descartar.
6. Documentar en "Hallazgos" y limpiar los archivos sensibles.

## Reglas para el agente

- **Alcance**: actuar solo sobre la IP de la cámara del usuario. No escanear el resto de la red ni
  otros hosts sin pedir permiso.
- **Credenciales**: nunca escribirlas en este archivo ni en scripts versionados. Usar
  `~/.config/wifi_cam.env` (modo 600) o variables de entorno.
- **No exponer secretos**: no volcar HAR/PCAP/JSON con credenciales en la conversación. Parsear en
  local y mostrar solo estados, longitudes o nombres de campo.
- **No modificar la cámara** (firmware, reset, cambios de configuración) sin confirmación explícita
  del usuario.
- No enviar el ID del dispositivo, la MAC ni las credenciales a servicios externos.
- Los scripts de prototipo van en `prototypes/python/`; la app final en `crates/`. Que sean pequeños
  y legibles, preferiblemente Bash o Python con la biblioteca estándar.
- Estructura del repo: `crates/` (Rust), `docs/` (plan/protocolo/audio/releases),
  `packaging/` (FFmpeg, AppImage, Arch), `prototypes/` (referencia Python/JS),
  `assets/`, `scripts/`.
- Commits (si se versiona): Conventional Commits en inglés, sin trailers de atribución a IA.

## Datos sensibles y limpieza

- `~/.config/wifi_cam.env` (modo 600) es el único sitio donde vive la `device_password`. Está fuera
  del repo.
- `browser_capture/*.har`, PCAPs de PCAPdroid y cualquier captura de la app contienen la clave y
  tokens de sesión/cookies: extraer lo necesario y **borrarlos**.
- Snapshots y grabaciones contienen imágenes privadas: guardarlos fuera del repo o borrarlos.
- Antes de versionar: `git status` y una auditoría local que lea `CAM_PASS` y busque la cadena exacta
  sin imprimirla. No usar `grep` mostrando el contenido del HAR.
- Si se sospecha exposición: cambiar la `device_password` desde el portal/app, actualizar el env y
  volver a probar.

## Hallazgos

### 2026-12-12

- Host accesible: `ping` OK (latencia alta, ~290 ms media). MAC en ARP coincide con la esperada.
- Escaneo TCP completo (1-65535): **solo el puerto 80 abierto**.
- `554` (RTSP), `8000`, `8080`, `34567`, etc. cerrados. `ffprobe` a RTSP: conexión rechazada.
- Sin respuesta a WS-Discovery (UDP 3702), SSDP (UDP 1900) ni mDNS (UDP 5353).
- Puerto 80: `nginx`. `/` y rutas comunes devuelven 404. Sin UI web encontrada (prueba de ~950 rutas).
- Endpoints reales encontrados: `/snapshot`, `/snapshot.jpg` y `/snapshot/` devuelven **401**
  (sin cabecera `WWW-Authenticate`).
- Endpoints de vídeo encontrados: `/livestream/11` (HD) y `/livestream/12` (SD). También **401**.
  El ecosistema EseeCloud/JUAN usa HTTP Basic (`admin:<password>`) o `?auth=<base64>`; go2rtc
  tiene source `eseecloud://user:pass@IP:80/livestream/12` desde v1.9.10.
- Probados `admin:` y defaults cortos (`admin`, `12345`, `123456`, `888888`, `000000`, ID, etc.):
  todos 401. La cámara tiene una contraseña local propia que no está en la app a la vista.
- Etiqueta física: modelo `GAD1012WT2`, lote `<LOT>`. El QR de alta no es la password.
- Se inició sesión en `v.dvr163.com` con la cuenta EseeCloud y se capturó el HAR del login/listado.
  El visor web funcionó por nube: el HAR **no** contenía peticiones a la IP local. La
  `device_password` estaba en el JSON del dispositivo (campo `device_password`, 32 caracteres).
- Esa `device_password` funciona como HTTP Basic `admin:<hash>` contra `/livestream/11|12` y
  `/snapshot`. Guardada en `~/.config/wifi_cam.env` (modo 600), fuera del repo.
- Verificado: `/livestream/11` = H.264 1280x720 25 fps (HD); `/livestream/12` = H.264 640x360 25 fps
  (SD); `/snapshot` = JPEG 640x360. `ffprobe` avisa de SPS/PPS fuera de rango, pero ffmpeg decodifica
  y extrae frames válidos.
- El HAR de `browser_capture/` contenía la clave y tokens de sesión; se extrajo lo necesario y se
  eliminó después de documentar. No dejarlo en el directorio.

### 2026-12-13

- Analizados localmente unos segundos de `/livestream/12` (cabeceras HTTP y primeros bytes, sin
  imprimir credenciales; la captura temporal se borró después).
- El stream es una cabecera de texto tipo SDP seguida de tramas RTP intercaladas
  (`$` + canal + 2 bytes reservados + longitud de 4 bytes BE). Detalle en "Formato del stream".
- En una muestra de 64 tramas: 40 de vídeo H.264 (PT 96), 23 de audio AAC/ADTS 8 kHz (PT 104) y
  1 de control (PT 103). Confirmado que la cámara envía audio, que `ffplay` descarta.
- Explicados los avisos de SPS/PPS de `ffprobe`: abre el stream como H.264 en bruto, sin entender
  la cabecera ni el empaquetado RTP.
- Sondeadas con `GET` de lectura unas 30 rutas `/NetSDK/...` y `/bubble/...`, sin y con auth
  (la clave se pasó a `curl` por stdin con `-K -`, no en argv). Detalle en "APIs locales adicionales".
- NetSDK existe: 6 rutas JSON con HTTP Basic y `/NetSDK/SDCard/status` sin auth (`"work"`).
  `capabilities` declara SD, PTZ, seguimiento de movimiento, sirena y luz blanca.
- Bubble existe: cabecera XML sin auth, pero sin vídeo hasta hacer el login en banda.
- No hay ruta encontrada para las grabaciones de la SD.
- Incidencia: se mostró en la conversación la respuesta completa de `capabilities` (MAC, `deviceID`,
  `eseeID`, `nonce`). No son credenciales, pero desde entonces se filtran esos campos. Las
  respuestas temporales se borraron del scratchpad.
- HAR adicional del portal con playback: la lista de dispositivos trae `device_password` (32) y
  `verify` (88), `cap: cloudrecord` y `capabilities` numéricas. El playback usa
  `wss://*.kp2p.dvr163.com` y MQTT; no hay URL HTTP/HLS/MP4 ni frames WebSocket en el HAR. Se borró
  el HAR tras el análisis.
- Capturado el playback del portal con Chromium/Playwright: frames WS de `*.kp2p.dvr163.com`.
  Reconstruido un MP4 de 53 s (1280x720 H.264 25 fps) a partir de 1333 frames con marcador `H264`;
  incluye el tramo reproducido y un salto de posición. El frame mostró timestamp
  `2026/12/13 00:01:41`. Los crudos y el perfil temporal se borraron; el MP4 quedó en
  `~/Videos/cam-playback-2026-12-13.mp4` (600).
- Herramientas añadidas: `capture-playback.sh`, `prototypes/python/tools/capture_ws.js`, `prototypes/python/tools/ws_to_mp4.py`.
- PTZ local verificado con `/custom/OEM` (solo lectura) y pulsos cortos `up`/`down`/`left`/`right`
  (HTTP 200, `[Success] ptz ok`). Añadido `ptz.sh`. Ver "Control PTZ local".
- Añadido visor en vivo mínimo: `prototypes/python/tools/live_demux.py` (H.264 + AAC -> MPEG-TS con PTS),
  `prototypes/python/tools/serve_live.py` (HLS + web) y `live.sh`. Verificado 45 s sin pérdida de audio.
- Corregido el reloj del mux: los timestamps RTP de esta cámara están en microsegundos (1 MHz),
  no en 90 kHz / 8 kHz. Con el reloj del SDP el audio se desincroniza y ffmpeg lo descarta.
- El primer segmento HLS tarda ~10 s por el intervalo de keyframes. El visor no tiene auth propia:
  solo LAN.
- Añadido reproductor directo sin host: `prototypes/python/tools/direct_player.py` + `watch.sh`. Conecta a
  `/livestream/12`, muxea H.264+AAC a MPEG-TS y lo pasa por stdin a `ffplay`. Verificado 8 s con
  `--test` y 12 s con `ffplay`. Sin puertos, sin web, sin archivos.

### 2026-12-14

- Audio:
  - Se reemplazó el resync de 500 ms por PTS + `LiveTimeline` + WSOLA que preserva
    tono (`ebb85d9`, `2a0ed70`). Sincronía A/V estable (~11–13 ms mediana).
  - Buffer adaptativo 300→550 ms, piso 65 % y cooldown (`704ef8a`, `18abaa1`).
  - Pruebas de 5 min: `v0.1.0` underrun ~5.2 %; `0.1.1-dev` fijo 300 ms 5.26 %,
    adaptativo 4.76 %, pero target llegó a 550 ms y `age_ms` ~490 ms.
  - Evidencia de red: gaps de entrega audio hasta 1.6 s (`net max_gap_ms`), con
    underruns alineados a los peores gaps. Detalle en `docs/AUDIO.md`.
- Empaquetado/release:
  - Arch usa `ffmpeg`/`alsa-lib` del sistema; `ureq` sin TLS para HTTP local.
  - `v0.1.0` publicado (tag anotado, release GitHub con AppImage, `.sha256` y
    tarball `camdirect-local-0.1.0.tar.gz`; checksum de PKGBUILD fijado en
    `783fdac`).
  - Política stable-only SemVer; sin paquete `-git` oficial. Flujo en
    `docs/RELEASING.md` y `scripts/release.sh`.
  - Incidencia: repo GitHub privado; URL de release sin auth devuelve 404. Para
    empaquetar localmente usar `gh release download` del tarball o hacer público
    el repo/asset.
  - AppImage directa puede requerir `fuse2`; workaround `APPIMAGE_EXTRACT_AND_RUN=1`.
  - Paquete Arch instalado con `pacman -U`/`makepkg`; desinstalar con
    `sudo pacman -Rns camdirect-local`.
- Simulador de audio con trazas reales (`record_trace` + `audio_sim`):
  - Confirmado que el reanclaje de `LiveTimeline` por paquete de vídeo causa la
    mayoría de los cortes (silencio por espera `wait`, no cola vacía). Con reloj
    suavizado: cortes ~27–32/min → ~2/min y menos latencia. Tabla en `docs/AUDIO.md`.
  - Las trazas muestran vídeo a 14 fps (Δpts 71 ms) en SD y HD, no 25 fps.
  - Ping a la cámara: media 110 ms, máx 214 ms (WiFi con mucho jitter).

### 2026-12-15

- Implementado `PlayoutClock` (reloj suavizado) en la app. Prueba real SD 90 s: tras ~20 s
  de convergencia, 70 s seguidos sin cortes, `rate≈1.000`, sin catch-up, A/V 9–18 ms.
  Pendiente: transitorio de arranque y huecos reales de red. Detalle en `docs/AUDIO.md`.
- Prueba de 5 min: 2.69 % de corte, el 75 % por una reconexión silenciosa. Añadido registro
  de la causa (`stream: desconexión (…)`, `stream: reconectado, N ms sin media`), descarte de
  RTP inválido sin cortar la conexión y reintento inmediato. Segunda prueba de 5 min: 0.81 %,
  sin reconexiones; queda la política de huecos de red.
- Registro `audio-event:` (silencios con motivo, descartes, saltos de PTS, target, reset).
  Arranque corregido: `PlayoutClock` con 3 s de warmup (la ráfaga inicial de la cámara
  dejaba ~1 s de latencia 20 s). Quitado el `sink.reset()` duplicado de la UI. Prueba de
  5 min: 0.22 % de corte; arranques de 60 s con `age_ms` 122–260 ms desde el inicio.
- Latencia elástica para huecos (`GapPolicy`): el silencio de un hueco queda como atraso
  y se devuelve al 2.5 %, sin descartes ni catch-up a 1.25×. Simulador con 4 huecos:
  descarte 1411 → 0 ms, corte 1.28 → 1.12 %. App real 5 min con red mala (huecos hasta
  1.6 s): 1.19 % de corte, 0 descartes, A/V 9/19 ms, `age_ms` p95 1050 durante la
  recuperación.
