# CamDirect Local

Local desktop client for EseeCloud/JUAN cameras with a compatible HTTP API.
The app connects straight to the camera: no cloud, no host and no server.

## Status

Stable release `v0.1.2`: Linux AppImage with LGPL FFmpeg and an Arch package
([Releases](https://github.com/jorgetamayo21/camdirect-local/releases)). Audio
with a smoothed playout clock, elastic latency for network gaps, WSOLA
catch-up, an adaptive buffer and audio/network event logging. The app is
Rust + egui + FFmpeg, with PTZ by mouse and keyboard arrows. The Python/JS
prototypes remain as a reference.

v1 goal (Linux):

- Show H.264 video with AAC audio.
- Move the camera with PTZ.
- Save and use presets.
- Settings window.
- Self-contained app, no external `ffplay`.

## Layout

```text
crates/cam-core/       protocol, network, demux, PTS, PTZ
crates/camdesktop/     desktop app
docs/                  plan, protocol, audio, releases, security
packaging/             LGPL FFmpeg, AppImage, Arch
prototypes/python/     reference Python/JS scripts
assets/                icons and images
scripts/               development helpers
```

## Configuration

`~/.config/wifi_cam.env` (mode 600, outside the repo):

```bash
CAM_USER=admin
CAM_PASS=<device_password>
CAM_IP=<local IP of your camera>
```

Without `CAM_IP` the default is `192.0.2.10`, a documentation IP that does not
answer. How to get the `device_password`: runbook in `AGENTS.md`.

## Prototypes

They require `~/.config/wifi_cam.env` (see above).

```bash
./prototypes/python/watch.sh
./prototypes/python/watch.sh --stream 11
./prototypes/python/ptz.sh up
./prototypes/python/snapshot.sh
```

The HLS viewer with a host remains an optional prototype:

```bash
./prototypes/python/live.sh
```

It is not needed for the final app.

`prototypes/python/capture-playback.sh` saves microSD recordings played back in
the manufacturer's web portal. You sign in yourself, by hand, and it only
captures what your browser already receives. Use it only with your own account
and your own recordings, and review the portal's terms of service.

## Linux installation

Stable releases: [GitHub Releases](https://github.com/jorgetamayo21/camdirect-local/releases).

Arch Linux:

```bash
cd packaging/arch
makepkg -si
```

Every release also ships a self-contained AppImage. Publishing process in
`docs/RELEASING.md`.

## Development

```bash
cargo check
./scripts/check.sh
```

Audio status and experiments: `docs/AUDIO.md`. Plan and roadmap:
`docs/PLAN.md`. Releases: `docs/RELEASING.md`.

All project text (code, identifiers, comments, UI, logs, docs and commit
messages) is written in English.

## Security

- Do not version credentials, captures, HAR, PCAP or video.
- The camera password lives outside the repo, in `~/.config/wifi_cam.env` (600).
- App config: `~/.config/camdirect-local/config.toml` (600).

See `SECURITY.md`.

## License

MIT for the CamDirect Local code.

Third parties:

- FFmpeg: LGPL, dynamically linked in the distribution.
- hls.js: Apache-2.0, prototypes only.
