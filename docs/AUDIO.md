# Audio: research, experiments and status

Technical record of the audio subsystem. It summarizes the architecture,
measurements, discarded hypotheses, bugs found and negative results.

## Initial problem

- Commit `2adc51c`: live video, audio with a 500 ms buffer and threshold resync.
- Symptom: audio 500–650 ms late, resync every ~5 s, micro-dropouts and A/V
  offset.
- Observed cause: the audio clock counted samples handed to cpal, not audible
  audio; it ignored the device buffer, underruns and overflow drops.
- First patch `2a0ed70`: audible clock with `OutputCallbackInfo::playback`,
  queue with PTS, micro-resampling, video aligned to audio. Sync improved but
  latency stayed at ~350–400 ms with large drops during bursts.

## Current architecture

```text
HTTP camera -> cam-core (RtpClock, LiveTimeline, AAC ADTS)
  -> pipeline:
     network (video_tx bounded 4 try_send; audio_tx bounded 128)
     H.264 decode -> VideoFrame(received_at, PTS)
     AAC decode -> swresample -> AudioSink.push(chunk_pts, PCM)
  -> audio.rs:
     PCM queue [f32;2] with PTS spans
     audible clock = LiveTimeline - target_ms
     catch-up with WSOLA (stretch.rs) + micro-resampling
     cpal output
  -> app.rs:
     shows the frame whose PTS matches the audible audio (±20 ms)
     falls back to the last frame if audio has not started
```

### Live timeline

- `cam_core::clock::LiveTimeline` is updated with every video packet:
  `(received_at, pts_us)`, and extrapolates `live_pts(now)`.
- Audio target: `desired_pts = live.pts_at(wall) - jitter_target + 20 ms`.
- `jitter_target` base 320 ms (300 ms presentation latency).
- Adaptive target: rises +30 ms (+60 ms if the window underrun is ≥200 ms) per
  5 s window with ≥30 ms of underrun, up to 570 ms jitter (550 ms latency).
- Comes down −10 ms every 120 s of stability (24 windows of 5 s), minimum
  300 ms.
- `audible_pts_us(now) = live.pts_at(now) - (jitter_target - 20 ms)`; video uses
  that value, so it automatically follows the adaptive target.

### Catch-up and quality

- Catch-up is active if the error `front_pts - desired_pts <= -50 ms`; it exits
  with hysteresis at −15 ms.
- Smooth speed-up to 1.25×; below 1.03× linear interpolation is used
  (±3 % micro-resampling for small drift).
- From 1.03× on, WSOLA is used in `crates/camdesktop/src/stretch.rs`:
  - 10 ms synthesis hop, 20 ms Hann window, 50 % overlap-add;
  - mono correlation search within ±(delta/2) so the effective speed is not
    biased;
  - ties broken towards the window center to avoid sticking to the minimum;
  - `block0` without a window; following blocks OLA; crossfade/fade-in on
    entry.
- Dynamic catch-up floor: 65 % of the current target latency. If the buffer
  drops below the floor, catch-up is suspended and speed returns to 1.0×.
- After an underrun: a 15-callback cooldown without catch-up.
- Drops only for expired PTS: if `desired - front > 650 ms`, audio is dropped
  until 50 ms of headroom remain, with a fade. Counts as `seeks`.
- `startup_dropped_frames` separates drops in the first 5 s; they add neither
  to `dropped_frames` nor to `seeks`.
- Output clock: the real `AudioClock` from cpal's
  `OutputCallbackInfo::playback` is only used for each callback's
  `playback_wall`; audible time is modeled with `LiveTimeline`.

### Why not a wall-clock `StreamClock`

A global `StreamClock` with `PTS≈wall` was tried (still present in `clock.rs`
as a utility/tests). It failed live: the camera delivers audio in startup
bursts with PTS ahead of the wall clock; the queue grew to ~1.8 s and the wall
target did not drain it. It was replaced by `LiveTimeline` based on the PTS of
the last video packet, which follows the camera's real timeline.

## Raw delivery measurements

Direct HTTP capture with Python (same LAN, no app):

### HD `/livestream/11` (20 s)
- Audio packets: 156; wall 19.7 s; content 19.97 s; ratio 1.0148.
- Gaps between audio packets (ms): p50 134, p90 257, p95 288, p99 330, max 408.
- Bursts ≤50 ms: max size 3, average 1.33.

### SD `/livestream/12` (20 s)
- Audio packets: 156; wall 19.8 s; content 19.97 s; ratio 1.0072.
- Gaps (ms): p50 103, p90 308, p95 330, p99 481, max 617.
- Bursts ≤50 ms: max size 4, average 1.64.

Conclusion: the stream is delivered in bursts with highly variable gaps. It is
not just the app's queue. `BufReader` was reduced to 512 B in `cam-core` to
smooth reads; `net: audio_packets=… max_gap_ms=…` logs it live.

## Experiment history

### `2adc51c` — 500 ms resync (v0.1.0)
- 500 ms FIFO buffer; resync clears everything if lag >500 ms.
- Result: cyclic 0–500 ms latency, dropouts every ~5 s. Not good enough.

### `2a0ed70` / `ebb85d9` — PTS + WSOLA
- The 500 ms trim was replaced by a PTS queue, fixed target and WSOLA catch-up.
- 48 s tests: sync 5–19 ms, age 115–230 ms; but latency ~350–400 ms and drops
  caused by bursts.
- Long 12 min test: `underrun` 1.67 s (0.23 %), `dropped` 15.1 s (2.1 %),
  1.4–3.1 s events with bursts of 5.38 s of content delivered in 2 s.
- Lesson: `trim_to_frames` by queue length deletes valid audio; the target
  must be based on PTS/live, not only on queue size.

### `704ef8a` — fixed 140 ms floor and 300 ms target
- Base target 300 ms, floor 140 ms, no cooldown yet.
- 5 min log of `0.1.1-dev` (before adaptive): `underrun` 15.57 s (5.26 %),
  `dropped` 4.75 s, `seeks` 8, `age_ms` median 257 ms, p95 323.
- `net max_gap_ms` in that environment: median 365 ms, p95 972 ms, max 1638 ms.
- The clean startup worked (`startup_dropped=0`), but there were steady
  underruns and large events.

### `18abaa1` — adaptive buffer
- Target rises up to 550 ms; 65 % floor; 15-callback cooldown; classification
  of drops in the first 5 s.
- 5 min log of adaptive `0.1.1-dev`:
  - target: 300→330→390→450→480→510→540→550 ms (stays at the maximum);
  - `underrun` 14.06 s (~4.76 %), 57/58 intervals, median 124 ms/5 s;
  - `dropped` 3.70 s in 5 events; `startup_dropped` 0.60 s; `seeks` 5;
  - `queue_ms` median 625 ms, p95 870, max 1195;
  - `age_ms` median 490 ms, p95 567; `av_skew` median 13 ms, p95 19;
  - `net max_gap_ms` median 365, p95 972, max 1638 ms;
  - the worst underruns line up with 1.4–1.6 s gaps.
- Verdict: adaptive reduces underrun/drops a little but doubles latency and
  does not solve gaps longer than 550 ms. Do not publish `0.1.1` like this.

## Trace simulator (2026-12-14)

Tools to evaluate changes with real data in seconds, without listening or
waiting 5 minutes per test:

```bash
# 1) record a trace: only arrival + RTP header; no video or audio
cargo run -p cam-core --example record_trace -- --stream 12 --seconds 300 --out traces/sd.csv
# 2) replay it against the real AudioSink in simulated time
cargo run --release -p camdesktop --example audio_sim -- traces/sd.csv [--period-ms 21]
```

- `traces/` is in `.gitignore`. Traces contain no media or credentials.
- `audio_sim` uses the same `AudioSink` as the app (`camdesktop` is now
  lib + bin) and compares four input variants: `live=raw|smooth` (anchor per
  video packet vs. smoothed clock) and `pts=raw|cont` (camera audio PTS vs.
  continuous from sample counting).
- Dropouts are classified by reason (`UnderrunReason`): `empty` (empty queue),
  `wait` (there is audio but it is ahead of the target) and `wsola` (missing
  lookahead). The app log shows the breakdown too.
- Latency = `playback - audible_pts - minimum transit`. Metrics from t=5 s.

### Results with 5 min traces (same network, 2026-12-14, 10 ms period)

| Trace | Variant | cut % | empty ms | wait ms | cuts/min | lat p50 ms |
|-------|---------|-------|----------|---------|----------|------------|
| SD | `live=raw pts=raw` (current app) | 0.98 | 356 | 2540 | 26.8 | 610 |
| SD | `live=smooth pts=raw` | 0.37 | 1099 | 0 | 2.2 | 474 |
| SD | `live=smooth pts=cont` | 0.34 | 709 | 280 | 1.8 | 532 |
| HD | `live=raw pts=raw` (current app) | 2.20 | 254 | 6230 | 31.7 | 594 |
| HD | `live=smooth pts=raw` | 0.74 | 2188 | 0 | 2.4 | 550 |
| HD | `live=smooth pts=cont` | 0.70 | 1693 | 370 | 2.6 | 545 |

Traces: video at **14 fps** (Δpts 71 ms) in SD and HD; audio Δpts 102–174 ms
(median 120) for 128 ms of content; video transit jitter p99 400–506 ms,
max 775–937 ms; 46–77 backward anchor jumps >80 ms per minute.

Conclusions:

- **Main cause confirmed:** `LiveTimeline` is re-anchored on every video
  packet and drags network jitter into the control loop. Most of the current
  app's silence is `wait` (waiting because it is ahead), not an empty queue.
  With the smoothed clock, `wait` drops to 0 and dropouts go from ~27–32/min to
  ~2/min, with less latency.
- Continuous audio PTS adds little on its own.
- What remains with the smoothed clock is `empty`: real network gaps (transit
  p99 > target). That is decided by the target/gap policy, not by the clock.
- With a 21 ms callback period (1024 frames at 48 kHz), `wsola` also shows up
  in the current app (~1.3–2 s in 5 min) and catch-up is active 46–55 % of the
  time.
- The simulator gives ~1–2 % dropout against ~5 % in real logs from another
  day (gaps up to 1.6 s). It still needs calibration: record a trace and an app
  log at the same time, and check the real cpal/PipeWire callback period.

### `PlayoutClock` implemented (2026-12-15)

- `cam_core::clock::PlayoutClock`: `offset = pts - arrival`; reference =
  maximum offset over a 10 s window (minimum transit); slew ≤5 % of wall time
  (50 ms/s); restart if the offset jumps >2 s. A late packet does not move the
  clock. `pipeline.rs` feeds it with every video packet.
- `audio_sim` uses the same structure (`live=smooth`). Feeding it audio too
  (`smooth-av`) does not help and adds ~25 ms of latency: discarded.
- Real app, SD, 90 s (2026-12-15): first ~20 s with 810 ms of dropout
  (640 ms `wait` in the first window + catch-up while converging); then
  14 windows in a row (70 s) with `underrun_delta_ms=0`, `rate≈1.000`,
  `catchup_pct=0`, `av_skew` 9–18 ms, `age_ms` 300–390, target 420 ms.
- Pending: startup transient (the first window starts from the first packet's
  offset); policy for real `empty` gaps > target; check whether the adaptive
  target should start from the measured jitter; long HD/SD test.

### 5 min tests with `PlayoutClock` and reconnection (2026-12-15)

| Test (SD, 5 min) | cut % | windows with cuts | `wait` ms | dropped ms | `age_ms` p50 | A/V p50/p95 |
|------------------|-------|-------------------|-----------|------------|--------------|-------------|
| `18abaa1` (before, another day) | 4.76 | 57/58 | most | 3700 | 490 | 13/19 |
| `PlayoutClock` #1 | 2.69 | 7/58 | 512 | 0 | 430 | 12/18 |
| `PlayoutClock` + reconnection #2 | 0.81 | 7/59 | 299 | 896 | 401 | 11/18 |

- #1: 75 % of the dropout (5.9 s) was a silent stream reconnection at 40 s
  (the target went back to 300 because of `reset_stream`). The rest ≈
  `network gap - target` (e.g. an 802 ms gap with target 550 → 247 ms of
  dropout).
- Changes after #1:
  - `CameraStream::recv` drops a well-delimited invalid RTP packet (counting
    `skipped_packets`) instead of killing the connection; an invalid `$`
    marker (desync) still reconnects.
  - `pipeline.rs` logs the cause: `stream: disconnected (read timeout |
    camera closed the connection | protocol | …) after N s…`,
    `stream: reconnected, N ms without media`, `stream: could not connect`.
  - Immediate retry if the previous connection delivered media; otherwise
    0.5 s → 1 s → 2 s (previously a fixed 2 s).
  - `net max_gap_ms` is also measured across reconnections.
- #2: no reconnections, so the new path is only covered by tests. Dropouts
  come from real network gaps (max 987 ms). At 215 s a gap caused 1425 ms of
  dropout + 896 ms dropped (3 seeks): the gap policy (dropout + drop for
  expired PTS) is the next thing to review.

### Audio events, startup and duplicate reset (2026-12-15)

- Event log (`audio-event: t=… …`), emitted by the audio thread:
  `silence N ms (reason) queue_before err_before`, `drop N ms behind=…`,
  `pts_jump delta=… queue_cleared=…`, `target A->B ms`, `stream reset`.
  In the simulator: `--events`. Dropouts <1 ms are not logged.
- Simulator: `--inject-gap SEC:MS[:DRAIN_MS]` and `--timeline FROM:TO`.
  A gap leaves ~`gap - real queue` of silence (the real queue is ~100 ms
  smaller than the target, because it is measured against the minimum
  transit). Then there is 1.25× catch-up for ~2 s, or a drop if the delay
  exceeds 650 ms (gap ≳1.2 s). The real event of 1425 ms of dropout + 896 ms
  dropped with a 987 ms gap was not reproduced with single gaps, double gaps
  or slow draining; suspected cause: a backward PTS jump (`pts_jump`), now
  logged.
- 5 min SD with events: 0.22 % dropout (3 silences: 85 ms at startup, 61 ms
  and 506 ms from network gaps), 0 drops, `age_ms` p50 286, A/V 9/18 ms.
  Bad startup: the queue started at 1.4 s (`age_ms` 1296) and took ~20 s to
  come down.
- Cause of the startup: on connect, the camera sends a late burst (40–400 ms
  in the traces, ~1.1 s in the app). `PlayoutClock` anchored there and rose at
  50 ms/s. Fix: a 3 s warmup during which the offset may rise without a limit;
  the initial delay is dropped as a startup drop. Simulated with a 1.1 s
  burst: live at 2 s (previously a 530 ms queue at 19 s). Steady state
  unchanged (SD 0.38 %, HD 0.73 %). Real app, two 60 s startups: `age_ms`
  122–260 ms from the first window.
- The "double pipeline" was a double `sink.reset()`: the UI (`app.rs`) also
  reset when it saw a new generation, depending on repaints. Removed: only the
  audio thread resets, in order with the data. One `reset` per connection.

### Elastic latency for network gaps (2026-12-15)

- Previous (fixed) policy: every gap pays twice. First silence (`gap - queue`)
  and then 1.25× catch-up for ~2 s, or a drop if the delay goes past 650 ms
  (gap ≳1.2 s).
- `GapPolicy` (the app default):
  - Every stretch of silence caused by missing audio (`empty`, `wsola`; not
    `wait`) is added as elastic delay, up to 800 ms. Audio resumes where it was
    cut, without skipping or speeding up.
  - The delay is paid back with a fixed 2.5 % push (feedforward on top of the
    micro-resampling, capped at 1.03): about 32 s for 800 ms. Only with the
    buffer above the floor; the error loop corrects the rest.
  - `audible_pts_us` includes the delay, so video follows it (A/V unchanged).
  - Silence beyond the cap follows the previous policy (catch-up or drop).
- Log: `elastic_ms=` in `audio:` and `absorbed=N ms` in
  `audio-event: … silence`.
- Simulator: `--elastic-max-ms 0` (fixed latency) and `--elastic-recover R`.

| Trace (5 min, 21 ms period) | policy | cut % | dropped ms | seeks | catch % | lat p50/p95 ms |
|-----------------------------|--------|-------|------------|-------|---------|----------------|
| SD | fixed | 0.37 | 0 | 0 | 3 | 503/561 |
| SD | elastic 2.5 % | 0.35 | 0 | 0 | 0 | 529/662 |
| HD | fixed | 0.71 | 0 | 0 | 6 | 551/557 |
| HD | elastic 2.5 % | 0.67 | 0 | 0 | 0 | 553/836 |
| SD + 4 gaps¹ | fixed | 1.28 | 1411 | 3 | 7 | 562/574 |
| SD + 4 gaps¹ | elastic 2.5 % | 1.12 | 0 | 0 | 13 | 572/1223 |
| HD + 4 gaps¹ | fixed | 1.70 | 1304 | 3 | 9 | 551/557 |
| HD + 4 gaps¹ | elastic 2.5 % | 1.30 | 0 | 0 | 15 | 560/1205 |

¹ `--inject-gap 60:800 --inject-gap 120:1000 --inject-gap 180:1500 --inject-gap 240:1200:600`.
The catch-up left with gaps is the excess over the cap (the 1500 ms gap).
With 3 % recovery the push hits the 1.03 cap and the error loop runs out of
headroom (more catch-up); 2 % lengthens the p95 without lowering the dropout.

- Real app, SD, 5 min: worse network than in earlier tests (`net max_gap_ms`
  p50 312, p95 913, max 1558).
  - 1.19 % dropout and 0 ms dropped.
  - 11 silences: 640 ms fully absorbed; 1003 and 933 ms capped at 800 ms (the
    excess went through catch-up).
  - A/V p50/p95 9/19 ms; `age_ms` p50 463, p95 1050. `elastic_ms` > 0 in 28 of
    59 windows.
  - Every delay returned to 0 in ~30 s at rate ~1.028, with no new dropouts
    (except a second gap at 260 s).
  - Not comparable 1:1 with earlier tests, because the network is not the
    same; the clean comparison is the simulator one.
- Caveat: if the excess over the cap triggers catch-up, WSOLA stays active
  for the whole recovery (1.03 with preserved pitch) and `catchup_pct` shows
  ~100 even though the rate is ~1.03. Without the excess, recovery goes through
  micro-resampling (2.5 % pitch, ~0.4 semitones).
- What it does not solve: the silence of the gap itself (`gap - queue`). Only
  a larger buffer reduces it, and elastic latency provides one temporarily
  after each gap (gaps in a row cut less). Cost: more latency for ~30 s after
  each large gap.

## Recorded bugs and decisions

- `swr_convert_frame`: the real samples from `output.samples()` are used and
  no +256 padding is assumed; in tests 1024 AAC samples @8k gave ~5645 frames
  @44.1k (128 ms).
- Video backpressure: `video_tx` went from 64 with `send_timeout` to 4 with
  `try_send`, so a slow decoder does not block the network thread or group
  audio into artificial bursts. `frame_tx` stays bounded to 8.
- Video does not freeze: if audio has not started/fails, the last frame is
  shown.
- `ureq` was built without TLS (`default-features=false, features=["gzip"]`):
  the app only speaks local HTTP. It avoids `rustls/ring` and the broken link
  seen when packaging on Arch; it also speeds up the build.
- Auditable clock/target: a log every 5 s with `target_ms`, `queue_ms`,
  `ema_ms`, `err_ms`, `underrun_delta_ms`, `dropped_delta_ms`, `catchup_pct`;
  network with `net: max_gap_ms`.

## Pending / next experiments

- Measure the network with the host on Ethernet or the camera closer to the
  AP; compare `net max_gap_ms` under the same conditions.
- Instrument the underrun reason: empty queue, `wait_ahead`, WSOLA lookahead,
  catch-up floor. Today `underrun_frames` groups every silence.
- Evaluate whether a lower target cap (e.g. 400 ms) is worth it so latency is
  not doubled when the network cannot guarantee continuity.
- 30 min HD/SD test with controlled interruptions and reconnection.
- Listening validation of WSOLA on voice/music and spectrogram; continuity/
  RMS/pitch tests.
- Windows and Android: same `cam-core`; per-platform packaging and shared
  stable tags; see `docs/RELEASING.md`.
