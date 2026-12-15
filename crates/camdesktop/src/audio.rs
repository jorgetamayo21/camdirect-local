use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cam_core::clock::LiveTimeline;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{OutputCallbackInfo, SampleFormat, Stream, StreamConfig};

use crate::stretch::{find_best_offset, hop_frames, overlap_block, search_frames};

const AUDIO_JITTER_US: i64 = 320_000;
const AUDIO_MAX_JITTER_US: i64 = 570_000;
const LIVE_AUDIO_OFFSET_US: i64 = 20_000;
const START_PREFILL_US: i64 = 40_000;
const ADAPT_WINDOW: Duration = Duration::from_secs(5);
const ADAPT_UNDERRUN_THRESHOLD_US: i64 = 30_000;
const ADAPT_UP_STEP_US: i64 = 30_000;
const ADAPT_UP_BIG_STEP_US: i64 = 60_000;
const ADAPT_BIG_UNDERRUN_US: i64 = 200_000;
const ADAPT_DOWN_STEP_US: i64 = 10_000;
const ADAPT_DECAY_WINDOWS: u32 = 24;
const CATCHUP_FLOOR_PERCENT: i64 = 65;
const CATCHUP_COOLDOWN_CALLBACKS: u32 = 15;
const CATCHUP_ENTER_US: i64 = 50_000;
const CATCHUP_EXIT_US: i64 = 15_000;
const CATCHUP_MAX_RATE: f64 = 1.25;
const WSOLA_THRESHOLD: f64 = 1.03;
const MICRO_RESAMPLE_MAX: f64 = 0.03;
const HARD_STALE_US: i64 = 650_000;
const HARD_STALE_LEAVE_US: i64 = 50_000;
const WAIT_AHEAD_US: i64 = 80_000;
const RATE_SMOOTHING: f64 = 0.25;
const FADE_FRAMES: u32 = 192;
const MAX_PENDING_EVENTS: usize = 256;
const ELASTIC_MAX_US: i64 = 800_000;
const ELASTIC_RECOVER_RATIO: f64 = 0.025;

/// Qué hacer con el silencio de un hueco de red.
///
/// Con latencia elástica, cada tramo de silencio por falta de audio se suma
/// como atraso extra (hasta `elastic_max_us`): el audio retoma donde se cortó,
/// sin acelerar al 25 % ni descartar. Ese atraso se devuelve despacio,
/// reproduciendo un `recover_ratio` más rápido (micro-resampling).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GapPolicy {
    pub elastic_max_us: i64,
    pub recover_ratio: f64,
}

impl Default for GapPolicy {
    fn default() -> Self {
        Self {
            elastic_max_us: ELASTIC_MAX_US,
            recover_ratio: ELASTIC_RECOVER_RATIO,
        }
    }
}

impl GapPolicy {
    /// Latencia fija: el silencio no se absorbe (política hasta 0.1.1).
    pub fn fixed() -> Self {
        Self {
            elastic_max_us: 0,
            recover_ratio: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Motivo de un tramo de silencio emitido por el render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnderrunReason {
    /// La cola no tiene audio suficiente.
    Empty,
    /// Hay audio, pero su PTS va por delante del objetivo y se espera.
    WaitAhead,
    /// WSOLA no tiene lookahead suficiente para el siguiente bloque.
    Wsola,
}

impl UnderrunReason {
    fn name(self) -> &'static str {
        match self {
            UnderrunReason::Empty => "empty",
            UnderrunReason::WaitAhead => "wait",
            UnderrunReason::Wsola => "wsola",
        }
    }
}

/// Evento puntual del audio, para diagnosticar cortes en el log.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioEventKind {
    /// Tramo de silencio completo: duración, motivo del primer callback
    /// (`mixed` si cambió) y estado justo antes de empezar.
    Silence {
        duration_ms: f64,
        reason: &'static str,
        mixed: bool,
        queue_before_ms: f64,
        error_before_ms: f64,
        /// Parte del silencio absorbida como atraso elástico.
        absorbed_ms: f64,
    },
    /// El PTS del audio entrante saltó (`delta` respecto al esperado) y se
    /// vació la cola.
    PtsJump { delta_ms: f64, cleared_ms: f64 },
    /// Descarte de audio vencido por PTS.
    Drop {
        dropped_ms: f64,
        behind_ms: f64,
        startup: bool,
    },
    /// Cambio del target adaptativo de latencia.
    Target {
        from_ms: f64,
        to_ms: f64,
        underrun_ms: f64,
    },
    /// Reinicio del stream (reconexión).
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioEvent {
    /// Segundos desde que se creó el sink.
    pub at_s: f64,
    pub kind: AudioEventKind,
}

impl fmt::Display for AudioEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "t={:.2}s ", self.at_s)?;
        match self.kind {
            AudioEventKind::Silence {
                duration_ms,
                reason,
                mixed,
                queue_before_ms,
                error_before_ms,
                absorbed_ms,
            } => write!(
                f,
                "silencio {duration_ms:.0} ms ({reason}{}) cola_antes={queue_before_ms:.0} ms err_antes={error_before_ms:.0} ms absorbido={absorbed_ms:.0} ms",
                if mixed { "+otros" } else { "" }
            ),
            AudioEventKind::PtsJump {
                delta_ms,
                cleared_ms,
            } => write!(
                f,
                "salto_pts delta={delta_ms:+.0} ms cola_vaciada={cleared_ms:.0} ms"
            ),
            AudioEventKind::Drop {
                dropped_ms,
                behind_ms,
                startup,
            } => write!(
                f,
                "descarte {dropped_ms:.0} ms atraso={behind_ms:.0} ms{}",
                if startup { " (arranque)" } else { "" }
            ),
            AudioEventKind::Target {
                from_ms,
                to_ms,
                underrun_ms,
            } => write!(
                f,
                "target {from_ms:.0}->{to_ms:.0} ms (corte en ventana {underrun_ms:.0} ms)"
            ),
            AudioEventKind::Reset => write!(f, "reset del stream"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SilenceTrack {
    started_at: Instant,
    duration_us: i64,
    reason: UnderrunReason,
    mixed: bool,
    queue_before_us: i64,
    error_before_us: i64,
    absorbed_us: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct AudioStats {
    pub queue_ms: f64,
    pub target_ms: f64,
    pub underrun_frames: u64,
    pub underrun_empty_frames: u64,
    pub underrun_wait_frames: u64,
    pub underrun_wsola_frames: u64,
    pub dropped_frames: u64,
    pub startup_dropped_frames: u64,
    pub step: f64,
    pub device_delay_ms: f64,
    pub seeks: u64,
    pub queue_ema_ms: f64,
    pub last_error_us: i64,
    pub catchup: bool,
    pub callbacks: u64,
    pub catchup_callbacks: u64,
    /// Atraso elástico pendiente de recuperar.
    pub elastic_ms: f64,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    pts_us: i64,
}

struct AudioState {
    frames: VecDeque<[f32; 2]>,
    spans: VecDeque<Span>,
    front_index: u64,
    started: bool,
    playback_started_at: Option<Instant>,
    read_pos: f64,
    rate: f64,
    catch_up_active: bool,
    wsola_active: bool,
    wsola_primed: bool,
    stretch_out: VecDeque<[f32; 2]>,
    fade_remaining: u32,
    underrun_frames: u64,
    underrun_empty_frames: u64,
    underrun_wait_frames: u64,
    underrun_wsola_frames: u64,
    dropped_frames: u64,
    startup_dropped_frames: u64,
    seeks: u64,
    callbacks: u64,
    catchup_callbacks: u64,
    jitter_target_us: i64,
    adapt_window_start: Option<Instant>,
    window_underrun_base: u64,
    stable_windows: u32,
    catchup_cooldown: u32,
    queue_ema_ms: f64,
    last_error_us: i64,
    device_delay_us: i64,
    epoch: Instant,
    last_wall: Option<Instant>,
    callback_underrun: Option<UnderrunReason>,
    silence: Option<SilenceTrack>,
    events: VecDeque<AudioEvent>,
    events_lost: u64,
    policy: GapPolicy,
    elastic_us: i64,
}

impl AudioState {
    fn new() -> Self {
        Self {
            frames: VecDeque::new(),
            spans: VecDeque::new(),
            front_index: 0,
            started: false,
            playback_started_at: None,
            read_pos: 0.0,
            rate: 1.0,
            catch_up_active: false,
            wsola_active: false,
            wsola_primed: false,
            stretch_out: VecDeque::new(),
            fade_remaining: 0,
            underrun_frames: 0,
            underrun_empty_frames: 0,
            underrun_wait_frames: 0,
            underrun_wsola_frames: 0,
            dropped_frames: 0,
            startup_dropped_frames: 0,
            seeks: 0,
            callbacks: 0,
            catchup_callbacks: 0,
            jitter_target_us: AUDIO_JITTER_US,
            adapt_window_start: None,
            window_underrun_base: 0,
            stable_windows: 0,
            catchup_cooldown: 0,
            queue_ema_ms: 0.0,
            last_error_us: 0,
            device_delay_us: 0,
            epoch: Instant::now(),
            last_wall: None,
            callback_underrun: None,
            silence: None,
            events: VecDeque::new(),
            events_lost: 0,
            policy: GapPolicy::default(),
            elastic_us: 0,
        }
    }

    fn reset_stream(&mut self) {
        self.close_silence();
        self.silence = None;
        self.emit(AudioEventKind::Reset);
        self.frames.clear();
        self.spans.clear();
        self.front_index = 0;
        self.started = false;
        self.playback_started_at = None;
        self.read_pos = 0.0;
        self.rate = 1.0;
        self.catch_up_active = false;
        self.wsola_active = false;
        self.wsola_primed = false;
        self.stretch_out.clear();
        self.fade_remaining = 0;
        self.jitter_target_us = AUDIO_JITTER_US;
        self.adapt_window_start = None;
        self.window_underrun_base = self.underrun_frames;
        self.stable_windows = 0;
        self.catchup_cooldown = 0;
        self.queue_ema_ms = 0.0;
        self.last_error_us = 0;
        self.elastic_us = 0;
    }

    fn target_latency_us(&self) -> i64 {
        self.jitter_target_us
            .saturating_sub(LIVE_AUDIO_OFFSET_US)
            .max(0)
    }

    fn emit(&mut self, kind: AudioEventKind) {
        let at = self.last_wall.unwrap_or(self.epoch);
        if self.events.len() >= MAX_PENDING_EVENTS {
            self.events.pop_front();
            self.events_lost = self.events_lost.saturating_add(1);
        }
        self.events.push_back(AudioEvent {
            at_s: at.saturating_duration_since(self.epoch).as_secs_f64(),
            kind,
        });
    }

    /// Cierra el tramo de silencio abierto, si lo hay, y emite su evento.
    fn close_silence(&mut self) {
        let Some(track) = self.silence.take() else {
            return;
        };
        // Cortes de unas pocas muestras no son audibles: no ensucian el log.
        if track.duration_us < 1_000 {
            return;
        }
        let saved = self.last_wall;
        self.last_wall = Some(track.started_at);
        self.emit(AudioEventKind::Silence {
            duration_ms: track.duration_us as f64 / 1000.0,
            reason: track.reason.name(),
            mixed: track.mixed,
            queue_before_ms: track.queue_before_us as f64 / 1000.0,
            error_before_ms: track.error_before_us as f64 / 1000.0,
            absorbed_ms: track.absorbed_us as f64 / 1000.0,
        });
        self.last_wall = saved;
    }

    fn note_underrun(&mut self, frames: u64, reason: UnderrunReason) {
        if frames == 0 {
            return;
        }
        if self.callback_underrun.is_none() {
            self.callback_underrun = Some(reason);
        }
        self.underrun_frames = self.underrun_frames.saturating_add(frames);
        let counter = match reason {
            UnderrunReason::Empty => &mut self.underrun_empty_frames,
            UnderrunReason::WaitAhead => &mut self.underrun_wait_frames,
            UnderrunReason::Wsola => &mut self.underrun_wsola_frames,
        };
        *counter = counter.saturating_add(frames);
        self.catchup_cooldown = CATCHUP_COOLDOWN_CALLBACKS;
        self.catch_up_active = false;
    }

    fn maybe_adapt(&mut self, playback_wall: Instant, sample_rate: u32) {
        let Some(window_start) = self.adapt_window_start else {
            self.adapt_window_start = Some(playback_wall);
            self.window_underrun_base = self.underrun_frames;
            return;
        };
        if playback_wall.saturating_duration_since(window_start) < ADAPT_WINDOW {
            return;
        }
        let delta_frames = self
            .underrun_frames
            .saturating_sub(self.window_underrun_base);
        let underrun_us = frames_to_us(delta_frames, sample_rate);
        let before = self.target_latency_us();
        if underrun_us >= ADAPT_UNDERRUN_THRESHOLD_US {
            let step = if underrun_us >= ADAPT_BIG_UNDERRUN_US {
                ADAPT_UP_BIG_STEP_US
            } else {
                ADAPT_UP_STEP_US
            };
            self.jitter_target_us = (self.jitter_target_us + step).min(AUDIO_MAX_JITTER_US);
            self.stable_windows = 0;
        } else {
            self.stable_windows = self.stable_windows.saturating_add(1);
            if self.stable_windows >= ADAPT_DECAY_WINDOWS && self.jitter_target_us > AUDIO_JITTER_US
            {
                self.jitter_target_us =
                    (self.jitter_target_us - ADAPT_DOWN_STEP_US).max(AUDIO_JITTER_US);
                self.stable_windows = 0;
            }
        }
        self.adapt_window_start = Some(playback_wall);
        self.window_underrun_base = self.underrun_frames;
        let after = self.target_latency_us();
        if after != before {
            self.emit(AudioEventKind::Target {
                from_ms: before as f64 / 1000.0,
                to_ms: after as f64 / 1000.0,
                underrun_ms: underrun_us as f64 / 1000.0,
            });
        }
    }

    fn clear_media(&mut self) {
        self.frames.clear();
        self.spans.clear();
        self.front_index = 0;
        self.read_pos = 0.0;
        self.stretch_out.clear();
        self.wsola_primed = false;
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
                let cleared = self.queue_duration_us(sample_rate);
                self.emit(AudioEventKind::PtsJump {
                    delta_ms: pts_us.saturating_sub(expected_end) as f64 / 1000.0,
                    cleared_ms: cleared as f64 / 1000.0,
                });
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

    fn drop_stale(&mut self, desired_pts: i64, sample_rate: u32, startup: bool) -> Option<i64> {
        let front = self.front_pts_us(sample_rate)?;
        let behind = desired_pts.saturating_sub(front);
        if behind <= HARD_STALE_US {
            return Some(front);
        }
        let drop_us = behind.saturating_sub(HARD_STALE_LEAVE_US);
        let drop = us_to_frames(drop_us, sample_rate).min(self.frames.len().saturating_sub(2));
        if drop > 0 {
            self.emit(AudioEventKind::Drop {
                dropped_ms: frames_to_us(drop as u64, sample_rate) as f64 / 1000.0,
                behind_ms: behind as f64 / 1000.0,
                startup,
            });
            self.advance_frames(drop);
            if startup {
                self.startup_dropped_frames =
                    self.startup_dropped_frames.saturating_add(drop as u64);
            } else {
                self.dropped_frames = self.dropped_frames.saturating_add(drop as u64);
                self.seeks = self.seeks.saturating_add(1);
            }
            self.fade_remaining = FADE_FRAMES;
            self.stretch_out.clear();
            self.wsola_active = false;
            self.wsola_primed = false;
            self.rate = 1.0;
            self.catch_up_active = false;
        }
        self.front_pts_us(sample_rate)
    }

    fn next_rate(&self, error_us: i64) -> f64 {
        if self.catch_up_active {
            let extra = (-error_us as f64 - CATCHUP_EXIT_US as f64).max(0.0);
            (1.0 + extra / 350_000.0).clamp(1.02, CATCHUP_MAX_RATE)
        } else {
            (1.0 - error_us as f64 / 2_000_000.0)
                .clamp(1.0 - MICRO_RESAMPLE_MAX, 1.0 + MICRO_RESAMPLE_MAX)
        }
    }

    fn enter_wsola(&mut self) {
        self.wsola_active = true;
        self.wsola_primed = false;
        self.stretch_out.clear();
        self.read_pos = 0.0;
        self.fade_remaining = FADE_FRAMES;
    }

    fn push_wsola_block(&mut self, sample_rate: u32) -> bool {
        let hop = hop_frames(sample_rate);
        let search = search_frames(sample_rate);
        if !self.wsola_primed {
            if self.frames.len() < hop {
                return false;
            }
            self.stretch_out
                .extend(self.frames.iter().take(hop).copied());
            self.wsola_primed = true;
            return true;
        }
        let desired = (hop as f64 * self.rate).round().max(1.0) as usize;
        let delta = desired.saturating_sub(hop);
        if delta == 0 {
            return false;
        }
        let search = search.min((delta / 2).max(1)).max(1);
        let start = desired.saturating_sub(search);
        let max_offset = 2 * search;
        let required = (start + max_offset + hop).max(hop * 2);
        if self.frames.len() < required {
            return false;
        }
        let reference: Vec<[f32; 2]> = self.frames.iter().skip(hop).take(hop).copied().collect();
        let candidates: Vec<[f32; 2]> = self
            .frames
            .iter()
            .skip(start)
            .take(max_offset + hop)
            .copied()
            .collect();
        let offset = find_best_offset(&reference, &candidates, hop, max_offset);
        let current_rel = start + offset;
        let current: Vec<[f32; 2]> = self
            .frames
            .iter()
            .skip(current_rel)
            .take(hop)
            .copied()
            .collect();
        let block = overlap_block(&reference, &current, hop);
        self.stretch_out.extend(block);
        self.advance_frames(current_rel);
        true
    }

    fn render_wsola(
        &mut self,
        out: &mut [f32],
        requested_frames: usize,
        channel_count: usize,
        sample_rate: u32,
    ) {
        while self.stretch_out.len() < requested_frames {
            if !self.push_wsola_block(sample_rate) {
                break;
            }
        }
        let available = requested_frames.min(self.stretch_out.len());
        for index in 0..available {
            let frame = self.stretch_out.pop_front().unwrap_or([0.0; 2]);
            let base = index * channel_count;
            if channel_count == 1 {
                out[base] = frame[0];
            } else {
                out[base] = frame[0];
                out[base + 1] = frame[1];
            }
        }
        self.apply_fade(out, available, channel_count);
        if available < requested_frames {
            for value in &mut out[available * channel_count..] {
                *value = 0.0;
            }
            self.note_underrun((requested_frames - available) as u64, UnderrunReason::Wsola);
            self.fade_remaining = FADE_FRAMES;
        }
    }

    fn apply_fade(&mut self, out: &mut [f32], frames: usize, channel_count: usize) {
        if self.fade_remaining == 0 {
            return;
        }
        for index in 0..frames {
            if self.fade_remaining == 0 {
                break;
            }
            let gain = 1.0 - self.fade_remaining as f32 / FADE_FRAMES as f32;
            let base = index * channel_count;
            if channel_count == 1 {
                out[base] *= gain;
            } else {
                out[base] *= gain;
                out[base + 1] *= gain;
            }
            self.fade_remaining -= 1;
        }
    }

    /// Suma al atraso elástico el silencio por falta de audio (cola vacía o
    /// WSOLA sin margen), hasta el tope de la política. El silencio por
    /// adelanto (`wait`) no cuenta: ahí sobra audio, no falta.
    fn absorb_silence(&mut self, silent_us: i64, reason: UnderrunReason) -> i64 {
        if !self.started || reason == UnderrunReason::WaitAhead {
            return 0;
        }
        let room = self
            .policy
            .elastic_max_us
            .saturating_sub(self.elastic_us)
            .max(0);
        let absorbed = silent_us.min(room);
        self.elastic_us += absorbed;
        absorbed
    }

    /// Latencia nominal total: target adaptativo más atraso elástico.
    fn playout_delay_us(&self) -> i64 {
        self.target_latency_us().saturating_add(self.elastic_us)
    }

    fn render(
        &mut self,
        out: &mut [f32],
        playback_wall: Instant,
        device_delay: Duration,
        sample_rate: u32,
        channels: u16,
        live: Option<LiveTimeline>,
    ) {
        let queue_before_us = self.queue_duration_us(sample_rate);
        let error_before_us = self.last_error_us;
        let frames_before = self.underrun_frames;
        self.callback_underrun = None;
        self.last_wall = Some(playback_wall);
        self.render_inner(
            out,
            playback_wall,
            device_delay,
            sample_rate,
            channels,
            live,
        );
        let silent = self.underrun_frames.saturating_sub(frames_before);
        let silent_us = frames_to_us(silent, sample_rate);
        let absorbed_us = match self.callback_underrun {
            Some(reason) if silent > 0 => self.absorb_silence(silent_us, reason),
            _ => 0,
        };
        match (self.callback_underrun, self.silence.as_mut()) {
            (Some(reason), Some(track)) if silent > 0 => {
                track.duration_us = track.duration_us.saturating_add(silent_us);
                track.absorbed_us = track.absorbed_us.saturating_add(absorbed_us);
                track.mixed |= track.reason != reason;
            }
            (Some(reason), None) if silent > 0 => {
                self.silence = Some(SilenceTrack {
                    started_at: playback_wall,
                    duration_us: silent_us,
                    reason,
                    mixed: false,
                    queue_before_us,
                    error_before_us,
                    absorbed_us,
                });
            }
            _ => self.close_silence(),
        }
    }

    fn render_inner(
        &mut self,
        out: &mut [f32],
        playback_wall: Instant,
        device_delay: Duration,
        sample_rate: u32,
        channels: u16,
        live: Option<LiveTimeline>,
    ) {
        let channel_count = usize::from(channels).max(1);
        let requested_frames = out.len() / channel_count;
        if requested_frames == 0 {
            return;
        }
        self.device_delay_us = device_delay.as_micros().min(i64::MAX as u128) as i64;
        self.callbacks = self.callbacks.saturating_add(1);
        let Some(live) = live else {
            out.fill(0.0);
            return;
        };
        self.maybe_adapt(playback_wall, sample_rate);
        if self.catchup_cooldown > 0 {
            self.catchup_cooldown -= 1;
        }
        let queue_us = self.queue_duration_us(sample_rate);
        let queue_ms = queue_us as f64 / 1000.0;
        self.queue_ema_ms += (queue_ms - self.queue_ema_ms) * 0.05;

        if !self.started && (self.frames.len() < 2 || queue_us < START_PREFILL_US) {
            out.fill(0.0);
            return;
        }

        let desired_pts = live
            .pts_at(playback_wall)
            .saturating_sub(self.jitter_target_us)
            .saturating_sub(self.elastic_us)
            .saturating_add(LIVE_AUDIO_OFFSET_US);
        let Some(mut front) = self.front_pts_us(sample_rate) else {
            out.fill(0.0);
            self.note_underrun(requested_frames as u64, UnderrunReason::Empty);
            self.fade_remaining = FADE_FRAMES;
            return;
        };
        let startup_drop = self.playback_started_at.is_none_or(|started_at| {
            playback_wall.saturating_duration_since(started_at) < Duration::from_secs(5)
        });
        front = self
            .drop_stale(desired_pts, sample_rate, startup_drop)
            .unwrap_or(front);
        if !self.started {
            self.started = true;
            self.playback_started_at = Some(playback_wall);
            self.read_pos = 0.0;
            self.rate = 1.0;
            self.catch_up_active = false;
            self.wsola_active = false;
            self.wsola_primed = false;
            self.stretch_out.clear();
            self.fade_remaining = FADE_FRAMES;
            if let Some(new_front) = self.front_pts_us(sample_rate) {
                front = new_front;
            }
        }
        let mut error = front.saturating_sub(desired_pts);
        let buffered_us =
            queue_us.saturating_add(frames_to_us(self.stretch_out.len() as u64, sample_rate));
        let floor_us = self
            .target_latency_us()
            .saturating_mul(CATCHUP_FLOOR_PERCENT)
            / 100;
        let allow_catchup = buffered_us >= floor_us && self.catchup_cooldown == 0;

        if error <= -CATCHUP_ENTER_US && allow_catchup {
            self.catch_up_active = true;
        } else if error >= -CATCHUP_EXIT_US || !allow_catchup {
            self.catch_up_active = false;
        }
        if !allow_catchup {
            self.wsola_active = false;
            self.wsola_primed = false;
            self.stretch_out.clear();
            self.read_pos = 0.0;
            self.rate = 1.0;
        }
        // Recuperación del atraso elástico: empuje fijo de velocidad
        // (feedforward) que el lazo de error solo corrige. El atraso baja lo
        // mismo que se adelanta el audio, así que el error queda cerca de 0
        // y no entra el catch-up rápido. Solo con buffer sano.
        let recover = if allow_catchup && !self.catch_up_active && self.elastic_us > 0 {
            self.policy.recover_ratio.clamp(0.0, MICRO_RESAMPLE_MAX)
        } else {
            0.0
        };
        if recover > 0.0 {
            let callback_us = frames_to_us(requested_frames as u64, sample_rate) as f64;
            self.elastic_us = (self.elastic_us - (callback_us * recover).round() as i64).max(0);
        }
        let target_rate = if recover > 0.0 {
            (self.next_rate(error) + recover).min(WSOLA_THRESHOLD)
        } else if allow_catchup {
            self.next_rate(error)
        } else {
            1.0
        };
        self.rate += (target_rate - self.rate) * RATE_SMOOTHING;
        self.last_error_us = error;
        if self.catch_up_active || self.wsola_active {
            self.catchup_callbacks = self.catchup_callbacks.saturating_add(1);
        }

        if self.rate > WSOLA_THRESHOLD && error < 0 && !self.wsola_active {
            self.enter_wsola();
        }
        if self.wsola_active {
            if !self.catch_up_active && self.rate <= 1.01 && self.stretch_out.is_empty() {
                self.wsola_active = false;
                self.wsola_primed = false;
            } else {
                self.render_wsola(out, requested_frames, channel_count, sample_rate);
                return;
            }
        }

        if self.frames.len() < 2 {
            out.fill(0.0);
            self.note_underrun(requested_frames as u64, UnderrunReason::Empty);
            self.fade_remaining = FADE_FRAMES;
            let leftover = self.frames.len();
            if leftover > 0 {
                self.advance_frames(leftover);
            }
            self.read_pos = 0.0;
            return;
        }
        if error > WAIT_AHEAD_US {
            out.fill(0.0);
            self.note_underrun(requested_frames as u64, UnderrunReason::WaitAhead);
            self.fade_remaining = FADE_FRAMES;
            return;
        }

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
            let left = first[0] + (second[0] - first[0]) * fraction;
            let right = first[1] + (second[1] - first[1]) * fraction;
            let base = index * channel_count;
            if channel_count == 1 {
                out[base] = left;
            } else {
                out[base] = left;
                out[base + 1] = right;
            }
            self.read_pos += self.rate;
            written_frames += 1;
        }
        self.apply_fade(out, written_frames, channel_count);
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
            self.note_underrun(silent_frames as u64, UnderrunReason::Empty);
            self.fade_remaining = FADE_FRAMES;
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
        let _ = &mut error;
    }

    fn stats(&mut self, sample_rate: u32) -> AudioStats {
        AudioStats {
            queue_ms: (self.queue_duration_us(sample_rate) as f64 / 1000.0)
                + frames_to_us(self.stretch_out.len() as u64, sample_rate) as f64 / 1000.0,
            target_ms: self.target_latency_us() as f64 / 1000.0,
            underrun_frames: self.underrun_frames,
            underrun_empty_frames: self.underrun_empty_frames,
            underrun_wait_frames: self.underrun_wait_frames,
            underrun_wsola_frames: self.underrun_wsola_frames,
            dropped_frames: self.dropped_frames,
            startup_dropped_frames: self.startup_dropped_frames,
            step: self.rate,
            device_delay_ms: self.device_delay_us as f64 / 1000.0,
            seeks: self.seeks,
            queue_ema_ms: self.queue_ema_ms,
            last_error_us: self.last_error_us,
            catchup: self.catch_up_active || self.wsola_active,
            callbacks: self.callbacks,
            catchup_callbacks: self.catchup_callbacks,
            elastic_ms: self.elastic_us as f64 / 1000.0,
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
    live: Arc<Mutex<Option<LiveTimeline>>>,
}

impl AudioSink {
    /// Sink sin dispositivo de salida: el llamador invoca `render` con su
    /// propio reloj. Lo usan los tests y el simulador de trazas.
    pub fn offline(format: AudioFormat) -> Self {
        Self {
            state: Arc::new(Mutex::new(AudioState::new())),
            format,
            live: Arc::new(Mutex::new(None)),
        }
    }

    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub fn set_live(&self, live: Option<LiveTimeline>) {
        *self.live.lock().unwrap_or_else(|err| err.into_inner()) = live;
    }

    /// Cambia la política de huecos (la app usa la de por defecto; el
    /// simulador compara variantes).
    pub fn set_gap_policy(&self, policy: GapPolicy) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.policy = policy;
        state.elastic_us = state.elastic_us.min(policy.elastic_max_us.max(0));
    }

    pub fn reset(&self) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.reset_stream();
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
        let live = *self.live.lock().unwrap_or_else(|err| err.into_inner());
        let state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        if !state.started {
            return None;
        }
        Some(live?.pts_at(now).saturating_sub(state.playout_delay_us()))
    }

    pub fn stats(&self) -> AudioStats {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.stats(self.format.sample_rate)
    }

    /// Saca los eventos pendientes (los imprime el hilo de audio, nunca el
    /// callback de tiempo real). El segundo valor cuenta eventos perdidos por
    /// desbordar la cola desde la última llamada.
    pub fn take_events(&self) -> (Vec<AudioEvent>, u64) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        let lost = std::mem::take(&mut state.events_lost);
        (state.events.drain(..).collect(), lost)
    }

    /// Rellena `out` (intercalado, `format().channels`) con el audio que debe
    /// sonar en `playback_wall`. Es el callback del dispositivo.
    pub fn render(&self, out: &mut [f32], playback_wall: Instant, device_delay: Duration) {
        let live = *self.live.lock().unwrap_or_else(|err| err.into_inner());
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.render(
            out,
            playback_wall,
            device_delay,
            self.format.sample_rate,
            self.format.channels,
            live,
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
            live: Arc::new(Mutex::new(None)),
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

    const AUDIO_LATENCY_US: i64 = AUDIO_JITTER_US - LIVE_AUDIO_OFFSET_US;

    fn test_sink(sample_rate: u32, channels: u16, start: Instant) -> AudioSink {
        AudioSink {
            state: Arc::new(Mutex::new(AudioState::new())),
            format: AudioFormat {
                sample_rate,
                channels,
            },
            live: Arc::new(Mutex::new(Some(LiveTimeline::new(start, 0)))),
        }
    }

    fn tone(frames: usize, channels: u16, seed: f32) -> Vec<f32> {
        (0..frames * usize::from(channels))
            .map(|index| ((index as f32 + seed) * 0.001).sin())
            .collect()
    }

    fn render(sink: &AudioSink, out: &mut [f32], at: Instant) {
        sink.render(out, at, Duration::ZERO);
    }

    #[test]
    fn waits_for_prefill_before_starting() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        sink.push(-AUDIO_LATENCY_US, &tone(20, 1, 0.0));
        let mut out = vec![1.0; 10];
        render(&sink, &mut out, start);
        assert!(out.iter().all(|sample| *sample == 0.0));
        sink.push(20_000 - AUDIO_LATENCY_US, &tone(100, 1, 20.0));
        render(&sink, &mut out, start);
        assert!(out.iter().any(|sample| *sample != 0.0));
    }

    #[test]
    fn steady_realtime_keeps_queue_bounded() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        let mut out = vec![0.0; 10];
        let mut next_push = 0_u64;
        for tick in 0..300_u64 {
            let now_ms = tick * 10;
            while next_push <= now_ms {
                let pts = (next_push as i64) * 1000 - AUDIO_LATENCY_US;
                sink.push(pts, &tone(128, 1, next_push as f32));
                next_push += 128;
            }
            render(&sink, &mut out, start + Duration::from_millis(now_ms + 5));
        }
        let stats = sink.stats();
        assert!(stats.queue_ms <= 200.0, "queue {}", stats.queue_ms);
        assert!(
            stats.underrun_frames < 80,
            "underruns {}",
            stats.underrun_frames
        );
        assert_eq!(stats.dropped_frames, 0, "drops {}", stats.dropped_frames);
    }

    #[test]
    fn catchup_recovers_after_render_stall() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        let mut out = vec![0.0; 10];
        let mut next_push = 0_u64;
        let mut max_rate = 1.0_f64;
        let mut saw_catchup = false;
        for tick in 0..450_u64 {
            let now_ms = tick * 10;
            while next_push <= now_ms {
                let pts = (next_push as i64) * 1000 - AUDIO_LATENCY_US;
                sink.push(pts, &tone(128, 1, next_push as f32));
                next_push += 128;
            }
            if (100..130).contains(&tick) {
                continue;
            }
            render(&sink, &mut out, start + Duration::from_millis(now_ms + 5));
            let stats = sink.stats();
            max_rate = max_rate.max(stats.step);
            saw_catchup |= stats.catchup;
        }
        let stats = sink.stats();
        assert!(saw_catchup, "catchup never activated, max rate {max_rate}");
        assert!(max_rate > WSOLA_THRESHOLD, "max rate {max_rate}");
        assert_eq!(stats.dropped_frames, 0, "drops {}", stats.dropped_frames);
        assert!(
            stats.last_error_us.abs() < 200_000,
            "error {}",
            stats.last_error_us
        );
    }

    #[test]
    fn source_surplus_is_absorbed_by_catchup() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        let mut out = vec![0.0; 10];
        let mut next_push = 0_u64;
        for tick in 0..400_u64 {
            let now_ms = tick * 10;
            while next_push <= now_ms {
                let pts = (next_push as i64) * 1000 - AUDIO_LATENCY_US;
                sink.push(pts, &tone(136, 1, next_push as f32));
                next_push += 128;
            }
            render(&sink, &mut out, start + Duration::from_millis(now_ms + 5));
        }
        let stats = sink.stats();
        assert!(stats.queue_ms <= 300.0, "queue {}", stats.queue_ms);
        assert_eq!(stats.dropped_frames, 0, "drops {}", stats.dropped_frames);
        assert!(
            stats.underrun_frames < 200,
            "underruns {}",
            stats.underrun_frames
        );
    }

    #[test]
    fn long_stall_resumes_on_live_timeline() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        let mut out = vec![0.0; 10];
        for tick in 0..20_u64 {
            let now_ms = tick * 10;
            if tick == 0 {
                sink.push(-AUDIO_LATENCY_US, &tone(128, 1, 0.0));
            }
            render(&sink, &mut out, start + Duration::from_millis(now_ms + 5));
        }
        for tick in 100..130_u64 {
            let now_ms = tick * 10;
            if tick == 100 {
                sink.push(
                    (now_ms as i64) * 1000 - AUDIO_LATENCY_US,
                    &tone(128, 1, 1000.0),
                );
            }
            render(&sink, &mut out, start + Duration::from_millis(now_ms + 5));
        }
        let stats = sink.stats();
        assert_eq!(stats.seeks, 0);
        assert_eq!(stats.dropped_frames, 0);
        assert!(
            stats.last_error_us.abs() < 100_000,
            "error {}",
            stats.last_error_us
        );
    }

    #[test]
    fn reset_flushes_audio_and_clock_activation() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        sink.push(-AUDIO_LATENCY_US, &tone(300, 1, 0.0));
        let mut out = vec![0.0; 10];
        render(&sink, &mut out, start);
        assert!(sink.stats().queue_ms > 0.0);
        sink.reset();
        assert_eq!(sink.stats().queue_ms, 0.0);
    }

    #[test]
    fn catchup_pauses_when_buffer_is_below_floor() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        sink.push(-500_000, &tone(100, 1, 0.0));
        let mut out = vec![0.0; 10];
        render(&sink, &mut out, start + Duration::from_millis(5));
        let stats = sink.stats();
        assert!(!stats.catchup);
        assert!(stats.step <= 1.0 + 1e-9, "rate {}", stats.step);
    }

    #[test]
    fn startup_stale_audio_is_not_counted_as_steady_drop() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        sink.push(-1_000_000, &tone(200, 1, 0.0));
        let mut out = vec![0.0; 10];
        render(&sink, &mut out, start + Duration::from_millis(5));
        let stats = sink.stats();
        assert!(stats.startup_dropped_frames > 0);
        assert_eq!(stats.dropped_frames, 0);
        assert_eq!(stats.seeks, 0);
    }

    #[test]
    fn adaptive_target_rises_on_underrun_and_decays_when_stable() {
        let mut state = AudioState::new();
        let start = Instant::now();
        state.maybe_adapt(start, 1000);
        state.underrun_frames = state.underrun_frames.saturating_add(50);
        state.maybe_adapt(start + Duration::from_secs(5), 1000);
        assert!(state.jitter_target_us > AUDIO_JITTER_US);
        let raised = state.jitter_target_us;
        let mut now = start + Duration::from_secs(5);
        for _ in 0..200 {
            now += Duration::from_secs(5);
            state.maybe_adapt(now, 1000);
        }
        assert!(state.jitter_target_us < raised);
        assert_eq!(state.jitter_target_us, AUDIO_JITTER_US);
    }

    #[test]
    fn silence_is_reported_once_with_duration_and_reason() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        let mut out = vec![0.0; 10];
        let mut next_push = 0_u64;
        for tick in 0..300_u64 {
            let now_ms = tick * 10;
            // Hueco de red: nada llega entre 1.0 s y 1.6 s.
            while next_push <= now_ms && !(1000..1600).contains(&now_ms) {
                let pts = (next_push as i64) * 1000 - AUDIO_LATENCY_US;
                sink.push(pts, &tone(128, 1, next_push as f32));
                next_push += 128;
            }
            render(&sink, &mut out, start + Duration::from_millis(now_ms + 5));
        }
        let (events, lost) = sink.take_events();
        assert_eq!(lost, 0);
        let silences: Vec<_> = events
            .iter()
            .filter_map(|event| match event.kind {
                AudioEventKind::Silence {
                    duration_ms,
                    reason,
                    ..
                } if duration_ms >= 50.0 => Some((event.at_s, duration_ms, reason)),
                _ => None,
            })
            .collect();
        // El arnés produce microcortes de ~3 ms; solo interesa el del hueco.
        assert_eq!(silences.len(), 1, "{events:?}");
        let (at_s, duration_ms, reason) = silences[0];
        assert_eq!(reason, "empty");
        assert!((1.0..1.6).contains(&at_s), "at {at_s}");
        assert!((100.0..600.0).contains(&duration_ms), "dur {duration_ms}");
        assert!(sink.take_events().0.is_empty());
    }

    /// Reproduce 60 s con un hueco de red de 1.2 s a los 10 s (el audio
    /// atrasado llega de golpe al final). Devuelve stats finales, atraso
    /// elástico a los 12 s
    /// y retraso de `audible_pts_us` respecto al vivo en ese momento.
    fn run_gap(policy: GapPolicy) -> (AudioStats, f64, i64) {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        sink.set_gap_policy(policy);
        let mut out = vec![0.0; 10];
        let mut next_push = 0_u64;
        let mut at_12s = (0.0, 0);
        for tick in 0..6000_u64 {
            let now_ms = tick * 10;
            while next_push <= now_ms && !(10_000..11_200).contains(&now_ms) {
                // 300 ms de margen sobre el target, como la cola real.
                let pts = (next_push as i64) * 1000 - AUDIO_LATENCY_US + 300_000;
                sink.push(pts, &tone(128, 1, next_push as f32));
                next_push += 128;
            }
            let now = start + Duration::from_millis(now_ms + 5);
            render(&sink, &mut out, now);
            if now_ms == 12_000 {
                let lag = (now_ms as i64 + 5) * 1000 - sink.audible_pts_us(now).unwrap();
                at_12s = (sink.stats().elastic_ms, lag);
            }
        }
        (sink.stats(), at_12s.0, at_12s.1)
    }

    #[test]
    fn elastic_latency_absorbs_gap_without_dropping_audio() {
        let (fixed, fixed_elastic, fixed_lag) = run_gap(GapPolicy::fixed());
        assert!(fixed.dropped_frames > 0, "fija debería descartar");
        assert_eq!(fixed_elastic, 0.0);

        let policy = GapPolicy {
            elastic_max_us: 1_500_000,
            ..GapPolicy::default()
        };
        let (elastic, elastic_mid, elastic_lag) = run_gap(policy);
        assert_eq!(elastic.dropped_frames, 0);
        assert_eq!(elastic.seeks, 0);
        // El silencio del hueco quedó como atraso, y el vídeo lo sigue.
        assert!(elastic_mid > 500.0, "elastic {elastic_mid}");
        assert!(
            elastic_lag > fixed_lag + 500_000,
            "{elastic_lag} vs {fixed_lag}"
        );
        // Y se recupera solo, sin catch-up rápido.
        assert_eq!(elastic.elastic_ms, 0.0);
        assert!(
            elastic.catchup_callbacks < fixed.catchup_callbacks,
            "{} vs {}",
            elastic.catchup_callbacks,
            fixed.catchup_callbacks
        );
    }

    #[test]
    fn pts_jump_and_reset_are_reported() {
        let start = Instant::now();
        let sink = test_sink(1000, 1, start);
        sink.push(0, &tone(128, 1, 0.0));
        sink.push(-1_000_000, &tone(128, 1, 0.0));
        sink.reset();
        let (events, _) = sink.take_events();
        assert!(matches!(
            events[0].kind,
            AudioEventKind::PtsJump { delta_ms, cleared_ms }
                if delta_ms < -1000.0 && cleared_ms == 128.0
        ));
        assert_eq!(events[1].kind, AudioEventKind::Reset);
        assert!(events[1].to_string().contains("reset"));
    }

    #[test]
    fn stereo_output_interleaves_channels() {
        let start = Instant::now();
        let sink = test_sink(1000, 2, start);
        sink.push(-AUDIO_LATENCY_US, &tone(300, 2, 0.0));
        let mut out = vec![0.0; 40];
        render(&sink, &mut out, start);
        assert!(
            out.as_chunks::<2>()
                .0
                .iter()
                .any(|frame| frame[0] != frame[1])
        );
    }
}
