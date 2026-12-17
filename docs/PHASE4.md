# Phase 4 — HD stability

Date: 2026-12-13 (updated 2026-12-14)

## Goal

Keep HD from freezing when the connection drops or stops receiving media.

## Implemented

- Media watchdog: if no video/audio arrives within 4 s, reconnect.
- Automatic Main → Substream fallback:
  - After 2 consecutive attempts without media on `/livestream/11`.
  - Switches to `/livestream/12` in memory and shows “Main stream unstable:
    using Substream”.
  - The change is not persisted; Main can be selected again from the bar.
- Clean pipeline shutdown:
  - `Pipeline::shutdown` sets stop and joins the threads.
  - The old connection is closed before opening another.
- Live timeline shared with video:
  - `LiveTimeline` in `cam-core` extrapolates the PTS of the last video packet.
  - Audio aims at `live_pts - target ms`, adaptive: base 300 ms (320 ms
    jitter, 20 ms offset), rises up to 550 ms on underruns and comes down
    slowly after 120 s of stability. Video follows the same target.
  - Video is picked by PTS against the same visible timeline.
- Audio with catch-up and WSOLA:
  - PCM queue with PTS; no ratcheted adaptive target and no seconds-long
    `trim_to_frames`.
  - Small drift: ±3 % micro-resampling.
  - Delay > 50 ms: catch-up; smooth speed-up to 1.25× with WSOLA (preserves
    pitch) in `stretch.rs`.
  - Catch-up is suspended if the buffer drops below 65 % of the target or
    after an underrun (15-callback cooldown).
  - Exit with hysteresis when the skew returns to ~15 ms; back to 1.0×.
  - Audio expired by PTS is only dropped if the delay exceeds 650 ms; with a
    fade.
  - Real audible clock through cpal's `OutputCallbackInfo::playback`;
    underruns/silences count for the metrics.
- Synchronized video:
  - The UI picks the frame whose PTS matches the audible audio (±20 ms).
  - If audio has not started yet or fails, it uses the last available frame:
    no freezing.
  - `frame_tx` bounded to 4 with `try_send` so the network is never blocked by
    video.
- New logs:
  - `net: audio_packets=… max_gap_ms=…` every 5 s
  - `stream: no data, reconnecting`
  - `stream: Main stream unstable, switching to Substream`
  - `audio: chunks=… queue_ms=… target_ms=… ema_ms=… err_ms=… underrun_delta_ms=… dropped_delta_ms=… startup_dropped_ms=… dropped_total_ms=… rate=… catchup=… catchup_pct=… device_ms=… seeks=…`
  - `display: fps=… age_ms=… queue=… av_skew_ms=…`

## Verified

- `./scripts/check.sh`: fmt, clippy `-D warnings`, audio tests (preload, real
  time, catch-up, source excess with WSOLA, stall, reset, stereo, target
  adaptation) and WSOLA.
- Stable A/V sync in tests: `|av_skew_ms|` median ~11–13 ms, p95 ~18–19 ms.
- `v0.1.0` (fixed 200 ms target): 5 min gave ~5.2 % underrun, ~1.2 s of
  startup drops, 2 seeks, `age_ms` ~50–340 ms.
- `0.1.1-dev` pre-adaptive (fixed 300 ms target): 5 min gave 15.57 s of
  underrun (5.26 %), 4.75 s dropped, 8 seeks, `age_ms` median 257 ms.
- `0.1.1-dev` adaptive (target 300→550 ms): 5 min gave 14.06 s of underrun
  (4.76 %), 3.70 s dropped, 0.60 s startup_dropped, 5 seeks, `age_ms` median
  490 ms, p95 567 ms.
- Live network diagnostics: `net max_gap_ms` median 365 ms, p95 972 ms, max
  1638 ms; the worst underruns line up with 1.4–1.6 s gaps.
- Conclusion: queue/WSOLA management works and keeps sync, but bursty delivery
  from the camera/WiFi dominates continuity. The adaptive buffer at 550 ms is
  not enough for gaps >1 s and raises latency too much.
- Full detail of experiments, measurements and decisions in `docs/AUDIO.md`.
- Generation changes/reconnections clear the queue, timeline, decoder and audio
  clock.

## Earlier evidence

In the previous test, at 21:30:30 the connection counter fell from 11 MB to
133 bytes. The new connection received only the header and no media. That
explains the freeze.

## Pending

- Measure the network with the same machine over Ethernet / with the camera
  near the AP; compare `net max_gap_ms`.
- Instrument the underrun reason (`queue_empty`, `wait_ahead`, WSOLA
  lookahead, catch-up floor).
- Decide the target/latency cap (evaluate a ~400 ms cap) after the network
  test.
- 30-minute HD/SD test with controlled interruptions and reconnection.
- Listening validation of WSOLA (voice/music, pitch/artifacts).
- Reduce PTZ latency and show command feedback.
- Decide whether to persist the fallback according to user preference.
- `0.1.1` is not published: commits `704ef8a` and `18abaa1` are on `main`
  pending evaluation/release.
