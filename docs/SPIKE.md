# Phase 0 spike

Date: 2026-12-13

## Goal

Validate the protocol, FFmpeg decoding and sync before building the UI.

## Implemented

- `cam-core`: config, HTTP Basic, SDP, RTP, H.264 Annex B, ADTS, PTS clock.
- `camdesktop/examples/probe.rs`: direct connection and decoding.
- 10 unit tests in `cam-core`.

## Command

```bash
cargo run -p camdesktop --example probe
```

Requires `~/.config/wifi_cam.env` with `CAM_USER` and `CAM_PASS`.

## Result

```text
connected: video_pt=96 audio_pt=Some(104)
video: 640x360 frames=179 pts=Some(132129)..Some(12846129)
audio: 8000 Hz channels=1 frames=100 pts=Some(152129)..Some(12812129)
```

- FFmpeg 9 + `ffmpeg-next` 9.1.0 work.
- H.264 with in-band SPS/PPS decodes without intervention.
- AAC ADTS 8 kHz mono decodes.
- PTS are monotonic and in microseconds.
- Initial A/V difference: ~20 ms.
- No files written, no host, camera untouched.

## Findings

- The RTP timestamp is in microseconds (1 MHz), not 90 kHz / 8 kHz.
- Every video RTP packet is a complete access unit.
- The ADTS audio carries an `AudioSpecificConfig` derivable from the header.
- The first PTS does not start at zero; the app should normalize it.

## Pending

- Resampling and `cpal` output.
- Video to an `egui` texture.
- PTZ and presets.
- Settings window.
- LGPL packaging.
