# Research

## Repos reviewed

- `jingle-jew/esee-cloud-home-assistant`: local integration for Home Assistant.
  Uses Bubble/go2rtc, NetSDK snapshots and the local CGI for PTZ. Requires HA
  and a host. Served as the reference for the PTZ endpoints.
- `Smeagolworms4/ha-eseecloud`: integration for battery cameras over kp2p/cloud.
  Does not apply to this model with local HTTP.
- `dooxlait/hiseeu-kp2p`: local kp2p for NVRs with a WebSocket on port 10000.
  Does not apply: this camera only exposes HTTP 80.
- `natureglass/haven-tizen-ha`: Samsung Tizen client for HA cameras over HLS.
  Requires HA and a host.
- `go2rtc` with the `eseecloud://` source: reads the stream, but only supports
  G711 audio. This camera sends AAC.
- `Frigate`/`Jellyfin`: NVR and media clients; they do not integrate this
  camera directly.

## Decision

The Home Assistant route was dropped because it requires a host. The app is
direct:

- Rust for protocol, network and UI.
- Embedded FFmpeg for decoding.
- cpal for audio.
- No browser, no server, no `ffplay`.

## Audio and stream delivery

- The camera delivers AAC audio in bursts and with variable jitter (gaps p95
  ~288–330 ms and max 408–617 ms in raw HD/SD captures; tests with the app
  showed `net max_gap_ms` up to 1.6 s).
- The audio/video RTP timestamp is in microseconds, but mapping PTS to wall
  clock is not advisable: at startup the camera sends bursts with early PTS.
  `LiveTimeline` from the last video packet is used.
- Alternatives evaluated:
  - destructive 500 ms resync: dropped because of cyclic dropouts;
  - large FIFO buffer / trim by length: dropped because it discards valid audio;
  - WSOLA with micro-resampling and an adaptive buffer: chosen; it preserves
    pitch and keeps sync, although continuity depends on network jitter.
- Experiments, metrics and bugs in detail: `docs/AUDIO.md`.
