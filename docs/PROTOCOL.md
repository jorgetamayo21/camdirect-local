# Local protocol

Sanitized documentation. Use placeholders; do not store device data.

## Authentication

HTTP Basic:

```text
admin:<device_password>
```

The `device_password` may be a 32-character hash. It lives outside the repo.

## Stream

```text
GET http://<CAM_IP>/livestream/11   # HD
GET http://<CAM_IP>/livestream/12   # SD
GET http://<CAM_IP>/snapshot        # JPEG
```

Stream response: an SDP-like text header, terminated by `\r\n\r\n`:

```text
Session: N
Cseq: 1
m=video 96 H264/90000/640/360
m=audio 104 AAC/8000/2
Transport: RTP/AVP/TCP;unicast;hisiinterleaved=0-1;ssrc=...
```

Then, frames with an 8-byte header:

| Offset | Size | Content |
|---|---|---|
| 0 | 1 | `0x24` |
| 1 | 1 | channel |
| 2 | 2 | reserved |
| 4 | 4 | RTP length, big-endian |
| 8 | N | RTP packet |

Observed payload types:

- PT 96: H.264 video, complete access unit.
- PT 104: AAC/ADTS audio, 8 kHz.
- PT 103: control/metadata.

The RTP timestamp in this family is in **microseconds (1 MHz)**, not in the SDP
clocks. Use 1 MHz to mux and synchronize.

## PTZ

```text
GET /cgi-bin/hi3510/ptzctrl.cgi?-step=N&-act=up|down|left|right|stop&-speed=1..63
GET /cgi-bin/hi3510/preset.cgi?-act=goto|set&-number=0..255[&-status=1|0]
```

- `step=1`: pulse with auto-stop.
- `step=0`: continuous; requires `stop`.
- Home: preset 0. The app does not expose it; it uses presets 1–8.
- `-act=auto`: horizontal cruise.
- Lens/auxiliary actions: `zoomin`, `zoomout`, `focusin`, `focusout`,
  `iris_o`, `iris_c`, `aux1`, `aux2`; they depend on the hardware.

Expected response: `[Success] ptz ok`.

## NetSDK

Local JSON API with HTTP Basic:

```text
GET /NetSDK/System/deviceInfo
GET /NetSDK/System/capabilities
GET /NetSDK/Video/encode/channel/101
GET /NetSDK/SDCard/status
GET /custom/OEM
```

Do not dump sensitive fields (`deviceID`, `eseeID`, MAC, `nonce`, passwords).
