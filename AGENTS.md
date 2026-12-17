# AGENTS.md — EseeCloud WiFi camera on Linux

## Language

**Everything in this project is written in English**, from now on and without
exception: code identifiers (functions, methods, types, variables, files),
comments, doc comments, UI text, log and error messages, CLI help, scripts,
documentation (`docs/`, READMEs, this file, `AGENTS.local.md`, `.tickets/`),
commit messages, PR descriptions and release notes. Conversation with the user
may be in Spanish, but anything written into the repo goes in English. If you
find leftover Spanish text, translate it as part of your change.

## Goal

Access the surveillance camera **directly from Linux on the local network**,
without depending on the **EseeCloud** Android app or its P2P cloud to watch
the video. The manufacturer's portal is used at most once to obtain the
`device_password`; after that all video comes over local HTTP.

In order:

1. Find the services the camera exposes (HTTP, RTSP, ONVIF, proprietary ports).
2. Watch live video with native tools (`ffplay`, `vlc`, `ffmpeg`).
3. Optional: integrate it into a local NVR (go2rtc, Frigate) to record and
   watch from the browser.
4. Optional: isolate it from the internet (block its cloud traffic) once it
   works locally.

## Device data

| Field                | Value                                      |
|----------------------|--------------------------------------------|
| Manufacturer app     | EseeCloud (JUAN / Esee)                    |
| Model                | GAD1012WT2 (label); `BY-C2L-Y-A` (API)     |
| Device ID            | <DEVICE_ID> (P2P/cloud ID)                 |
| Firmware version     | 5.2.2.1 (app); `5.2.2.577015` (API)        |
| IP address           | 192.0.2.10                                 |
| MAC address          | <MAC>                                      |
| WiFi network         | <SSID> (2.4 GHz)                           |
| Local port           | 80/tcp (`nginx`)                           |
| HTTP user            | `admin`                                    |
| HTTP password        | `device_password` (hash) in the local env  |
| Main stream          | `/livestream/11` (HD)                      |
| Substream            | `/livestream/12` (SD)                      |
| Snapshot             | `/snapshot` (JPEG 640x360)                 |

The password does **not** go in this file. It is stored in
`~/.config/wifi_cam.env` (mode 600), outside the repo, with `CAM_USER` and
`CAM_PASS`.

## Host environment

- OS: Arch Linux (Hyprland / Wayland).
- The host is on the same subnet: `192.0.2.25/24` on `wlan0`.
- Installed tools: `ffmpeg`, `ffprobe`, `vlc`, `curl`, `python3`, `docker`.
- **Not installed** (install with `pacman` only if needed and with the user's
  permission): `nmap`, `mpv`.

## Protocol observed on this model

- Full TCP scan: **only port 80 open**. No RTSP (`554`), ONVIF or proprietary
  ports reachable. It does not answer WS-Discovery, SSDP or mDNS either.
- Port 80 is `nginx`; `/` and the common paths return 404. There is no web UI,
  but there are JSON APIs (`/NetSDK/...`) and the `/bubble/...` protocol (see
  "Additional local APIs").
- Real paths:
  - `/livestream/11`: main stream, H.264 1280x720 25 fps.
  - `/livestream/12`: substream, H.264 640x360 25 fps.
  - `/snapshot`: JPEG 640x360.
- Authentication: **HTTP Basic** `admin:<device_password>`. Alternative: pass
  `?auth=<base64(admin:device_password)>` in the URL.
- The 401 from these paths carries **no** `WWW-Authenticate` header; that is
  normal for this firmware.
- The portal's `device_password` may be a **32-character hash**; it is used as
  is, it is not the EseeCloud account password.
- The QR on the label is an enrollment code (`<auth_code>_<device_id>`); it is
  **not** the HTTP password.
- `ffprobe` warns about out-of-range SPS/PPS, but `ffmpeg`/`ffplay` decode
  correctly (see "Stream format" for why).
- go2rtc (>= v1.9.10) has a source for this protocol:
  `eseecloud://admin:<DEVICE_PASSWORD>@<CAM_IP>:80/livestream/12`.

### `/livestream/NN` stream format

It is not raw H.264: it is HiSilicon-style interleaved RTP ("hisiinterleaved")
inside an HTTP response. Analyzed on `/livestream/12`; the same format is
assumed on `/livestream/11`.

1. Request `GET /livestream/NN` with HTTP Basic. Response `200 OK`,
   `Server: nginx`, `Content-Type: application/octet-stream`,
   `Connection: close`, no `Content-Length` (continuous stream).
2. The body starts with an SDP-like text header, lines terminated by `\r\n`
   and closed by an empty line (`\r\n\r\n`):

   ```text
   Session: 8
   Cseq: 1
   m=video 96 H264/90000/640/360
   m=audio 104 AAC/8000/2
   Transport: RTP/AVP/TCP;unicast;hisiinterleaved=0-1;ssrc=00000008
   ```

   `Session` and `ssrc` change on every connection.
3. After the header, a sequence of frames with an 8-byte header:

   | Offset | Size | Content                                     |
   |--------|------|---------------------------------------------|
   | 0      | 1    | `0x24` (`$`), start marker                  |
   | 1      | 1    | channel (always `0` so far)                 |
   | 2      | 2    | reserved (seen as `00 00`)                  |
   | 4      | 4    | RTP packet length, big-endian               |
   | 8      | N    | RTP packet (standard 12-byte header)        |

   It differs from standard RTSP interleaving (RFC 2326), which uses `$` +
   channel + a 2-byte length.
4. Observed RTP payload types:
   - **PT 96: H.264 video.** One complete access unit per packet, no FU-A
     fragmentation (keyframe of about 23 KB in SD). 90 kHz clock.
   - **PT 104: AAC audio**, 8 kHz, payload with an ADTS header (`ff f1`).
     **The camera sends audio.**
   - **PT 103:** one packet at the start (80-byte frame), probably control or
     metadata. Content not decoded.

The RTP header **timestamp** field does not use the SDP clock: on this model
video and audio use **microseconds (1 MHz)**. Verified: deltas of ~71 ms
between video frames and ~120 ms between audio frames. Muxing with 90 kHz /
8 kHz desynchronizes the audio and ffmpeg ends up dropping it.

Consequences:

- `ffmpeg`/`ffplay` open the stream as H.264 Annex B and look for start codes
  among bytes that are not video (text header, frame and RTP headers, audio).
  Hence the SPS/PPS, "slice type too large" and "no frame" warnings. Video
  decodes because the frames carry start codes, but **audio is lost** and
  reading is fragile on interruptions.
- For robust consumption (audio, reconnection), use a client that understands
  this format: go2rtc (`eseecloud://`) or our own demuxer that reads the
  header, walks the 8-byte frames and splits PT 96 (H.264) and PT 104
  (AAC/ADTS).

### Additional local APIs

Everything probed with read-only `GET`s only. No `PUT`/`POST` has been sent
(it would change the configuration: requires explicit user confirmation).

**NetSDK** (`/NetSDK/...`): JSON API (`text/json`) with HTTP Basic
`admin:<device_password>`. `/NetSDK/` as a root returns 404; only specific
paths answer.

| Path                               | No auth | With auth | Content                                        |
|------------------------------------|---------|-----------|------------------------------------------------|
| `/NetSDK/System/deviceInfo`        | 401     | 200       | name, model, serial, firmware, MAC, eseeID     |
| `/NetSDK/System/capabilities`      | 401     | 200       | supported features (see below)                 |
| `/NetSDK/System/time/localTime`    | 401     | 200       | ISO 8601 local time (local time zone)          |
| `/NetSDK/Video/input/channel/1`    | 401     | 200       | image settings                                 |
| `/NetSDK/Video/encode/channel/101` | 401     | 200       | HD encoder settings (102 = SD, untested)       |
| `/NetSDK/Network/Interface/1`      | 401     | 200       | IP/DHCP, UPnP, PPPoE, DDNS, WiFi mode          |
| `/NetSDK/SDCard/status`            | **200** | 200       | `"work"` = SD card present and working         |

- `Network/Interface/1` includes `pppoePassword` and `ddnsPassword` fields: do
  not dump their content; show only field names.
- `capabilities` and `deviceInfo` include MAC, `deviceID`, `eseeID` and a
  `nonce`: filter those fields when showing them.
- `SDCard/status` answers **without authentication** (it only reveals the SD
  status).
- 404: `/NetSDK/Image/channel/1`, `/NetSDK/Network/interfaces`, `/NetSDK/Storage`,
  `/NetSDK/Storage/SDCard`, `/NetSDK/Storage/disk`, `/NetSDK/SDCard`,
  `/NetSDK/SDCard/info`, `/NetSDK/SDCard/list`, `/NetSDK/System/SDCard`,
  `/NetSDK/System/storage`, `/NetSDK/System/deviceInfo/sdcard`, `/NetSDK/TFCard`,
  `/NetSDK/Record`, `/NetSDK/Record/schedule`, `/NetSDK/Record/search`,
  `/NetSDK/Video/record`, `/NetSDK/Playback`, `/NetSDK/Alarm`.

Features declared in `capabilities` (untested):

- `sdCard: true`; `AAC` audio on channel 101; encoders 101 (1280x720) and 102
  (640x360).
- **PTZ**: `ptz`, `ptz_h`, `ptz_v` (horizontal/vertical pan), `spCruiseMode`
  (patrol), `spGuardPos` (guard position), `spMotionTrack` (motion tracking).
- Alarm: `spAlarmSound` (siren), `spAlarmWhiteLight` (white light), manual
  sound and light control, alarm schedule; `irControl` and `lightControl`.
- Not supported: two-way audio (`spTwowayTalk`), person or face detection, PIR,
  digital zoom, ONVIF/GB28181.
- Enrollment by QR and BLE/WiFi; `spNewResolveP2P: true` (uses the cloud P2P).

**Bubble** (`/bubble/live?ch=0&stream=N`, `N` = 0 HD, 1 SD): JUAN's streaming
protocol.

- Answers `200` with `Content-Type: video/bubble` **even without auth**, but
  only sends an XML header with the stream list (`720p.264` 1280x720 and
  `360p.264` 640x360), a `00` byte and `#` padding up to 1024 bytes. Then it
  waits: login happens in-band over the same TCP connection.
- Without login it sends no video (verified: 1024 bytes in 4 s). go2rtc has a
  `bubble://` source.
- `/bubble/` as a root returns 404.

**SD card recordings:** no path has been found to list or play them, neither
in NetSDK nor in bubble. The verified route is capturing the portal's playback
(see "SD card recordings"). Proposed next step: capture the EseeCloud app with
PCAPdroid while it plays back the SD card on the LAN, to see whether it uses
NetSDK, bubble or P2P (possibly UDP, which has not been scanned).

Other EseeCloud models may expose RTSP/ONVIF. This one does not: do not waste
time on RTSP before checking the ports.

## Getting the data from v.dvr163.com (general runbook)

**Input:** EseeCloud account user and password (the same as in the app).
**Output:** `CAM_USER=admin`, `CAM_PASS=<device_password>` and the camera's
local IP.

1. Open `https://v.dvr163.com/` in the browser.
   - If the devices do not show up, try `https://v.dvr163.com/?type=hiseeu`.
   - Alternative: `https://www.e-seenet.net/` (same account; choose the
     user/password login, not Cloud ID).
2. Open DevTools (F12) → **Network** → enable **Preserve log**.
3. Sign in with the EseeCloud account.
4. Look for the device list request:
   - `openapi.dvr163.com/device/device?method=list_v3`, or
   - another JSON response with `device`, `list`, `info`, `eseeid`, etc.
5. In the response, identify the camera by `eseeid`/`device_id`/serial/name.
   Copy the **`device_password`** field.
   - It may be a 32-character hash; it is used as is as the HTTP Basic
     password.
   - Do not copy `token`, cookies, the account password or other devices' data.
   - If it is missing, check the device detail, `device/info`, `device/config`
     or equivalent portal endpoints.
6. Get the camera's local IP:
   - the portal JSON itself may include `ip`/`lan_ip`; if not,
   - the router/DHCP or the app, identifying the MAC;
   - or `ip neigh`/`arp` once it is located. Do not scan the whole network
     without permission.
7. Test without writing the key into the shell history:

   ```bash
   set -a; . ~/.config/wifi_cam.env; set +a
   curl -u "$CAM_USER:$CAM_PASS" -o /dev/null -w '%{http_code}\n' \
     "http://<CAM_IP>/livestream/12"
   ```

   `200` = valid credential. `/livestream/11` is HD and `/livestream/12` is SD;
   `/snapshot` returns a JPEG.
8. Store the credential locally:

   ```bash
   umask 077
   read -rsp "device_password: " CAM_PASS; echo
   printf 'CAM_USER=admin\nCAM_PASS=%s\nCAM_IP=<CAM_IP>\n' "$CAM_PASS" > ~/.config/wifi_cam.env
   unset CAM_PASS
   chmod 600 ~/.config/wifi_cam.env
   ```

9. Delete the HAR/PCAP used to extract it and do not version the env.

Notes:

- The web viewer may work through the cloud/P2P: it is normal for the HAR to
  have **no** requests to the local IP. What you need is the
  `device_password` from the device JSON, not the video traffic.
- If the portal does not show the password, local alternative: PCAPdroid on
  the phone, open the live view in EseeCloud and capture; look for
  `Authorization: Basic` towards the camera IP or `device_password`. Process
  the PCAP locally and do not upload it to any service.
- If the account does not work on `v.dvr163.com`, use the portal that accepts
  the EseeCloud account (`e-seenet.net` or another). The procedure is the same:
  DevTools → device JSON → `device_password`.

## Local usage

```bash
./prototypes/python/watch.sh       # direct player, no host or server
./prototypes/python/watch.sh --stream 11
./prototypes/python/watch.sh --test --seconds 8              # diagnostics: demux/decode only
./prototypes/python/live.sh        # optional: HLS with audio + web at http://<IP>:8090/
./prototypes/python/live.sh --stream 11 --port 8090
./prototypes/python/play.sh        # HD (/livestream/11)
./prototypes/python/play.sh 12     # SD (/livestream/12)
./prototypes/python/snapshot.sh    # saves snapshot-YYYYmmdd-HHMMSS.jpg
./prototypes/python/snapshot.sh photo.jpg
./prototypes/python/ptz.sh up      # short pulse; also down/left/right
./prototypes/python/ptz.sh move left 20 2                    # 2 s to the left, then stop
./prototypes/python/ptz.sh home | stop | goto 1 | set 1 | clear 1
./prototypes/python/capture-playback.sh [--seconds N] [output.mp4]   # see "SD card recordings"
```

`watch.sh` is the minimal app: it connects straight to the camera, splits H.264
and AAC, muxes MPEG-TS and plays it with `ffplay`. It opens no ports, serves no
web and writes no files. Requires `python3` and `ffplay`.

`live.sh` is optional and does start a local host for HLS/web. It is not
needed for `watch.sh`.

`play.sh` and `snapshot.sh` require `~/.config/wifi_cam.env` with `CAM_USER`
and `CAM_PASS` (mode 600); they read the file at runtime and do not contain
the key. `capture-playback.sh` uses the manual portal login, not the env.

### Rust development

- `cargo run -p camdesktop`: app with video, audio, settings, PTZ (mouse and
  arrows), presets, HD/SD and reconnection.
- `cargo run -p cam-core --example record_trace -- --stream 12 --seconds 300 --out traces/x.csv`:
  records a timing trace (arrival + RTP header; no media).
- `cargo run --release -p camdesktop --example audio_sim -- traces/x.csv`:
  replays the trace against the real `AudioSink` and compares clock/PTS
  variants. See `docs/AUDIO.md`.
- `cargo run -p camdesktop --example probe`: Phase 0 spike; connects directly,
  demuxes and decodes 100 video and audio frames. Requires FFmpeg 9 dev and
  `~/.config/wifi_cam.env`.
- Results in `docs/SPIKE.md`, `docs/PHASE1.md`, `docs/PHASE2.md`,
  `docs/PHASE3.md` and `docs/PHASE4.md`; tests with `./scripts/check.sh`.
- Linux packaging: `packaging/ffmpeg/build-lgpl.sh` +
  `packaging/linux/build-appimage.sh`. AppImage + `.sha256` in
  `packaging/linux/dist/`.
- Arch packaging: stable `packaging/arch/PKGBUILD` (`makepkg -si`). Uses the
  system `ffmpeg` and `alsa-lib`, installs `/usr/bin/camdirect-local` +
  `.desktop` + icon.
- Releases: stable SemVer policy with `vX.Y.Z` tags (no rolling `-git`
  package). Flow in `docs/RELEASING.md`; automated by `scripts/release.sh`
  (requires the tag on `HEAD`, a clean tree and an authenticated `gh`). The
  latest published release is `v0.1.2`.
- The GitHub repo is public; release assets download without auth. Do not
  version real device data: it goes in `AGENTS.local.md` (excluded through
  `.git/info/exclude`).
- Running the AppImage directly may require `fuse2`; on Arch use
  `APPIMAGE_EXTRACT_AND_RUN=1` or extract with `--appimage-extract`.
- `ureq` is built without TLS (`default-features=false, features=["gzip"]`):
  the app only uses local HTTP. Do not re-enable TLS without a reason (it
  avoids `rustls/ring`).
- The final app lives in `crates/camdesktop`; the protocol in
  `crates/cam-core`.
- Audio notes/experiments: `docs/AUDIO.md`; phase status: `docs/PHASE4.md`.

### Audio and diagnostics

- Architecture: `PlayoutClock` (cam-core) smooths the video `pts - arrival`
  (max over a 10 s window, 50 ms/s slew, 3 s warmup with no forward limit) and
  publishes the `LiveTimeline`; audio target
  `live_pts - target_ms - elastic_ms`; adaptive `target_ms` 300→550 ms based on
  underruns, coming down slowly after 120 s of stability.
- Pitch-preserving WSOLA catch-up (`stretch.rs`) up to 1.25×; ±3 %
  micro-resampling; dynamic floor at 65 % of the target; 15-callback cooldown
  after an underrun.
- Elastic latency (`GapPolicy`): silence caused by missing audio is added as
  delay (capped at 800 ms) and paid back at 2.5 %; video follows it.
- Drops only for PTS expired by >650 ms, with a fade; the first 5 s count as
  `startup_dropped_ms`.
- Logs every 5 s:
  - `net: audio_packets=… max_gap_ms=…`
  - `audio: chunks=… queue_ms=… target_ms=… elastic_ms=… ema_ms=… err_ms=… underrun_delta_ms=… (empty=… wait=… wsola=…) dropped_delta_ms=… startup_dropped_ms=… dropped_total_ms=… rate=… catchup=… catchup_pct=… seeks=…`
  - `display: fps=… age_ms=… queue=… av_skew_ms=…`
  - `stream: disconnected (cause) after N s…`, `stream: reconnected, N ms without media`
  - `audio-event: t=… silence|drop|pts_jump|target|stream reset …`
- Raw HD/SD measurement: bursty delivery; gaps p95 ~288–330 ms, max
  408–617 ms; in real tests with the app `net max_gap_ms` reached 1.6 s. Do not
  confuse latency/underrun with decode failure.
- For audio tests: run the AppImage or binary with stdout to a file and
  analyze the deltas of `underrun_delta_ms`, `dropped_delta_ms`,
  `net max_gap_ms` and `age_ms`.
- Pending: instrument the underrun reason and measure over Ethernet/near the
  AP; see `docs/AUDIO.md`.

### Direct player, no host

- `prototypes/python/tools/direct_player.py` does `GET /livestream/NN` with
  HTTP Basic and parses the SDP header and the 8-byte frames.
- It splits PT 96 (H.264) and PT 104 (AAC/ADTS);
  `prototypes/python/tools/ts_mux.py` builds MPEG-TS with PTS.
- The TS is written to `ffplay` through `stdin`; no temporary files, HLS or
  server.
- Verified 8 s with `--test` (full decode) and 12 s with `ffplay`
  (video + audio).
- This camera's RTP timestamp field is in **microseconds (1 MHz)**; use
  `--rtp-clock 1000000`.
- Limitation: it is a desktop app (Linux/Windows). Android and TVs need a
  native app that carries the demuxer and decoder inside; this script does not
  solve that.

### Live view over HLS (minimal gateway)

- `prototypes/python/tools/live_demux.py` reads `/livestream/11|12`, splits
  PT 96 (H.264) and PT 104 (AAC/ADTS), and muxes its own MPEG-TS with PTS.
  ffmpeg remuxes that TS to HLS; the camera is not modified.
- `prototypes/python/tools/serve_live.py` starts the demuxer and serves the
  page in `prototypes/python/web/`, HLS at `/hls/` and a local hls.js at
  `/vendor/`. `./prototypes/python/live.sh` is the wrapper.
- Verified 45 s: H.264 640x360 + AAC 8 kHz mono, no audio loss; HLS segments
  aligned to keyframes (~10 s). The first segment takes ~10 s to appear.
- Requires `python3` and `ffmpeg`. No auth of its own: use on the LAN only.
- This camera's RTP timestamp field is in **microseconds (1 MHz)** for video
  and audio; do not use the SDP clocks (90 kHz / 8 kHz) to mux.

## Local PTZ control (verified 2026-12-13)

The camera exposes the local Hi3510 CGIs over HTTP Basic
`admin:<device_password>`:

| Action | Request |
|--------|---------|
| Move / stop | `/cgi-bin/hi3510/ptzctrl.cgi?-step=N&-act=up\|down\|left\|right\|stop&-speed=1..63` |
| Presets / home | `/cgi-bin/hi3510/preset.cgi?-act=goto\|set&-number=0..255[&-status=1\|0]` |
| Capabilities | `/custom/OEM` (GET, read-only) |

- `-step=1` is a short pulse with auto-stop; `-step=0` is continuous and
  **requires** sending `stop`.
- `-speed` ranges from 1 to 63. `-act=auto` starts a horizontal cruise.
- The same `ptzctrl.cgi` accepts `zoomin`, `zoomout`, `focusin`, `focusout`,
  `iris_o`, `iris_c`, `aux1`, `aux2`; they depend on the hardware and this
  model probably rejects lens commands.
- Home is preset 0 (`preset.cgi?-act=goto&-number=0`); the app does not expose
  it and uses presets 1–8. There are no native diagonals: emulate them by
  alternating pulses on two axes.
- `/custom/OEM` reports `ptzHorizontal=true`, `ptzVertical=false`, angles
  H=270/V=90. `ptzVertical=false` is misleading: `down` works anyway.
- Tested with short `up`, `down`, `left`, `right` pulses: response
  `[Success] ptz ok`, HTTP 200.
- Reference implementation: `jingle-jew/esee-cloud-home-assistant`
  (`client.py`). The `Smeagolworms4/ha-eseecloud` project uses kp2p and does
  not apply to this model with local HTTP.

`./prototypes/python/ptz.sh` wraps these endpoints with
`~/.config/wifi_cam.env`, checks for `success` and leaves the motors stopped
in `move`. Authorizing movement requires user confirmation.

## Optional go2rtc/Frigate integration

go2rtc >= v1.9.10 supports the `eseecloud://` source:

```yaml
streams:
  cam: eseecloud://admin:<DEVICE_PASSWORD>@<CAM_IP>:80/livestream/12
```

Replace the placeholders and do **not** version the YAML with the key inside.
Frigate can consume the RTSP that go2rtc exposes.

## SD card recordings (full guide)

### Current status

- The camera records to its microSD. The `v.dvr163.com` portal plays those
  recordings back over a **KP2P WebSocket** (`wss://*.kp2p.dvr163.com`), not
  over HTTP/HLS/MP4.
- This device's account has `cloud_status=0`: there is no active cloud
  recording; what Playback shows comes from the SD card.
- No local HTTP/NetSDK API was found to list or play the SD card. Do not keep
  trying RTSP/ONVIF.
- A portal HAR does **not** contain the WebSocket frames: only the `101`
  handshake. To capture the video you have to listen to the WS with a
  controlled browser.

### SD recording capture (verified)

Intended use: access **your own** recordings with **your** account, signing in
by hand. The tool only listens to what the browser already receives from the
portal. Review the portal's terms of service before using it.

Requirements: `node`, `playwright-core`, Playwright Chromium, `python3`,
`ffmpeg`.

```bash
./prototypes/python/capture-playback.sh                 # interactive: Enter to stop
./prototypes/python/capture-playback.sh --seconds 60    # capture 60 s and stop
./prototypes/python/capture-playback.sh ~/Videos/clip.mp4
```

- The script opens Chromium with a temporary profile. **The user signs in
  manually** at `v.dvr163.com` (do not give the password to the agent or the
  scripts).
- Open **Playback**, pick camera/date and play. For a clean clip, one
  continuous playback; seeking creates discontinuities in the MP4.
- The script captures the WS frames from `*.kp2p.dvr163.com` and converts them
  to MP4.
- Default output: `~/Videos/cam-playback-YYYYmmdd-HHMMSS.mp4` (mode 600).
- Raw files (WS frames, `.h264`, Chromium profile) are deleted by default.
  `KEEP_RAW=1` keeps them in a temporary directory for debugging.
- Diagnostics: `node prototypes/python/tools/capture_ws.js --check` prints
  Playwright/Chromium; if they are missing, set `PLAYWRIGHT_CORE` and
  `CHROME_PATH`. `WS_MAX_BYTES`/`WS_MAX_MS` limit the capture.
- Limitations: captures in **real time**; **video only** (audio is not
  extracted yet); it does not download the original file from the SD card. For
  a full day, capture in segments.

#### Observed WS format

- `ce fa ef fe` + little-endian length: announces the size of the next media
  frame.
- `ab bc cd de` + header: media block; inside there are `NARF`/`MARF` and
  `H264` markers.
- Valid Annex B starts at the first `00 00 01`/`00 00 00 01` after `H264`
  (offset 136 in the observed frames).
- `prototypes/python/tools/ws_to_mp4.py` extracts from that start code,
  concatenates the frames with `H264` and remuxes:

  ```bash
  ffmpeg -fflags +genpts -r 25 -i playback.h264 -c copy playback.mp4
  ```

- Verified: 53 s, 1280x720, H.264 25 fps, 1333 frames; a frame showing the
  timestamp `2026/12/13 00:01:41`.

### Agent checklist

1. Confirm the camera IP/MAC (`ping`, `ip neigh`).
2. Use the playback capture: the user signs in manually in Chromium; do not
   ask for or store the account password.
3. In Playback, pick the date/time and play the segment; for clean clips, no
   seeking.
4. Stop the capture, verify the MP4 with `ffprobe` and keep it outside the
   repo with mode 600.
5. Delete WS frames, `.h264` and the Chromium profile. Do not dump payloads or
   credentials.
6. If extraction fails: check the `ab bc cd de` magic, the presence of `H264`,
   the start code offset and sizes; do not print video.

### Security and cleanup

- The Chromium profile contains cookies; the WS frames and `.h264` contain
  private video; so does the MP4. The script uses a 700 temporary directory and
  deletes raw files by default.
- Do not store EseeCloud account credentials in scripts or in this file. Login
  is manual.
- `~/.config/wifi_cam.env` only holds the `device_password` for the local HTTP
  stream, not the portal account.

## General diagnostics

1. Connectivity: `ping -c3 <CAM_IP>` and check the MAC with `ip neigh`.
2. Ports: scan **only** the camera IP. On this model, only `80/tcp`.
3. HTTP: try `/`, `/livestream/11`, `/livestream/12`, `/snapshot`. A `401`
   without `WWW-Authenticate` means the path exists and auth is missing.
4. Auth: HTTP Basic `admin:<device_password>`; if it fails, check the portal
   password or capture the app. No brute force.
5. Video: validate with `ffprobe`/`ffmpeg` and, if there are SPS/PPS warnings,
   check that a valid frame can be extracted before giving up.
6. Document in "Findings" and clean up sensitive files.

## Agent rules

- **Language**: everything written into the repo is in English (see
  "Language" at the top). This includes new identifiers, comments, UI strings,
  logs, docs and commit messages.
- **Scope**: act only on the user's camera IP. Do not scan the rest of the
  network or other hosts without asking.
- **Credentials**: never write them into this file or into versioned scripts.
  Use `~/.config/wifi_cam.env` (mode 600) or environment variables.
- **Do not expose secrets**: do not dump HAR/PCAP/JSON with credentials into
  the conversation. Parse locally and show only statuses, lengths or field
  names.
- **Do not modify the camera** (firmware, reset, configuration changes)
  without explicit user confirmation.
- Do not send the device ID, the MAC or the credentials to external services.
- Prototype scripts go in `prototypes/python/`; the final app in `crates/`.
  Keep them small and readable, preferably Bash or Python with the standard
  library.
- Repo layout: `crates/` (Rust), `docs/` (plan/protocol/audio/releases),
  `packaging/` (FFmpeg, AppImage, Arch), `prototypes/` (Python/JS reference),
  `assets/`, `scripts/`.
- Commits (if versioning): Conventional Commits in English, without AI
  attribution trailers.

## Sensitive data and cleanup

- `~/.config/wifi_cam.env` (mode 600) is the only place where the
  `device_password` lives. It is outside the repo.
- `browser_capture/*.har`, PCAPdroid captures and any capture of the app
  contain the key and session tokens/cookies: extract what is needed and
  **delete them**.
- Snapshots and recordings contain private images: keep them outside the repo
  or delete them.
- Before versioning: `git status` and a local audit that reads `CAM_PASS` and
  searches for the exact string without printing it. Do not use `grep` in a
  way that shows the HAR content.
- If exposure is suspected: change the `device_password` from the portal/app,
  update the env and test again.

## Findings

### 2026-12-12

- Host reachable: `ping` OK (high latency, ~290 ms average). The MAC in ARP
  matches the expected one.
- Full TCP scan (1-65535): **only port 80 open**.
- `554` (RTSP), `8000`, `8080`, `34567`, etc. closed. `ffprobe` to RTSP:
  connection refused.
- No answer to WS-Discovery (UDP 3702), SSDP (UDP 1900) or mDNS (UDP 5353).
- Port 80: `nginx`. `/` and common paths return 404. No web UI found (~950
  paths tried).
- Real endpoints found: `/snapshot`, `/snapshot.jpg` and `/snapshot/` return
  **401** (without a `WWW-Authenticate` header).
- Video endpoints found: `/livestream/11` (HD) and `/livestream/12` (SD). Also
  **401**. The EseeCloud/JUAN ecosystem uses HTTP Basic (`admin:<password>`)
  or `?auth=<base64>`; go2rtc has the `eseecloud://user:pass@IP:80/livestream/12`
  source since v1.9.10.
- Tried `admin:` and short defaults (`admin`, `12345`, `123456`, `888888`,
  `000000`, ID, etc.): all 401. The camera has its own local password that is
  not visible in the app.
- Physical label: model `GAD1012WT2`, lot `<LOT>`. The enrollment QR is not the
  password.
- Signed in to `v.dvr163.com` with the EseeCloud account and captured the
  login/list HAR. The web viewer worked through the cloud: the HAR had **no**
  requests to the local IP. The `device_password` was in the device JSON
  (`device_password` field, 32 characters).
- That `device_password` works as HTTP Basic `admin:<hash>` against
  `/livestream/11|12` and `/snapshot`. Stored in `~/.config/wifi_cam.env`
  (mode 600), outside the repo.
- Verified: `/livestream/11` = H.264 1280x720 25 fps (HD); `/livestream/12` =
  H.264 640x360 25 fps (SD); `/snapshot` = JPEG 640x360. `ffprobe` warns about
  out-of-range SPS/PPS, but ffmpeg decodes and extracts valid frames.
- The HAR in `browser_capture/` contained the key and session tokens; what was
  needed was extracted and it was deleted after documenting. Do not leave it in
  the directory.

### 2026-12-13

- Analyzed a few seconds of `/livestream/12` locally (HTTP headers and first
  bytes, without printing credentials; the temporary capture was deleted
  afterwards).
- The stream is an SDP-like text header followed by interleaved RTP frames
  (`$` + channel + 2 reserved bytes + 4-byte BE length). Details in "Stream
  format".
- In a sample of 64 frames: 40 H.264 video (PT 96), 23 AAC/ADTS 8 kHz audio
  (PT 104) and 1 control (PT 103). Confirmed that the camera sends audio, which
  `ffplay` drops.
- Explained the `ffprobe` SPS/PPS warnings: it opens the stream as raw H.264,
  without understanding the header or the RTP packaging.
- Probed about 30 `/NetSDK/...` and `/bubble/...` paths with read-only `GET`s,
  with and without auth (the key was passed to `curl` through stdin with
  `-K -`, not in argv). Details in "Additional local APIs".
- NetSDK exists: 6 JSON paths with HTTP Basic and `/NetSDK/SDCard/status`
  without auth (`"work"`). `capabilities` declares SD, PTZ, motion tracking,
  siren and white light.
- Bubble exists: XML header without auth, but no video until the in-band
  login.
- No path found for the SD card recordings.
- Incident: the full `capabilities` response (MAC, `deviceID`, `eseeID`,
  `nonce`) was shown in the conversation. They are not credentials, but since
  then those fields are filtered. The temporary responses were deleted from the
  scratchpad.
- Additional portal HAR with playback: the device list carries
  `device_password` (32) and `verify` (88), `cap: cloudrecord` and numeric
  `capabilities`. Playback uses `wss://*.kp2p.dvr163.com` and MQTT; there is no
  HTTP/HLS/MP4 URL and no WebSocket frames in the HAR. The HAR was deleted
  after the analysis.
- Captured the portal playback with Chromium/Playwright: WS frames from
  `*.kp2p.dvr163.com`. Rebuilt a 53 s MP4 (1280x720 H.264 25 fps) from 1333
  frames with the `H264` marker; it includes the played segment and one seek.
  The frame showed the timestamp `2026/12/13 00:01:41`. The raw files and the
  temporary profile were deleted; the MP4 was kept in
  `~/Videos/cam-playback-2026-12-13.mp4` (600).
- Tools added: `capture-playback.sh`, `prototypes/python/tools/capture_ws.js`,
  `prototypes/python/tools/ws_to_mp4.py`.
- Local PTZ verified with `/custom/OEM` (read-only) and short
  `up`/`down`/`left`/`right` pulses (HTTP 200, `[Success] ptz ok`). Added
  `ptz.sh`. See "Local PTZ control".
- Added a minimal live viewer: `prototypes/python/tools/live_demux.py`
  (H.264 + AAC -> MPEG-TS with PTS), `prototypes/python/tools/serve_live.py`
  (HLS + web) and `live.sh`. Verified 45 s without audio loss.
- Fixed the mux clock: this camera's RTP timestamps are in microseconds
  (1 MHz), not 90 kHz / 8 kHz. With the SDP clock the audio desyncs and ffmpeg
  drops it.
- The first HLS segment takes ~10 s because of the keyframe interval. The
  viewer has no auth of its own: LAN only.
- Added a direct player without a host: `prototypes/python/tools/direct_player.py`
  + `watch.sh`. Connects to `/livestream/12`, muxes H.264+AAC to MPEG-TS and
  pipes it through stdin to `ffplay`. Verified 8 s with `--test` and 12 s with
  `ffplay`. No ports, no web, no files.

### 2026-12-14

- Audio:
  - Replaced the 500 ms resync with PTS + `LiveTimeline` + pitch-preserving
    WSOLA (`ebb85d9`, `2a0ed70`). Stable A/V sync (~11–13 ms median).
  - Adaptive 300→550 ms buffer, 65 % floor and cooldown (`704ef8a`,
    `18abaa1`).
  - 5 min tests: `v0.1.0` underrun ~5.2 %; `0.1.1-dev` fixed 300 ms 5.26 %,
    adaptive 4.76 %, but the target reached 550 ms and `age_ms` ~490 ms.
  - Network evidence: audio delivery gaps up to 1.6 s (`net max_gap_ms`), with
    underruns lined up with the worst gaps. Details in `docs/AUDIO.md`.
- Packaging/release:
  - Arch uses the system `ffmpeg`/`alsa-lib`; `ureq` without TLS for local
    HTTP.
  - `v0.1.0` published (annotated tag, GitHub release with AppImage, `.sha256`
    and tarball `camdirect-local-0.1.0.tar.gz`; PKGBUILD checksum pinned in
    `783fdac`).
  - Stable-only SemVer policy; no official `-git` package. Flow in
    `docs/RELEASING.md` and `scripts/release.sh`.
  - Incident: private GitHub repo; the release URL without auth returns 404.
    To package locally use `gh release download` for the tarball or make the
    repo/asset public.
  - Running the AppImage directly may require `fuse2`; workaround
    `APPIMAGE_EXTRACT_AND_RUN=1`.
  - Arch package installed with `pacman -U`/`makepkg`; uninstall with
    `sudo pacman -Rns camdirect-local`.
- Audio simulator with real traces (`record_trace` + `audio_sim`):
  - Confirmed that re-anchoring `LiveTimeline` on every video packet causes
    most dropouts (silence from `wait`, not an empty queue). With the smoothed
    clock: dropouts ~27–32/min → ~2/min and less latency. Table in
    `docs/AUDIO.md`.
  - The traces show video at 14 fps (Δpts 71 ms) in SD and HD, not 25 fps.
  - Ping to the camera: average 110 ms, max 214 ms (WiFi with a lot of jitter).

### 2026-12-15

- Implemented `PlayoutClock` (smoothed clock) in the app. Real SD test 90 s:
  after ~20 s of convergence, 70 s in a row without dropouts, `rate≈1.000`, no
  catch-up, A/V 9–18 ms. Pending: startup transient and real network gaps.
  Details in `docs/AUDIO.md`.
- 5 min test: 2.69 % dropout, 75 % of it from one silent reconnection. Added
  logging of the cause (`stream: disconnected (…)`,
  `stream: reconnected, N ms without media`), dropping of invalid RTP without
  closing the connection and immediate retry. Second 5 min test: 0.81 %, no
  reconnections; the network gap policy remains.
- `audio-event:` log (silences with reason, drops, PTS jumps, target, reset).
  Startup fixed: `PlayoutClock` with a 3 s warmup (the camera's initial burst
  left ~1 s of latency for 20 s). Removed the duplicate `sink.reset()` from the
  UI. 5 min test: 0.22 % dropout; 60 s startups with `age_ms` 122–260 ms from
  the start.
- Elastic latency for gaps (`GapPolicy`): the silence of a gap becomes delay
  and is paid back at 2.5 %, without drops or 1.25× catch-up. Simulator with
  4 gaps: drops 1411 → 0 ms, dropout 1.28 → 1.12 %. Real app 5 min on a bad
  network (gaps up to 1.6 s): 1.19 % dropout, 0 drops, A/V 9/19 ms, `age_ms`
  p95 1050 during recovery.

### 2026-12-16

- Translated the whole project to English (code comments, UI strings, logs,
  errors, scripts, docs and agent docs). From now on everything in the repo is
  written in English (see "Language").
