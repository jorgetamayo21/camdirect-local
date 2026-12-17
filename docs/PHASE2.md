# Phase 2 — Settings, PTZ, presets, HD/SD and reconnection

Date: 2026-12-13

## Implemented

- Settings window:
  - IP, port, user and password.
  - Substream/Main stream.
  - Audio on/off and output device.
  - Default PTZ speed.
  - Adding, editing and deleting presets.
- Persistence in `~/.config/camdirect-local/config.toml` (600).
- Initial migration from `~/.config/wifi_cam.env` when there is no config yet.
- PTZ:
  - Arrows with continuous movement and stop on release.
  - Keyboard arrows (↑↓←→) with the same hold/release behavior.
  - Watchdog: automatic stop if there is no refresh within 2 s.
  - Stop and continuous pan.
  - Speed 1–63.
- Presets:
  - Go, save and delete.
  - Presets 1–8; the camera's Home is not exposed.
- Quick Substream/Main selector in the top bar.
- Automatic reconnection:
  - 2 s backoff.
  - Stream generation to reset the decoder, resampler, audio clock and video
    queue.

## Configuration

```toml
[camera]
host = "192.0.2.10"
port = 80
username = "admin"
password = "<device_password>"
stream = 12

[audio]
enabled = true
# device = "Exact device name"; omit it to use the default

[ptz]
speed = 20

[[ptz.presets]]
number = 1
label = "Entrance"
```

Do not version the real configuration.

## Verified

- `cargo test --workspace --all-targets`: 14 tests.
- Rust `PtzClient` against the camera: `stop` answered OK.
- Release app: video + audio + settings + PTZ visible.
- TOML serialization and file saving tested.
- Substream by default; Main available through the selector.

## UI fix

- PTZ panel in a vertical layout with scrolling.
- 3x3 cross: up, left, stop, right, down.
- Stop in the center with a tooltip; it does not cut the video.
- Continuous pan, speed and presets below.
- Keyboard: arrows to move; release to stop.

## Limitations

- Reconnection was not tested by physically cutting the camera.
- HD was not tested in the app; the SDP confirms 1280x720 on `/livestream/11`.
- If the network drops while the camera is moving, the stop may fail; the
  watchdog retries the stop when the worker recovers.
- No FFmpeg packaging yet.

## Next

Phase 3: minimal LGPL FFmpeg, AppImage, test in a clean environment.
