# Prototipos

Scripts de referencia. No son la app final.

Requieren `~/.config/wifi_cam.env` con `CAM_USER` y `CAM_PASS` (600).

Desde la raíz del repo:

```bash
./prototypes/python/watch.sh
./prototypes/python/watch.sh --stream 11
./prototypes/python/watch.sh --test --seconds 8
./prototypes/python/play.sh 12
./prototypes/python/snapshot.sh
./prototypes/python/ptz.sh up
./prototypes/python/ptz.sh move left 20 2
./prototypes/python/live.sh
./prototypes/python/capture-playback.sh
```

- `watch.sh`: reproducción directa sin host, vía `ffplay`.
- `live.sh`: visor HLS con host; experimental, no usado por la app.
- `capture-playback.sh`: captura de grabaciones del portal.
- `tools/`: parser, muxer TS, demuxer, captura WS.

No commitear salidas: MP4, H264, frames, snapshots, HAR, PCAP.
