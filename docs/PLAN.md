# CamDirect Local — Implementation plan

## Settled decisions

- Name: **CamDirect Local**.
- Package/binary: `camdirect-local`.
- Config: `~/.config/camdirect-local/config.toml` (mode 600).
- v1 platform: **Linux**.
- Self-contained app: no `ffplay`, no Python, no browser, no host and no
  server.
- Direct connection to the camera over HTTP Basic.
- Settings window included.
- PTZ with presets included.
- LGPL FFmpeg embedded in the app.

## v1 goal

A desktop app that:

- Connects straight to the camera.
- Shows H.264 video with AAC audio.
- Moves the camera with PTZ.
- Saves, uses and deletes presets.
- Needs no external services or helper processes.

## Reusable current state

Python prototypes that serve as a reference:

- `prototypes/python/tools/live_demux.py`: SDP/RTP parser, H.264/AAC split, PTS.
- `prototypes/python/tools/ts_mux.py`: MPEG-TS muxer with PTS.
- `prototypes/python/tools/direct_player.py`: direct playback without a host.
- `prototypes/python/ptz.sh`: PTZ endpoints already verified.
- `AGENTS.md`: protocol, stream format, RTP clock in microseconds.

The Rust port reuses the logic, not the Python code.

## Architecture

```text
HTTP camera
  -> cam-core (Rust)
     -> HTTP Basic
     -> SDP/RTP parser
     -> H.264 access units
     -> AAC/ADTS
     -> PTS (1 MHz)
     -> PTZ / snapshot
     -> reconnection
  -> camdesktop
     -> FFmpeg decoder
     -> video: RGBA -> egui texture
     -> audio: swresample -> cpal
     -> UI, settings and presets
```

### Crates

- `crates/cam-core`: protocol and network. No UI or decoders.
- `crates/camdesktop`: `egui` app, FFmpeg, `cpal`, threads, configuration.

The core stays reusable for Android/Android TV in a later phase.

## Stack

- Stable Rust.
- `eframe`/`egui` for the UI.
- `ffmpeg-next` 9.x against LGPL FFmpeg.
- `cpal` for audio output.
- `ureq` for HTTP Basic.
- `crossbeam-channel` for threads.
- `serde` + `toml` for configuration.
- `anyhow` / `thiserror`.
- `log` + `env_logger`.

## v1 features

### Main window

- 16:9 video.
- Fullscreen.
- Status: connecting / live / reconnecting / error.
- Mute.
- Main/Substream selector.

### Settings window

- IP and port.
- User and password.
- Default stream.
- Audio device.
- Default PTZ speed.
- Save configuration.
- Validate the connection with `/custom/OEM` or `/snapshot`.
- First run: open settings if there is no configuration.

### PTZ

- Arrows: short pulse with auto-stop.
- Press and hold: continuous movement and `stop` on release.
- Stop and continuous pan.
- Speed slider 1–63.
- Presets:
  - Number, label and status.
  - Save, go and delete.
  - Presets 1–8; Home is not exposed.
  - Labels stored in the local configuration.

### Audio and video

- H.264 decoding with FFmpeg.
- Own ADTS parser and extradata for AAC.
- Resampling with `swresample` to the device format.
- Output with `cpal`.
- Audio master clock; video by PTS.
- Late frames dropped.
- Reconnection with backoff.

## Proposed configuration

```toml
[camera]
host = "192.0.2.10"
port = 80
username = "admin"
password = "<device_password>"
stream = 12

[audio]
enabled = true
device = "default"

[ptz]
speed = 20

[[ptz.presets]]
number = 1
label = "Entrance"
```

The password is stored in the file with mode 600. It is never logged.

## Linux packaging

- Release binary.
- Minimal LGPL FFmpeg:
  - H.264 and AAC decoders.
  - H.264 parser.
  - `libswscale`.
  - `libswresample`.
  - No encoders, no network, no avformat.
- Libraries in `lib/` next to the binary.
- `rpath=$ORIGIN/lib`.
- Deliverables: AppImage and `.tar.gz`.
- Include the FFmpeg license and our own license.
- Target size: **15–25 MB**.

## Estimated size

| Deliverable | Minimal FFmpeg | Full FFmpeg |
|---|---|---|
| Linux AppImage | 15–25 MB | 30–45 MB |
| Linux binary + libs | 12–20 MB | 25–40 MB |
| Windows ZIP | 12–20 MB | 25–40 MB |

Typical Linux breakdown:

- Rust + egui binary: 6–10 MB.
- Minimal FFmpeg: 5–8 MB.
- Runtime/libs: 2–3 MB.
- AppImage compression: 15–25 MB total.

## Phases

### Phase 0 — Spike (done)

- Rust workspace created.
- `cam-core`: connection, SDP/RTP, H.264/AAC extraction, PTS.
- Probe in `crates/camdesktop/examples/probe.rs`.
- Verified: 640x360, AAC 8 kHz mono, monotonic PTS.
- `ffmpeg-next` 9.1.0 works with FFmpeg 9.

Results in `docs/SPIKE.md`.

### Phase 1 — Decoding and audio (done)

- Video decoder to RGBA.
- ADTS parser and AAC decoder.
- Resampling and `cpal` output.
- Minimal `egui` window.
- 5-minute sync test.
- CPU and memory measured in debug.

Results in `docs/PHASE1.md`.

### Phase 2 — UI and PTZ (done)

- `egui` window with video.
- Settings window and persistence.
- PTZ with watchdog and presets.
- Main/Substream selector.
- Reconnection with stream generations.

Results in `docs/PHASE2.md`.

### Phase 3 — Packaging (done)

- Minimal LGPL FFmpeg build.
- AppImage with binary, libs, icon and desktop file.
- Test in a clean environment without FFmpeg or `ffplay`.

Results in `docs/PHASE3.md`.

### Phase 4 — Validation (in progress, release v0.1.0)

- Media watchdog and HD→SD fallback.
- Clean pipeline shutdown.
- Audio with `LiveTimeline`, pitch-preserving WSOLA catch-up,
  micro-resampling, adaptive 300→550 ms buffer and video by PTS with a live
  fallback.
- Stable Arch packaging and `v0.1.0` release published; stable SemVer policy
  in `docs/RELEASING.md`.
- Pending: network/underrun diagnostics (see `docs/AUDIO.md`), 30 continuous
  minutes, camera power off/on, PTZ/presets. `0.1.1` unpublished.

### Phase 5 — Windows (future)

- Same `cam-core`; desktop shell and MSVC/FFmpeg DLL packaging.
- Signed installer or ZIP; build and test on Windows 11.
- Same stable `vX.Y.Z` tag as Linux.

### Phase 6 — Android (future)

- Reuse `cam-core`; Android/JNI shell and AAudio audio, permissions, foreground
  service and touch UI.
- Signed APK/AAB under the same `vX.Y.Z` tag when available.

## Out of scope for v1

- Android and Android TV (future plan, not v1).
- Samsung Tizen.
- Recordings.
- Cloud.
- Local host or server.
- `ffplay` or any external player.

## Risks

- `ffmpeg-next` compatibility with FFmpeg 9.
- Building the AAC/ADTS extradata.
- Audio/video sync and ALSA latency.
- FFmpeg size and license.
- Building and testing on Windows.

## v1 acceptance criteria

- Opens on Linux without `ffplay` installed.
- Connects straight to the camera.
- Stable video and audio.
- PTZ and presets work.
- Opens no ports and uses no external network.
- Closes cleanly and leaves no processes behind.
