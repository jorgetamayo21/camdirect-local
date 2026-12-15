//! Reproduce una traza real (ver `cam-core --example record_trace`) contra el
//! `AudioSink` de la app, sin red ni dispositivo de audio, en tiempo simulado.
//!
//! cargo run --release -p camdesktop --example audio_sim -- traces/sd-5min.csv
//!
//! Por defecto compara cuatro variantes de entrada al MISMO código de audio:
//!   live=raw    : LiveTimeline se reancla con cada paquete de vídeo (app actual)
//!   live=smooth : reloj suavizado (offset = máx. de pts-llegada en ventana, con slew)
//!   pts=raw     : PTS de audio de la cámara tal cual (app actual)
//!   pts=cont    : PTS de audio continuo por conteo de muestras
//!
//! Opciones: --live raw|smooth|smooth-av  --pts raw|cont  --rate 48000  --period-ms 10
//!           --elastic-max-ms 800 (0 = latencia fija)  --elastic-recover 0.025
//!           --device-delay-ms 20  --decode-delay-ms 2  --channels 2

use std::collections::VecDeque;
use std::fs;
use std::time::{Duration, Instant};

use cam_core::clock::{LiveTimeline, PlayoutClock};
use camdesktop::audio::{AudioFormat, AudioSink, AudioStats, GapPolicy};

const AAC_RATE: u32 = 8_000;
const CONT_RESYNC_US: i64 = 250_000;
const STARTUP_SKIP_US: i64 = 5_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveMode {
    /// `LiveTimeline` reanclada con cada paquete de vídeo (app hasta 0.1.x).
    Raw,
    /// `PlayoutClock` alimentado con paquetes de vídeo.
    Smooth,
    /// `PlayoutClock` alimentado con vídeo y audio.
    SmoothAv,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PtsMode {
    Raw,
    Continuous,
}

#[derive(Clone, Copy)]
enum Event {
    Packet {
        arrival_us: i64,
        pt: u8,
        rtp_ts: u32,
        aac_samples: u32,
    },
    Reconnect,
}

struct Trace {
    events: Vec<Event>,
    video_pt: u8,
    audio_pt: u8,
}

struct Options {
    traces: Vec<String>,
    live: Option<LiveMode>,
    pts: Option<PtsMode>,
    rate: u32,
    channels: u16,
    period_us: i64,
    device_delay_us: i64,
    decode_delay_us: i64,
    inject_gaps: Vec<(i64, i64, i64)>,
    timeline: Option<(i64, i64)>,
    events: bool,
    gap_policy: GapPolicy,
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options {
        traces: Vec::new(),
        live: None,
        pts: None,
        rate: 48_000,
        channels: 2,
        period_us: 10_000,
        device_delay_us: 20_000,
        decode_delay_us: 2_000,
        inject_gaps: Vec::new(),
        timeline: None,
        events: false,
        gap_policy: GapPolicy::default(),
    };
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        let mut value = || iter.next().ok_or(format!("falta valor para {arg}"));
        let ms = |text: String| -> Result<i64, String> {
            text.parse::<f64>()
                .map(|v| (v * 1000.0) as i64)
                .map_err(|_| format!("número inválido: {text}"))
        };
        match arg.as_str() {
            "--live" => {
                options.live = Some(match value()?.as_str() {
                    "raw" => LiveMode::Raw,
                    "smooth" => LiveMode::Smooth,
                    "smooth-av" => LiveMode::SmoothAv,
                    other => return Err(format!("--live inválido: {other}")),
                })
            }
            "--pts" => {
                options.pts = Some(match value()?.as_str() {
                    "raw" => PtsMode::Raw,
                    "cont" => PtsMode::Continuous,
                    other => return Err(format!("--pts inválido: {other}")),
                })
            }
            "--rate" => options.rate = value()?.parse().map_err(|_| "rate inválido")?,
            "--channels" => options.channels = value()?.parse().map_err(|_| "channels inválido")?,
            "--period-ms" => options.period_us = ms(value()?)?,
            "--device-delay-ms" => options.device_delay_us = ms(value()?)?,
            "--decode-delay-ms" => options.decode_delay_us = ms(value()?)?,
            "--inject-gap" => {
                let text = value()?;
                let parts: Vec<&str> = text.split(':').collect();
                if !(2..=3).contains(&parts.len()) {
                    return Err(format!("--inject-gap SEG:MS[:DRENAJE_MS], no {text}"));
                }
                let at = parts[0]
                    .parse::<f64>()
                    .map_err(|_| format!("segundo inválido: {}", parts[0]))?;
                let len = ms(parts[1].to_string())?;
                let drain = match parts.get(2) {
                    Some(value) => ms(value.to_string())?,
                    None => 0,
                };
                options.inject_gaps.push(((at * 1e6) as i64, len, drain));
            }
            "--events" => options.events = true,
            "--elastic-max-ms" => options.gap_policy.elastic_max_us = ms(value()?)?,
            "--elastic-recover" => {
                options.gap_policy.recover_ratio =
                    value()?.parse().map_err(|_| "elastic-recover inválido")?
            }
            "--timeline" => {
                let text = value()?;
                let (from, to) = text
                    .split_once(':')
                    .ok_or(format!("--timeline DESDE:HASTA, no {text}"))?;
                let parse = |v: &str| {
                    v.parse::<f64>()
                        .map(|v| (v * 1e6) as i64)
                        .map_err(|_| format!("segundo inválido: {v}"))
                };
                options.timeline = Some((parse(from)?, parse(to)?));
            }
            flag if flag.starts_with("--") => return Err(format!("opción desconocida: {flag}")),
            path => options.traces.push(path.to_string()),
        }
    }
    if options.traces.is_empty() {
        return Err("uso: audio_sim TRAZA.csv [...] [--live raw|smooth] [--pts raw|cont]".into());
    }
    if options.period_us <= 0 || !(1..=2).contains(&options.channels) {
        return Err("period-ms > 0 y channels 1|2".into());
    }
    Ok(options)
}

/// Simula un atasco de red: nada llega en `[at, at+len)`. Lo retenido se
/// entrega a partir de `at+len`: de golpe (`drain = 0`) o repartido
/// linealmente en `drain` µs, como un enlace WiFi que se recupera despacio.
/// Los paquetes que ya iban a llegar en esa ventana de drenaje no se adelantan.
fn inject_gap(trace: &mut Trace, at: i64, len: i64, drain: i64) {
    let release = at + len;
    let end = release + drain;
    for event in &mut trace.events {
        if let Event::Packet { arrival_us, .. } = event
            && (at..end).contains(arrival_us)
        {
            // Mapeo lineal de [at, end) a [release, end): monótono.
            let progress = (*arrival_us - at) as f64 / (end - at) as f64;
            *arrival_us = release + (progress * drain as f64) as i64;
        }
    }
}

fn load_trace(path: &str) -> Result<Trace, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("{path}: {err}"))?;
    let mut events = Vec::new();
    let mut video_pt = 96;
    let mut audio_pt = 104;
    for line in text.lines() {
        if let Some(comment) = line.strip_prefix('#') {
            for field in comment.split_whitespace() {
                if let Some(value) = field.strip_prefix("video_pt=") {
                    video_pt = value.parse().unwrap_or(video_pt);
                } else if let Some(value) = field.strip_prefix("audio_pt=") {
                    audio_pt = value.parse().unwrap_or(audio_pt);
                }
            }
            if comment.trim_start().starts_with("reconnect") {
                events.push(Event::Reconnect);
            }
            continue;
        }
        if line.starts_with("arrival_us") || line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split(',').collect();
        if cols.len() < 6 {
            return Err(format!("{path}: línea inválida: {line}"));
        }
        let parse = |index: usize| -> Result<i64, String> {
            cols[index]
                .parse::<i64>()
                .map_err(|_| format!("{path}: valor inválido: {line}"))
        };
        events.push(Event::Packet {
            arrival_us: parse(0)?,
            pt: parse(1)? as u8,
            rtp_ts: parse(3)? as u32,
            aac_samples: parse(5)? as u32,
        });
    }
    Ok(Trace {
        events,
        video_pt,
        audio_pt,
    })
}

/// Igual que `cam_core::clock::RtpClock` (1 MHz), pero con la llegada
/// simulada como base en lugar de `Instant::now()`.
struct SimRtpClock {
    base: Option<(u32, i64)>,
}

impl SimRtpClock {
    fn pts_us(&mut self, rtp_ts: u32, arrival_us: i64) -> i64 {
        let (base_ts, base_us) = *self.base.get_or_insert((rtp_ts, arrival_us));
        let mut delta = rtp_ts.wrapping_sub(base_ts) as i64;
        if delta > i64::from(i32::MAX) {
            delta -= 1_i64 << 32;
        }
        base_us + delta
    }
}

struct Connection {
    clock: SimRtpClock,
    playout: PlayoutClock,
    next_audio_pts: Option<i64>,
    min_transit_us: i64,
}

impl Connection {
    fn new(origin: Instant) -> Self {
        Self {
            clock: SimRtpClock { base: None },
            playout: PlayoutClock::new(origin),
            next_audio_pts: None,
            min_transit_us: i64::MAX,
        }
    }
}

#[derive(Default)]
struct RunResult {
    seconds: f64,
    underrun_ms: f64,
    empty_ms: f64,
    wait_ms: f64,
    wsola_ms: f64,
    dropped_ms: f64,
    startup_dropped_ms: f64,
    seeks: u64,
    catchup_pct: f64,
    events: Vec<f64>,
    latency_ms: Vec<f64>,
    error_ms: Vec<f64>,
    max_target_ms: f64,
    final_target_ms: f64,
}

fn tone(frames: usize, channels: u16, phase: &mut f64, rate: u32) -> Vec<f32> {
    let step = 2.0 * std::f64::consts::PI * 440.0 / f64::from(rate);
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for _ in 0..frames {
        let value = (phase.sin() * 0.3) as f32;
        *phase = (*phase + step) % (2.0 * std::f64::consts::PI);
        for _ in 0..channels {
            samples.push(value);
        }
    }
    samples
}

fn frames_ms(frames: u64, rate: u32) -> f64 {
    frames as f64 * 1000.0 / f64::from(rate)
}

fn run(trace: &Trace, options: &Options, live_mode: LiveMode, pts_mode: PtsMode) -> RunResult {
    let format = AudioFormat {
        sample_rate: options.rate,
        channels: options.channels,
    };
    let sink = AudioSink::offline(format);
    sink.set_gap_policy(options.gap_policy);
    let base = Instant::now();
    let at = |us: i64| base + Duration::from_micros(us.max(0) as u64);
    let end_us = trace
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Packet { arrival_us, .. } => Some(*arrival_us),
            Event::Reconnect => None,
        })
        .unwrap_or(0);

    // Audio decodificado pendiente de entregar al sink (llegada + decode).
    let mut pending: VecDeque<(i64, i64, u32)> = VecDeque::new();
    let mut connection = Connection::new(base);
    let mut phase = 0.0;
    let mut out = vec![
        0.0_f32;
        (options.period_us * i64::from(options.rate) / 1_000_000) as usize
            * usize::from(options.channels)
    ];
    let mut index = 0;
    let mut result = RunResult::default();
    let mut previous: Option<AudioStats> = None;
    let mut in_event = false;
    let mut event_ms = 0.0;
    let mut catchup_callbacks = 0_u64;
    let mut counted_callbacks = 0_u64;
    let mut base_stats: Option<AudioStats> = None;

    let mut timeline_prev: Option<AudioStats> = None;
    let mut now_us = 0_i64;
    while now_us <= end_us {
        while index < trace.events.len() {
            match trace.events[index] {
                Event::Reconnect => {
                    sink.set_live(None);
                    sink.reset();
                    pending.clear();
                    connection = Connection::new(base);
                }
                Event::Packet {
                    arrival_us,
                    pt,
                    rtp_ts,
                    aac_samples,
                } => {
                    if arrival_us > now_us {
                        break;
                    }
                    if pt != trace.video_pt && pt != trace.audio_pt {
                        index += 1;
                        continue;
                    }
                    let pts = connection.clock.pts_us(rtp_ts, arrival_us);
                    connection.min_transit_us = connection.min_transit_us.min(arrival_us - pts);
                    if pt == trace.video_pt {
                        let live = match live_mode {
                            LiveMode::Raw => LiveTimeline::new(at(arrival_us), pts),
                            LiveMode::Smooth | LiveMode::SmoothAv => {
                                connection.playout.observe(at(arrival_us), pts)
                            }
                        };
                        sink.set_live(Some(live));
                    } else if pt == trace.audio_pt && aac_samples > 0 {
                        if live_mode == LiveMode::SmoothAv {
                            let live = connection.playout.observe(at(arrival_us), pts);
                            sink.set_live(Some(live));
                        }
                        let audio_pts = match pts_mode {
                            PtsMode::Raw => pts,
                            PtsMode::Continuous => {
                                let next = connection.next_audio_pts.unwrap_or(pts);
                                let chosen = if (pts - next).abs() > CONT_RESYNC_US {
                                    pts
                                } else {
                                    next
                                };
                                connection.next_audio_pts = Some(
                                    chosen
                                        + i64::from(aac_samples) * 1_000_000 / i64::from(AAC_RATE),
                                );
                                chosen
                            }
                        };
                        pending.push_back((
                            arrival_us + options.decode_delay_us,
                            audio_pts,
                            aac_samples,
                        ));
                    }
                }
            }
            index += 1;
        }
        while pending
            .front()
            .is_some_and(|&(ready, _, _)| ready <= now_us)
        {
            let (_, pts, samples) = pending.pop_front().expect("pending");
            let frames =
                (u64::from(samples) * u64::from(options.rate) / u64::from(AAC_RATE)) as usize;
            sink.push(
                pts,
                &tone(frames, options.channels, &mut phase, options.rate),
            );
        }

        let playback_us = now_us + options.device_delay_us;
        sink.render(
            &mut out,
            at(playback_us),
            Duration::from_micros(options.device_delay_us as u64),
        );
        let stats = sink.stats();
        if options.events {
            for event in sink.take_events().0 {
                println!("   evento {event}");
            }
        }
        if let Some((from, to)) = options.timeline
            && (from..=to).contains(&now_us)
            && now_us % 100_000 < options.period_us
        {
            let delta = |now: u64, before: Option<u64>| {
                frames_ms(now.saturating_sub(before.unwrap_or(now)), options.rate)
            };
            println!(
                "   t={:7.2}s queue={:5.0} err={:6.0} target={:4.0} rate={:.3} catchup={:5} empty={:4.0} wait={:4.0} wsola={:3.0} drop={:4.0} seeks={}",
                now_us as f64 / 1e6,
                stats.queue_ms,
                stats.last_error_us as f64 / 1000.0,
                stats.target_ms,
                stats.step,
                stats.catchup,
                delta(
                    stats.underrun_empty_frames,
                    timeline_prev.map(|p: AudioStats| p.underrun_empty_frames)
                ),
                delta(
                    stats.underrun_wait_frames,
                    timeline_prev.map(|p: AudioStats| p.underrun_wait_frames)
                ),
                delta(
                    stats.underrun_wsola_frames,
                    timeline_prev.map(|p: AudioStats| p.underrun_wsola_frames)
                ),
                delta(
                    stats.dropped_frames,
                    timeline_prev.map(|p: AudioStats| p.dropped_frames)
                ),
                stats.seeks
            );
            timeline_prev = Some(stats);
        }
        if now_us >= STARTUP_SKIP_US {
            let base_stats = *base_stats.get_or_insert(stats);
            let _ = base_stats;
            counted_callbacks += 1;
            if stats.catchup {
                catchup_callbacks += 1;
            }
            let silent = previous.map_or(0, |prev| {
                stats.underrun_frames.saturating_sub(prev.underrun_frames)
            });
            if silent > 0 {
                in_event = true;
                event_ms += frames_ms(silent, options.rate);
            } else if in_event {
                result.events.push(event_ms);
                in_event = false;
                event_ms = 0.0;
            }
            if let Some(audible) = sink.audible_pts_us(at(playback_us)) {
                if connection.min_transit_us != i64::MAX {
                    let latency = playback_us - audible - connection.min_transit_us;
                    result.latency_ms.push(latency as f64 / 1000.0);
                }
                result.error_ms.push(stats.last_error_us as f64 / 1000.0);
            }
            result.max_target_ms = result.max_target_ms.max(stats.target_ms);
        }
        previous = Some(stats);
        now_us += options.period_us;
    }
    if in_event {
        result.events.push(event_ms);
    }

    let last = sink.stats();
    let first = base_stats.unwrap_or(last);
    let rate = options.rate;
    result.seconds = (end_us - STARTUP_SKIP_US).max(0) as f64 / 1_000_000.0;
    result.underrun_ms = frames_ms(last.underrun_frames - first.underrun_frames, rate);
    result.empty_ms = frames_ms(
        last.underrun_empty_frames - first.underrun_empty_frames,
        rate,
    );
    result.wait_ms = frames_ms(last.underrun_wait_frames - first.underrun_wait_frames, rate);
    result.wsola_ms = frames_ms(
        last.underrun_wsola_frames - first.underrun_wsola_frames,
        rate,
    );
    result.dropped_ms = frames_ms(last.dropped_frames - first.dropped_frames, rate);
    result.startup_dropped_ms = frames_ms(last.startup_dropped_frames, rate);
    result.seeks = last.seeks - first.seeks;
    result.catchup_pct = if counted_callbacks > 0 {
        catchup_callbacks as f64 * 100.0 / counted_callbacks as f64
    } else {
        0.0
    };
    result.final_target_ms = last.target_ms;
    result
}

fn percentile(values: &[f64], pct: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let index = ((pct / 100.0) * (sorted.len() - 1) as f64).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn summarize_trace(path: &str, trace: &Trace) {
    let mut clock = SimRtpClock { base: None };
    let mut video_transit = Vec::new();
    let mut audio_transit = Vec::new();
    let mut audio_gaps = Vec::new();
    let mut audio_pts_delta = Vec::new();
    let mut video_pts_delta = Vec::new();
    let mut anchor_backjumps = 0_u64;
    let mut last_audio: Option<(i64, i64)> = None;
    let mut last_video: Option<(i64, i64)> = None;
    let mut content_us = 0_i64;
    let mut reconnects = 0;
    let mut end_us = 0;
    for event in &trace.events {
        match *event {
            Event::Reconnect => {
                reconnects += 1;
                clock = SimRtpClock { base: None };
                last_audio = None;
                last_video = None;
            }
            Event::Packet {
                arrival_us,
                pt,
                rtp_ts,
                aac_samples,
            } => {
                end_us = arrival_us;
                if pt != trace.video_pt && pt != trace.audio_pt {
                    continue;
                }
                let pts = clock.pts_us(rtp_ts, arrival_us);
                if pt == trace.video_pt {
                    video_transit.push((arrival_us - pts) as f64 / 1000.0);
                    if let Some((prev_arrival, prev_pts)) = last_video {
                        video_pts_delta.push((pts - prev_pts) as f64 / 1000.0);
                        let jump = (prev_pts - prev_arrival) - (pts - arrival_us);
                        if jump > 80_000 {
                            anchor_backjumps += 1;
                        }
                    }
                    last_video = Some((arrival_us, pts));
                } else if pt == trace.audio_pt && aac_samples > 0 {
                    audio_transit.push((arrival_us - pts) as f64 / 1000.0);
                    content_us += i64::from(aac_samples) * 1_000_000 / i64::from(AAC_RATE);
                    if let Some((prev_arrival, prev_pts)) = last_audio {
                        audio_gaps.push((arrival_us - prev_arrival) as f64 / 1000.0);
                        audio_pts_delta.push((pts - prev_pts) as f64 / 1000.0);
                    }
                    last_audio = Some((arrival_us, pts));
                }
            }
        }
    }
    let over_min = |values: &[f64]| -> Vec<f64> {
        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
        values.iter().map(|v| v - min).collect()
    };
    let video_jitter = over_min(&video_transit);
    let audio_jitter = over_min(&audio_transit);
    let minutes = end_us as f64 / 60_000_000.0;
    println!("== {path}");
    println!(
        "   duración {:.1} s, vídeo {} paq ({:.1} fps), audio {} paq, contenido {:.1} s, reconexiones {reconnects}",
        end_us as f64 / 1e6,
        video_transit.len(),
        video_transit.len() as f64 / (end_us as f64 / 1e6),
        audio_transit.len(),
        content_us as f64 / 1e6
    );
    println!(
        "   jitter tránsito vídeo ms  p50 {:.0}  p95 {:.0}  p99 {:.0}  máx {:.0}",
        percentile(&video_jitter, 50.0),
        percentile(&video_jitter, 95.0),
        percentile(&video_jitter, 99.0),
        percentile(&video_jitter, 100.0)
    );
    println!(
        "   jitter tránsito audio ms  p50 {:.0}  p95 {:.0}  p99 {:.0}  máx {:.0}",
        percentile(&audio_jitter, 50.0),
        percentile(&audio_jitter, 95.0),
        percentile(&audio_jitter, 99.0),
        percentile(&audio_jitter, 100.0)
    );
    println!(
        "   huecos llegada audio ms   p50 {:.0}  p95 {:.0}  p99 {:.0}  máx {:.0}",
        percentile(&audio_gaps, 50.0),
        percentile(&audio_gaps, 95.0),
        percentile(&audio_gaps, 99.0),
        percentile(&audio_gaps, 100.0)
    );
    println!(
        "   Δpts audio ms  min {:.0}  p50 {:.0}  máx {:.0} (contenido 128)   Δpts vídeo p50 {:.0}",
        percentile(&audio_pts_delta, 0.0),
        percentile(&audio_pts_delta, 50.0),
        percentile(&audio_pts_delta, 100.0),
        percentile(&video_pts_delta, 50.0)
    );
    println!(
        "   saltos atrás del ancla de vídeo >80 ms: {anchor_backjumps} ({:.1}/min)",
        anchor_backjumps as f64 / minutes.max(1e-9)
    );
}

fn print_header() {
    println!(
        "   {:<17} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>5} {:>7} {:>9} {:>9} {:>8} {:>9}",
        "variante",
        "corte%",
        "vacía",
        "espera",
        "wsola",
        "descart",
        "cortes",
        "seeks",
        "catch%",
        "lat p50",
        "lat p95",
        "err p95",
        "target"
    );
    println!(
        "   {:<17} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>5} {:>7} {:>9} {:>9} {:>8} {:>9}",
        "", "", "ms", "ms", "ms", "ms", "/min", "", "", "ms", "ms", "|ms|", "máx ms"
    );
}

fn print_row(name: &str, result: &RunResult) {
    let minutes = result.seconds / 60.0;
    let abs_error: Vec<f64> = result.error_ms.iter().map(|v| v.abs()).collect();
    println!(
        "   {:<17} {:>7.2} {:>7.0} {:>7.0} {:>7.0} {:>7.0} {:>7.1} {:>5} {:>7.0} {:>9.0} {:>9.0} {:>8.0} {:>9.0}",
        name,
        result.underrun_ms / (result.seconds * 10.0).max(1e-9),
        result.empty_ms,
        result.wait_ms,
        result.wsola_ms,
        result.dropped_ms,
        result.events.len() as f64 / minutes.max(1e-9),
        result.seeks,
        result.catchup_pct,
        percentile(&result.latency_ms, 50.0),
        percentile(&result.latency_ms, 95.0),
        percentile(&abs_error, 95.0),
        result.max_target_ms
    );
}

fn main() {
    let options = match parse_options() {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    let variants: Vec<(LiveMode, PtsMode)> = match (options.live, options.pts) {
        (Some(live), Some(pts)) => vec![(live, pts)],
        (Some(live), None) => vec![(live, PtsMode::Raw), (live, PtsMode::Continuous)],
        (None, Some(pts)) => vec![
            (LiveMode::Raw, pts),
            (LiveMode::Smooth, pts),
            (LiveMode::SmoothAv, pts),
        ],
        (None, None) => vec![
            (LiveMode::Raw, PtsMode::Raw),
            (LiveMode::Raw, PtsMode::Continuous),
            (LiveMode::Smooth, PtsMode::Raw),
            (LiveMode::Smooth, PtsMode::Continuous),
            (LiveMode::SmoothAv, PtsMode::Raw),
        ],
    };
    for path in &options.traces {
        let trace = match load_trace(path) {
            Ok(trace) => trace,
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        };
        let mut trace = trace;
        for &(at, len, drain) in &options.inject_gaps {
            inject_gap(&mut trace, at, len, drain);
        }
        summarize_trace(path, &trace);
        print_header();
        for &(live, pts) in &variants {
            let name = format!(
                "live={} pts={}",
                match live {
                    LiveMode::Raw => "raw",
                    LiveMode::Smooth => "smooth",
                    LiveMode::SmoothAv => "smooth-av",
                },
                if pts == PtsMode::Raw { "raw" } else { "cont" }
            );
            let result = run(&trace, &options, live, pts);
            print_row(&name, &result);
        }
        println!(
            "   (métricas desde t=5 s; corte% = silencio/tiempo; cortes = eventos de silencio; lat = sobre el tránsito mínimo)"
        );
    }
}
