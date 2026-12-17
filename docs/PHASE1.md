# Phase 1 — Video, audio and a minimal window

Date: 2026-12-13

## Goal

Watch the camera with synchronized audio, without settings or PTZ.

## Implemented

- `crates/camdesktop/src/pipeline.rs`:
  - Network thread connected straight to the camera.
  - H.264 decode thread.
  - AAC decode + resample thread.
  - Bounded channels between stages.
- `crates/camdesktop/src/audio.rs`:
  - `cpal` output F32/I16/U16.
  - 1-second ring buffer.
  - Audio clock based on played samples.
- `crates/camdesktop/src/app.rs`:
  - `egui` window.
  - RGBA video texture.
  - Frame selection by audio clock.
  - Status and audio info.
- `crates/camdesktop/src/main.rs`: app startup.

## Test

Command:

```bash
cargo run -p camdesktop
```

Continuous debug run of 5 min 26 s:

```text
video frames=4547
audio chunks=2514
audio clock=321002094 us
RSS=~278 MB
CPU debug=~89%
```

Continuous release run of 5 min 38 s:

```text
video frames=4707
audio chunks=2637
audio clock=336596562 us
RSS=~224 MB
CPU release=~18.4%
```

- No errors, no disconnections.
- Audio active in PipeWire: `float32le 2ch 44100Hz`.
- `CamDirect Local` window visible.
- Rendered video not black.
- SD stream by default: 640x360.
- No host, no files, no `ffplay`.

## Release build

- Release binary: 31 MB.
- Binary after `strip`: 23 MB.
- FFmpeg still from the system; LGPL packaging pending.

## Current limitations

- No automatic reconnection.
- No settings or PTZ.
- No presets.
- No HD/SD selector.

## Next

Phase 2: settings, PTZ, presets, HD/SD selector and reconnection.
