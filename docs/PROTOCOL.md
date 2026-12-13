# Protocolo local

Documentación saneada. Usar placeholders; no guardar datos del dispositivo.

## Autenticación

HTTP Basic:

```text
admin:<device_password>
```

La `device_password` puede ser un hash de 32 caracteres. Vivir fuera del repo.

## Stream

```text
GET http://<CAM_IP>/livestream/11   # HD
GET http://<CAM_IP>/livestream/12   # SD
GET http://<CAM_IP>/snapshot        # JPEG
```

Respuesta de stream: cabecera de texto tipo SDP, terminada en `\r\n\r\n`:

```text
Session: N
Cseq: 1
m=video 96 H264/90000/640/360
m=audio 104 AAC/8000/2
Transport: RTP/AVP/TCP;unicast;hisiinterleaved=0-1;ssrc=...
```

Luego, tramas con cabecera de 8 bytes:

| Offset | Tamaño | Contenido |
|---|---|---|
| 0 | 1 | `0x24` |
| 1 | 1 | canal |
| 2 | 2 | reservado |
| 4 | 4 | longitud RTP big-endian |
| 8 | N | paquete RTP |

Payload types observados:

- PT 96: vídeo H.264, access unit completo.
- PT 104: audio AAC/ADTS 8 kHz.
- PT 103: control/metadatos.

El timestamp RTP de esta familia está en **microsegundos (1 MHz)**, no en los
relojes del SDP. Usar 1 MHz para muxear y sincronizar.

## PTZ

```text
GET /cgi-bin/hi3510/ptzctrl.cgi?-step=N&-act=up|down|left|right|stop&-speed=1..63
GET /cgi-bin/hi3510/preset.cgi?-act=goto|set&-number=0..255[&-status=1|0]
```

- `step=1`: pulso con auto-stop.
- `step=0`: continuo; requiere `stop`.
- Home: preset 0. La app no lo expone; usa presets 1–8.
- `-act=auto`: crucero horizontal.
- Acciones de lente/auxiliares: `zoomin`, `zoomout`, `focusin`, `focusout`,
  `iris_o`, `iris_c`, `aux1`, `aux2`; dependen del hardware.

Respuesta esperada: `[Success] ptz ok`.

## NetSDK

API JSON local con HTTP Basic:

```text
GET /NetSDK/System/deviceInfo
GET /NetSDK/System/capabilities
GET /NetSDK/Video/encode/channel/101
GET /NetSDK/SDCard/status
GET /custom/OEM
```

No volcar campos sensibles (`deviceID`, `eseeID`, MAC, `nonce`, passwords).
