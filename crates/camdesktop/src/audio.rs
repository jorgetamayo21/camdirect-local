use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{OutputCallbackInfo, SampleFormat, Stream, StreamConfig};

const TARGET_US: i64 = 120_000;
const INITIAL_JITTER_US: i64 = 200_000;
const MAX_JITTER_US: i64 = 350_000;
const JITTER_HEADROOM_US: i64 = 220_000;
const JITTER_ADAPT_STEP_US: i64 = 15_000;
const JITTER_ADAPT_COOLDOWN_CALLBACKS: u64 = 20;
const JITTER_ADAPT_BUDGET_US: i64 = 25_000;
const MAX_QUEUE_US: i64 = 2_000_000;
const SEEK_BEHIND_US: i64 = 180_000;
const REANCHOR_AHEAD_US: i64 = 180_000;
const STEP_TIME_CONSTANT_US: f64 = 500_000.0;
const MAX_STEP_DEVIATION: f64 = 0.05;
const STEP_SMOOTHING: f64 = 0.2;
const FADE_FRAMES: u32 = 192;

#[derive(Debug, Clone, Copy)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct AudioStats {
    pub queue_ms: f64,
    pub target_ms: f64,
    pub underrun_frames: u64,
    pub dropped_frames: u64,
    pub step: f64,
    pub device_delay_ms: f64,
    pub seeks: u64,
    pub reanchors: u64,
    pub queue_ema_ms: f64,
    pub last_error_us: i64,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    pts_us: i64,
}

#[derive(Debug, Clone, Copy)]
struct Anchor {
    wall: Instant,
    pts_us: i64,
}

struct AudioState {
    frames: VecDeque<[f32; 2]>,
    spans: VecDeque<Span>,
    front_index: u64,
    anchor: Option<Anchor>,
    read_pos: f64,
    step: f64,
    fade_remaining: u32,
    underrun_frames: u64,
    dropped_frames: u64,
    seeks: u64,
    reanchors: u64,
    empty_since: Option<Instant>,
    callbacks: u64,
    queue_ema_ms: f64,
    last_error_us: i64,
    jitter_target_us: i64,
    last_adapt_callback: u64,
    underrun_budget_frames: u64,
    device_delay_us: i64,
}

impl AudioState {
    fn new() -> Self {
        Self {
            frames: VecDeque::new(),
            spans: VecDeque::new(),
            front_index: 0,
            anchor: None,
            read_pos: 0.0,
            step: 1.0,
            fade_remaining: 0,
            underrun_frames: 0,
            dropped_frames: 0,
            seeks: 0,
            reanchors: 0,
            empty_since: None,
            callbacks: 0,
            queue_ema_ms: INITIAL_JITTER_US as f64 / 1000.0,
            last_error_us: 0,
            jitter_target_us: INITIAL_JITTER_US,
            last_adapt_callback: 0,
            underrun_budget_frames: 0,
            device_delay_us: 0,
        }
    }

    fn reset(&mut self) {
        self.frames.clear();
        self.spans.clear();
        self.front_index = 0;
        self.anchor = None;
        self.read_pos = 0.0;
        self.step = 1.0;
        self.fade_remaining = 0;
        self.empty_since = None;
        self.jitter_target_us = INITIAL_JITTER_US;
        self.queue_ema_ms = INITIAL_JITTER_US as f64 / 1000.0;
        self.last_adapt_callback = 0;
        self.underrun_budget_frames = 0;
    }

    fn clear_media(&mut self) {
        self.frames.clear();
        self.spans.clear();
        self.front_index = 0;
        self.anchor = None;
        self.read_pos = 0.0;
        self.step = 1.0;
        self.empty_since = None;
    }

    fn prune_spans(&mut self) {
        while self
            .spans
            .front()
            .is_some_and(|span| span.end <= self.front_index)
        {
            self.spans.pop_front();
        }
    }

    fn front_pts_us(&mut self, sample_rate: u32) -> Option<i64> {
        self.prune_spans();
        let span = self.spans.front()?;
        let offset = self.front_index.saturating_sub(span.start);
        Some(
            span.pts_us
                .saturating_add(frames_to_us(offset, sample_rate)),
        )
    }

    fn queue_duration_us(&self, sample_rate: u32) -> i64 {
        frames_to_us(self.frames.len() as u64, sample_rate)
    }

    fn advance_frames(&mut self, count: usize) {
        let count = count.min(self.frames.len());
        if count == 0 {
            return;
        }
        self.frames.drain(..count);
        self.front_index = self.front_index.saturating_add(count as u64);
        self.read_pos = (self.read_pos - count as f64).max(0.0);
        self.prune_spans();
    }

    fn trim_to_frames(&mut self, target_frames: usize, sample_rate: u32) {
        let duration = self.queue_duration_us(sample_rate);
        let target_us = frames_to_us(target_frames as u64, sample_rate);
        if duration <= target_us {
            return;
        }
        let excess_us = duration - target_us;
        let drop = us_to_frames(excess_us, sample_rate).min(self.frames.len());
        if drop > 0 {
            self.advance_frames(drop);
            self.dropped_frames = self.dropped_frames.saturating_add(drop as u64);
            self.fade_remaining = FADE_FRAMES;
        }
    }

    fn append_chunk(&mut self, pts_us: i64, samples: &[f32], sample_rate: u32, channels: u16) {
        let channel_count = usize::from(channels).max(1);
        let frame_count = samples.len() / channel_count;
        if frame_count == 0 {
            return;
        }
        if let Some(back) = self.spans.back() {
            let expected_end = back
                .pts_us
                .saturating_add(frames_to_us(back.end - back.start, sample_rate));
            if pts_us.saturating_add(200_000) < expected_end
                || pts_us > expected_end.saturating_add(2_000_000)
            {
                self.clear_media();
                self.fade_remaining = FADE_FRAMES;
            }
        }
        let start = self.front_index.saturating_add(self.frames.len() as u64);
        for frame in samples.chunks_exact(channel_count) {
            if channel_count == 1 {
                let sample = frame[0];
                self.frames.push_back([sample, sample]);
            } else {
                self.frames.push_back([frame[0], frame[1]]);
            }
        }
        self.spans.push_back(Span {
            start,
            end: start + frame_count as u64,
            pts_us,
        });
    }

    fn next_step(&self, error_us: i64, queue_ms: f64) -> f64 {
        let pts_term = -error_us as f64 / STEP_TIME_CONSTANT_US;
        let queue_term = (queue_ms - TARGET_US as f64 / 1000.0) / 1000.0;
        let desired =
            (1.0 + pts_term + queue_term).clamp(1.0 - MAX_STEP_DEVIATION, 1.0 + MAX_STEP_DEVIATION);
        self.step + (desired - self.step) * STEP_SMOOTHING
    }

    fn render(
        &mut self,
        out: &mut [f32],
        playback_wall: Instant,
        device_delay: Duration,
        sample_rate: u32,
        channels: u16,
    ) {
        let channel_count = usize::from(channels).max(1);
        let requested_frames = out.len() / channel_count;
        if requested_frames == 0 {
            return;
        }
        self.device_delay_us = device_delay.as_micros().min(i64::MAX as u128) as i64;
        self.callbacks = self.callbacks.saturating_add(1);
        let queue_us = self.queue_duration_us(sample_rate);
        let queue_ms = queue_us as f64 / 1000.0;
        self.queue_ema_ms += (queue_ms - self.queue_ema_ms) * 0.05;
        let trim_trigger = self.jitter_target_us + JITTER_HEADROOM_US;
        if queue_us > trim_trigger || queue_us > MAX_QUEUE_US {
            let target_frames = us_to_frames(self.jitter_target_us, sample_rate);
            self.trim_to_frames(target_frames, sample_rate);
        }

        if self.anchor.is_none() {
            if self.frames.len() < 2 || self.queue_duration_us(sample_rate) < TARGET_US {
                out.fill(0.0);
                return;
            }
            let Some(front) = self.front_pts_us(sample_rate) else {
                out.fill(0.0);
                return;
            };
            self.anchor = Some(Anchor {
                wall: playback_wall,
                pts_us: front,
            });
            self.read_pos = 0.0;
            self.step = 1.0;
            self.fade_remaining = FADE_FRAMES;
        }

        if self.frames.len() < 2 {
            if self.empty_since.is_none() {
                self.empty_since = Some(playback_wall);
            }
        } else if let Some(since) = self.empty_since.take()
            && playback_wall.saturating_duration_since(since) >= Duration::from_millis(250)
            && let Some(front) = self.front_pts_us(sample_rate)
        {
            self.anchor = Some(Anchor {
                wall: playback_wall,
                pts_us: front,
            });
            self.read_pos = 0.0;
            self.step = 1.0;
            self.fade_remaining = FADE_FRAMES;
            self.reanchors = self.reanchors.saturating_add(1);
            self.queue_ema_ms = self.jitter_target_us as f64 / 1000.0;
        }

        let anchor = self.anchor.expect("anchor");
        let elapsed_us = playback_wall
            .saturating_duration_since(anchor.wall)
            .as_micros()
            .min(i64::MAX as u128) as i64;
        let desired_pts = anchor.pts_us.saturating_add(elapsed_us);
        let Some(mut front) = self.front_pts_us(sample_rate) else {
            if let Some(anchor) = self.anchor.as_mut() {
                anchor.wall +=
                    Duration::from_secs_f64(requested_frames as f64 / sample_rate.max(1) as f64);
            }
            out.fill(0.0);
            return;
        };
        let mut error = front.saturating_sub(desired_pts);

        if error < -SEEK_BEHIND_US {
            let drop = us_to_frames(error.saturating_neg(), sample_rate);
            let drop = drop.min(self.frames.len().saturating_sub(2));
            if drop > 0 {
                self.advance_frames(drop);
                self.dropped_frames = self.dropped_frames.saturating_add(drop as u64);
                self.fade_remaining = FADE_FRAMES;
                self.seeks = self.seeks.saturating_add(1);
                if let Some(new_front) = self.front_pts_us(sample_rate) {
                    front = new_front;
                    error = front.saturating_sub(desired_pts);
                }
            }
        } else if error > REANCHOR_AHEAD_US {
            self.anchor = Some(Anchor {
                wall: playback_wall,
                pts_us: front,
            });
            self.read_pos = 0.0;
            self.step = 1.0;
            self.fade_remaining = FADE_FRAMES;
            self.reanchors = self.reanchors.saturating_add(1);
            error = 0;
        }

        let ema_ms = self.queue_ema_ms;
        self.last_error_us = error;
        self.step = self.next_step(error, ema_ms);
        let mut written_frames = 0usize;
        let mut underrun = false;
        for index in 0..requested_frames {
            let pos = self.read_pos;
            let frame_index = pos.floor() as usize;
            let fraction = (pos - frame_index as f64) as f32;
            if frame_index + 1 >= self.frames.len() {
                underrun = true;
                break;
            }
            let first = self.frames[frame_index];
            let second = self.frames[frame_index + 1];
            let mut left = first[0] + (second[0] - first[0]) * fraction;
            let mut right = first[1] + (second[1] - first[1]) * fraction;
            if self.fade_remaining > 0 {
                let gain = 1.0 - self.fade_remaining as f32 / FADE_FRAMES as f32;
                left *= gain;
                right *= gain;
                self.fade_remaining -= 1;
            }
            let base = index * channel_count;
            if channel_count == 1 {
                out[base] = left;
            } else {
                out[base] = left;
                out[base + 1] = right;
            }
            self.read_pos += self.step;
            written_frames += 1;
        }
        if underrun {
            for value in &mut out[written_frames * channel_count..] {
                *value = 0.0;
            }
            let fade_out = written_frames.min(FADE_FRAMES as usize);
            for offset in 0..fade_out {
                let index = written_frames - fade_out + offset;
                let gain = offset as f32 / fade_out.max(1) as f32;
                let base = index * channel_count;
                if channel_count == 1 {
                    out[base] *= gain;
                } else {
                    out[base] *= gain;
                    out[base + 1] *= gain;
                }
            }
            let silent_frames = requested_frames - written_frames;
            self.underrun_frames = self.underrun_frames.saturating_add(silent_frames as u64);
            self.underrun_budget_frames = self
                .underrun_budget_frames
                .saturating_add(silent_frames as u64);
            if self.callbacks.saturating_sub(self.last_adapt_callback)
                >= JITTER_ADAPT_COOLDOWN_CALLBACKS
            {
                let budget_needed = us_to_frames(JITTER_ADAPT_BUDGET_US, sample_rate).max(1) as u64;
                while self.underrun_budget_frames >= budget_needed
                    && self.jitter_target_us < MAX_JITTER_US
                {
                    self.underrun_budget_frames -= budget_needed;
                    self.jitter_target_us =
                        (self.jitter_target_us + JITTER_ADAPT_STEP_US).min(MAX_JITTER_US);
                }
                self.last_adapt_callback = self.callbacks;
            }
            if let Some(anchor) = self.anchor.as_mut() {
                anchor.wall +=
                    Duration::from_secs_f64(silent_frames as f64 / sample_rate.max(1) as f64);
            }
            self.fade_remaining = FADE_FRAMES;
            if self.empty_since.is_none() {
                self.empty_since = Some(playback_wall);
            }
        }
        let consume = self.read_pos.floor() as usize;
        if consume > 0 {
            self.advance_frames(consume);
        }
        if underrun && self.frames.len() < 2 {
            let leftover = self.frames.len();
            if leftover > 0 {
                self.advance_frames(leftover);
            }
            self.read_pos = 0.0;
        }
    }

    fn stats(&mut self, sample_rate: u32, _now: Instant) -> AudioStats {
        AudioStats {
            queue_ms: self.queue_duration_us(sample_rate) as f64 / 1000.0,
            target_ms: self.jitter_target_us as f64 / 1000.0,
            underrun_frames: self.underrun_frames,
            dropped_frames: self.dropped_frames,
            step: self.step,
            device_delay_ms: self.device_delay_us as f64 / 1000.0,
            seeks: self.seeks,
            reanchors: self.reanchors,
            queue_ema_ms: self.queue_ema_ms,
            last_error_us: self.last_error_us,
        }
    }
}

fn frames_to_us(frames: u64, sample_rate: u32) -> i64 {
    if sample_rate == 0 {
        return 0;
    }
    (i128::from(frames) * 1_000_000 / i128::from(sample_rate)) as i64
}

fn us_to_frames(us: i64, sample_rate: u32) -> usize {
    if us <= 0 || sample_rate == 0 {
        return 0;
    }
    (i128::from(us) * i128::from(sample_rate) / 1_000_000) as usize
}

#[derive(Clone)]
pub struct AudioSink {
    state: Arc<Mutex<AudioState>>,
    format: AudioFormat,
}

impl AudioSink {
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub fn reset(&self) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.reset();
    }

    pub fn push(&self, pts_us: i64, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.append_chunk(
            pts_us,
            samples,
            self.format.sample_rate,
            self.format.channels,
        );
    }

    pub fn audible_pts_us(&self, now: Instant) -> Option<i64> {
        let state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.anchor.map(|anchor| {
            let elapsed = now
                .saturating_duration_since(anchor.wall)
                .as_micros()
                .min(i64::MAX as u128) as i64;
            anchor.pts_us.saturating_add(elapsed)
        })
    }

    pub fn stats(&self) -> AudioStats {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.stats(self.format.sample_rate, Instant::now())
    }

    fn render(&self, out: &mut [f32], playback_wall: Instant, device_delay: Duration) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.render(
            out,
            playback_wall,
            device_delay,
            self.format.sample_rate,
            self.format.channels,
        );
    }
}

pub struct AudioOutput {
    pub sink: AudioSink,
    _stream: Stream,
}

impl AudioOutput {
    pub fn new(device_name: Option<&str>) -> Result<Self> {
        let host = cpal::default_host();
        let device = match device_name {
            Some(name) => host
                .output_devices()
                .context("listar dispositivos de audio")?
                .find(|device| device.name().ok().as_deref() == Some(name))
                .with_context(|| format!("dispositivo de audio no encontrado: {name}"))?,
            None => host
                .default_output_device()
                .context("sin dispositivo de audio por defecto")?,
        };
        let supported = device
            .default_output_config()
            .context("sin configuración de audio por defecto")?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.config();
        let channels = config.channels;
        if channels == 0 || channels > 2 {
            bail!("canales de audio no soportados: {channels}");
        }
        let sample_rate = config.sample_rate.0;
        let sink = AudioSink {
            state: Arc::new(Mutex::new(AudioState::new())),
            format: AudioFormat {
                sample_rate,
                channels,
            },
        };
        let error_callback = |err| eprintln!("audio: {err}");
        let stream = match sample_format {
            SampleFormat::F32 => {
                let sink = sink.clone();
                let mut scratch = Vec::new();
                device.build_output_stream(
                    &config,
                    move |data: &mut [f32], info: &OutputCallbackInfo| {
                        let (playback_wall, delay) = callback_playback_wall(info);
                        scratch.resize(data.len(), 0.0);
                        sink.render(&mut scratch, playback_wall, delay);
                        data.copy_from_slice(&scratch);
                    },
                    error_callback,
                    None,
                )?
            }
            SampleFormat::I16 => {
                let sink = sink.clone();
                let mut scratch = Vec::new();
                device.build_output_stream(
                    &config,
                    move |data: &mut [i16], info: &OutputCallbackInfo| {
                        let (playback_wall, delay) = callback_playback_wall(info);
                        scratch.resize(data.len(), 0.0);
                        sink.render(&mut scratch, playback_wall, delay);
                        for (target, sample) in data.iter_mut().zip(scratch.iter()) {
                            *target = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
                        }
                    },
                    error_callback,
                    None,
                )?
            }
            SampleFormat::U16 => {
                let sink = sink.clone();
                let mut scratch = Vec::new();
                device.build_output_stream(
                    &config,
                    move |data: &mut [u16], info: &OutputCallbackInfo| {
                        let (playback_wall, delay) = callback_playback_wall(info);
                        scratch.resize(data.len(), 0.0);
                        sink.render(&mut scratch, playback_wall, delay);
                        for (target, sample) in data.iter_mut().zip(scratch.iter()) {
                            let value = sample.clamp(-1.0, 1.0) * 0.5 + 0.5;
                            *target = (value * f32::from(u16::MAX)) as u16;
                        }
                    },
                    error_callback,
                    None,
                )?
            }
            other => bail!("formato de audio no soportado: {other:?}"),
        };
        stream.play().context("iniciar audio")?;
        Ok(Self {
            sink,
            _stream: stream,
        })
    }
}

fn callback_playback_wall(info: &OutputCallbackInfo) -> (Instant, Duration) {
    let timestamp = info.timestamp();
    let delay = timestamp
        .playback
        .duration_since(&timestamp.callback)
        .unwrap_or(Duration::ZERO);
    (Instant::now() + delay, delay)
}

pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    match host.output_devices() {
        Ok(devices) => devices.filter_map(|device| device.name().ok()).collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_sink(sample_rate: u32, channels: u16) -> AudioSink {
        AudioSink {
            state: Arc::new(Mutex::new(AudioState::new())),
            format: AudioFormat {
                sample_rate,
                channels,
            },
        }
    }

    fn tone(frames: usize, channels: u16, seed: f32) -> Vec<f32> {
        (0..frames * usize::from(channels))
            .map(|index| ((index as f32 + seed) * 0.001).sin())
            .collect()
    }

    #[test]
    fn waits_for_target_before_starting() {
        let sink = test_sink(1000, 1);
        sink.push(0, &tone(60, 1, 0.0));
        let mut out = vec![1.0; 10];
        sink.render(&mut out, Instant::now(), Duration::ZERO);
        assert!(out.iter().all(|sample| *sample == 0.0));
        sink.push(60_000, &tone(100, 1, 60.0));
        let mut out = vec![1.0; 10];
        sink.render(&mut out, Instant::now(), Duration::ZERO);
        assert!(out.iter().any(|sample| *sample != 0.0));
        let stats = sink.stats();
        assert!(stats.queue_ms <= 160.0);
    }

    #[test]
    fn steady_realtime_keeps_queue_bounded() {
        let sink = test_sink(1000, 1);
        let start = Instant::now();
        let mut pts = 0_i64;
        let mut next_push = 0_u64;
        let mut out = vec![0.0; 10];
        for tick in 0..200_u64 {
            let now = start + Duration::from_millis(tick * 10);
            while next_push <= tick * 10 {
                sink.push(pts, &tone(128, 1, next_push as f32));
                pts += 128_000;
                next_push += 128;
            }
            sink.render(
                &mut out,
                now + Duration::from_millis(5),
                Duration::from_millis(5),
            );
            let stats = sink.stats();
            assert!(stats.queue_ms <= 180.0, "queue {}", stats.queue_ms);
        }
        let stats = sink.stats();
        assert!(
            stats.underrun_frames < 40,
            "underruns {}",
            stats.underrun_frames
        );
        assert!(stats.dropped_frames < 40, "drops {}", stats.dropped_frames);
    }

    #[test]
    fn source_surplus_is_absorbed_without_large_backlog() {
        let sink = test_sink(1000, 1);
        let start = Instant::now();
        let mut pts = 0_i64;
        let mut next_push = 0_u64;
        let mut out = vec![0.0; 10];
        for tick in 0..300_u64 {
            let now = start + Duration::from_millis(tick * 10);
            while next_push <= tick * 10 {
                sink.push(pts, &tone(136, 1, next_push as f32));
                pts += 128_000;
                next_push += 128;
            }
            sink.render(
                &mut out,
                now + Duration::from_millis(5),
                Duration::from_millis(5),
            );
        }
        let stats = sink.stats();
        assert!(stats.queue_ms <= 180.0, "queue {}", stats.queue_ms);
        assert!(stats.step > 1.0, "step {}", stats.step);
        assert!(
            stats.underrun_frames < 40,
            "underruns {}",
            stats.underrun_frames
        );
    }

    #[test]
    fn device_drift_is_absorbed_by_small_rate_adjustment() {
        let sink = test_sink(1000, 1);
        let start = Instant::now();
        let mut pts = 0_i64;
        let mut next_push = 0_u64;
        let mut out = vec![0.0; 10];
        for tick in 0..500_u64 {
            let now = start + Duration::from_millis(tick * 10);
            while next_push <= tick * 10 {
                sink.push(pts, &tone(128, 1, next_push as f32));
                pts += 128_000;
                next_push += 128;
            }
            sink.render(
                &mut out,
                now + Duration::from_millis(5),
                Duration::from_millis(5),
            );
        }
        let stats = sink.stats();
        assert!((stats.step - 1.0).abs() <= MAX_STEP_DEVIATION + 1e-6);
        assert!(stats.queue_ms <= 180.0);
    }

    #[test]
    fn reset_flushes_audio_and_clock() {
        let sink = test_sink(1000, 1);
        let start = Instant::now();
        sink.push(0, &tone(300, 1, 0.0));
        let mut out = vec![0.0; 10];
        sink.render(&mut out, start, Duration::ZERO);
        assert!(
            sink.audible_pts_us(start + Duration::from_millis(10))
                .is_some()
        );
        sink.reset();
        assert!(
            sink.audible_pts_us(start + Duration::from_millis(10))
                .is_none()
        );
        assert_eq!(sink.stats().queue_ms, 0.0);
    }

    #[test]
    fn long_stall_reanchors_without_dropping_audio() {
        let sink = test_sink(1000, 1);
        let start = Instant::now();
        sink.push(0, &tone(200, 1, 0.0));
        let mut out = vec![0.0; 10];
        for tick in 0..20_u64 {
            sink.render(
                &mut out,
                start + Duration::from_millis(tick * 10),
                Duration::ZERO,
            );
        }
        for tick in 20..80_u64 {
            sink.render(
                &mut out,
                start + Duration::from_millis(tick * 10),
                Duration::ZERO,
            );
        }
        sink.push(1_000_000, &tone(200, 1, 1000.0));
        sink.render(&mut out, start + Duration::from_millis(800), Duration::ZERO);
        let stats = sink.stats();
        assert!(stats.reanchors > 0);
        assert_eq!(stats.seeks, 0);
        let audible = sink
            .audible_pts_us(start + Duration::from_millis(805))
            .expect("audible");
        assert!(audible >= 1_000_000, "audible {audible}");
    }

    #[test]
    fn stereo_output_interleaves_channels() {
        let sink = test_sink(1000, 2);
        let start = Instant::now();
        sink.push(0, &tone(300, 2, 0.0));
        let mut out = vec![0.0; 40];
        sink.render(&mut out, start, Duration::ZERO);
        assert_eq!(out.len(), 40);
        assert!(
            out.as_chunks::<2>()
                .0
                .iter()
                .any(|frame| frame[0] != frame[1])
        );
    }
}
