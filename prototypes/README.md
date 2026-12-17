# Prototypes

Reference scripts. They are not the final app.

They require `~/.config/wifi_cam.env` with `CAM_USER` and `CAM_PASS` (600).

From the repo root:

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

- `watch.sh`: direct playback without a host, through `ffplay`.
- `live.sh`: HLS viewer with a host; experimental, not used by the app.
- `capture-playback.sh`: captures recordings from the portal.
- `tools/`: parser, TS muxer, demuxer, WS capture.

Do not commit outputs: MP4, H264, frames, snapshots, HAR, PCAP.
