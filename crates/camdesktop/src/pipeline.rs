use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cam_core::adts::AdtsHeader;
use cam_core::clock::{PlayoutClock, RtpClock};
use cam_core::config::CameraConfig;
use cam_core::h264::to_annexb;
use cam_core::stream::CameraStream;
use crossbeam_channel::{Receiver, Sender, bounded};
use ffmpeg_next::{ChannelLayout, Packet, codec, decoder, format, frame, software};

use crate::audio::AudioSink;

const MEDIA_TIMEOUT: Duration = Duration::from_secs(4);
const FAILURE_LIMIT: u32 = 2;
const RETRY_BASE: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct MediaPacket {
    generation: u64,
    received_at: Instant,
    pts_us: i64,
    payload: Vec<u8>,
}

pub struct VideoFrame {
    pub pts_us: i64,
    pub received_at: Instant,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct Pipeline {
    pub video_rx: Receiver<VideoFrame>,
    pub fallback_rx: Receiver<()>,
    pub status: Arc<Mutex<String>>,
    pub generation: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    handles: Option<Vec<JoinHandle<()>>>,
}

impl Pipeline {
    pub fn start(config: CameraConfig, audio: Option<AudioSink>) -> Self {
        let (video_tx, video_rx) = bounded(4);
        let (audio_tx, audio_rx) = bounded(128);
        let (frame_tx, frame_rx) = bounded(8);
        let (fallback_tx, fallback_rx) = bounded(1);
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new("conectando".to_string()));
        let generation = Arc::new(AtomicU64::new(0));

        let mut handles = Vec::new();
        handles.push(spawn_network(NetworkArgs {
            config,
            stop: Arc::clone(&stop),
            video_tx,
            audio_tx,
            status: Arc::clone(&status),
            generation: Arc::clone(&generation),
            fallback_tx,
            sink: audio.clone(),
        }));
        handles.push(spawn_video(
            video_rx,
            frame_tx,
            Arc::clone(&stop),
            Arc::clone(&status),
        ));
        if let Some(sink) = audio {
            handles.push(spawn_audio(
                audio_rx,
                sink,
                Arc::clone(&stop),
                Arc::clone(&status),
            ));
        }

        Self {
            video_rx: frame_rx,
            fallback_rx,
            status,
            generation,
            stop,
            handles: Some(handles),
        }
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handles) = self.handles.take() {
            for handle in handles {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn set_status(status: &Arc<Mutex<String>>, text: impl Into<String>) {
    if let Ok(mut value) = status.lock() {
        *value = text.into();
    }
}

struct NetworkArgs {
    config: CameraConfig,
    stop: Arc<AtomicBool>,
    video_tx: Sender<MediaPacket>,
    audio_tx: Sender<MediaPacket>,
    status: Arc<Mutex<String>>,
    generation: Arc<AtomicU64>,
    fallback_tx: Sender<()>,
    sink: Option<AudioSink>,
}

fn spawn_network(args: NetworkArgs) -> JoinHandle<()> {
    let NetworkArgs {
        config,
        stop,
        video_tx,
        audio_tx,
        status,
        generation,
        fallback_tx,
        sink,
    } = args;
    thread::spawn(move || {
        let mut failures = 0_u32;
        let mut max_audio_gap_ms = 0_u128;
        let mut audio_packets = 0_u64;
        let mut last_net_report = Instant::now();
        // Se conserva entre conexiones: el hueco de una reconexión también cuenta.
        let mut last_audio_arrival: Option<Instant> = None;
        // Último paquete de media de la conexión anterior, para medir el corte.
        let mut outage_since: Option<Instant> = None;
        while !stop.load(Ordering::Relaxed) {
            set_status(&status, "conectando");
            let media_seen;
            match CameraStream::open(&config) {
                Ok(mut stream) => {
                    let connected_at = Instant::now();
                    let mut clock = RtpClock::new(1_000_000);
                    // Reloj de reproducción suavizado: un paquete que llega
                    // tarde no retrasa la referencia del audio/vídeo.
                    let mut playout = PlayoutClock::new(Instant::now());
                    if let Some(sink) = &sink {
                        sink.set_live(None);
                    }
                    let current = generation.fetch_add(1, Ordering::Relaxed) + 1;
                    set_status(&status, "en vivo");
                    let video_pt = stream.info.video_pt;
                    let audio_pt = stream.info.audio_pt;
                    let mut last_media = Instant::now();
                    let mut got_media = false;
                    let mut disconnected = false;
                    let mut reported_skipped = 0_u64;
                    while !stop.load(Ordering::Relaxed) {
                        if last_media.elapsed() >= MEDIA_TIMEOUT {
                            eprintln!(
                                "stream: sin media durante {} ms (conexión de {:.1} s), reconectando",
                                last_media.elapsed().as_millis(),
                                connected_at.elapsed().as_secs_f64()
                            );
                            set_status(&status, "sin datos: reconectando");
                            disconnected = true;
                            break;
                        }
                        let packet = match stream.recv() {
                            Ok(packet) => packet,
                            Err(err) => {
                                eprintln!(
                                    "stream: desconexión ({}) tras {:.1} s de conexión, {} ms desde la última media: {err}",
                                    disconnect_cause(&err),
                                    connected_at.elapsed().as_secs_f64(),
                                    last_media.elapsed().as_millis()
                                );
                                set_status(&status, format!("reconectando: {err}"));
                                disconnected = true;
                                break;
                            }
                        };
                        let is_media = packet.payload_type == video_pt
                            || Some(packet.payload_type) == audio_pt;
                        if is_media {
                            last_media = Instant::now();
                            if !got_media && let Some(since) = outage_since.take() {
                                eprintln!(
                                    "stream: reconectado, {} ms sin media",
                                    since.elapsed().as_millis()
                                );
                            }
                            got_media = true;
                        }
                        if packet.payload_type == video_pt {
                            let media = MediaPacket {
                                generation: current,
                                received_at: Instant::now(),
                                pts_us: clock.pts_us(packet.timestamp),
                                payload: packet.payload,
                            };
                            if let Some(sink) = &sink {
                                sink.set_live(Some(
                                    playout.observe(media.received_at, media.pts_us),
                                ));
                            }
                            let _ = video_tx.try_send(media);
                        } else if Some(packet.payload_type) == audio_pt {
                            let media = MediaPacket {
                                generation: current,
                                received_at: Instant::now(),
                                pts_us: clock.pts_us(packet.timestamp),
                                payload: packet.payload,
                            };
                            if let Some(previous) = last_audio_arrival {
                                let gap_ms = previous.elapsed().as_millis();
                                max_audio_gap_ms = max_audio_gap_ms.max(gap_ms);
                            }
                            last_audio_arrival = Some(media.received_at);
                            audio_packets = audio_packets.saturating_add(1);
                            let _ = audio_tx.send_timeout(media, Duration::from_millis(250));
                        }
                        if last_net_report.elapsed() >= Duration::from_secs(5) {
                            if audio_packets > 0 {
                                eprintln!(
                                    "net: audio_packets={audio_packets} max_gap_ms={max_audio_gap_ms}"
                                );
                            }
                            let skipped = stream.skipped_packets();
                            if skipped > reported_skipped {
                                eprintln!(
                                    "stream: {} paquetes RTP inválidos descartados (total {skipped})",
                                    skipped - reported_skipped
                                );
                                reported_skipped = skipped;
                            }
                            audio_packets = 0;
                            max_audio_gap_ms = 0;
                            last_net_report = Instant::now();
                        }
                    }
                    media_seen = got_media;
                    if got_media && outage_since.is_none() {
                        outage_since = Some(last_media);
                    }
                    if !disconnected {
                        break;
                    }
                }
                Err(err) => {
                    eprintln!("stream: no se pudo conectar: {err}");
                    set_status(&status, format!("reconectando: {err}"));
                    media_seen = false;
                }
            }

            if media_seen {
                failures = 0;
            } else {
                failures = failures.saturating_add(1);
            }
            if failures >= FAILURE_LIMIT && config.stream == 11 {
                eprintln!("stream: Principal inestable, cambiando a Substream");
                set_status(&status, "Principal inestable: cambiando a Substream");
                let _ = fallback_tx.try_send(());
                return;
            }
            let delay = retry_delay(failures);
            let wake = Instant::now() + delay;
            while !stop.load(Ordering::Relaxed) && Instant::now() < wake {
                thread::sleep(Duration::from_millis(50).min(wake - Instant::now()));
            }
        }
    })
}

/// Espera antes de reconectar. Si la conexión anterior entregó media
/// (`failures == 0`), se reintenta enseguida; si no, 0.5 s, 1 s y luego 2 s.
fn retry_delay(failures: u32) -> Duration {
    match failures {
        0 => Duration::ZERO,
        n => RETRY_BASE
            .saturating_mul(1 << (n - 1).min(8))
            .min(RETRY_MAX),
    }
}

fn disconnect_cause(err: &cam_core::Error) -> &'static str {
    match err {
        cam_core::Error::Io(io) => match io.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => "timeout de lectura",
            std::io::ErrorKind::UnexpectedEof => "la cámara cerró la conexión",
            std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted => {
                "conexión reiniciada"
            }
            _ => "error de E/S",
        },
        cam_core::Error::Protocol(_) => "protocolo",
        cam_core::Error::Http(_) => "http",
        cam_core::Error::Config(_) => "config",
    }
}

fn spawn_video(
    rx: Receiver<MediaPacket>,
    tx: Sender<VideoFrame>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        if let Err(err) = video_loop(rx, tx, stop, &status) {
            set_status(&status, format!("vídeo: {err}"));
        }
    })
}

fn video_loop(
    rx: Receiver<MediaPacket>,
    tx: Sender<VideoFrame>,
    stop: Arc<AtomicBool>,
    status: &Arc<Mutex<String>>,
) -> Result<()> {
    let mut decoder = build_video_decoder()?;
    let mut scaler: Option<Scaler> = None;
    let mut generation = 0_u64;
    let mut decoded = frame::Video::empty();
    let mut frames = 0_u64;
    let mut last_report = Instant::now();
    let _ = status;

    while !stop.load(Ordering::Relaxed) {
        let media = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(media) => media,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        if media.generation != generation {
            generation = media.generation;
            decoder = build_video_decoder()?;
            scaler = None;
        }
        let data = to_annexb(&media.payload);
        let mut packet = Packet::copy(data.as_ref());
        packet.set_pts(Some(media.pts_us));
        packet.set_dts(Some(media.pts_us));
        decoder.send_packet(&packet).context("send H264")?;

        loop {
            match decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    let key = (decoded.format(), decoded.width(), decoded.height());
                    if scaler
                        .as_ref()
                        .map(|value| value.key != key)
                        .unwrap_or(true)
                    {
                        let context = software::scaling::Context::get(
                            decoded.format(),
                            decoded.width(),
                            decoded.height(),
                            format::Pixel::RGBA,
                            decoded.width(),
                            decoded.height(),
                            software::scaling::Flags::BILINEAR,
                        )
                        .context("crear scaler RGBA")?;
                        scaler = Some(Scaler { key, context });
                    }
                    let scaler = scaler.as_mut().expect("scaler");
                    let mut rgba = frame::Video::empty();
                    scaler
                        .context
                        .run(&decoded, &mut rgba)
                        .context("scale RGBA")?;
                    let width = rgba.width() as usize;
                    let height = rgba.height() as usize;
                    let stride = rgba.stride(0);
                    let data = rgba.data(0);
                    let mut pixels = Vec::with_capacity(width * height * 4);
                    for row in 0..height {
                        let start = row * stride;
                        pixels.extend_from_slice(&data[start..start + width * 4]);
                    }
                    let frame = VideoFrame {
                        pts_us: decoded.timestamp().unwrap_or(media.pts_us),
                        received_at: media.received_at,
                        width: width as u32,
                        height: height as u32,
                        rgba: pixels,
                    };
                    let _ = tx.try_send(frame);
                    frames += 1;
                    if last_report.elapsed() >= Duration::from_secs(5) {
                        eprintln!("video frames={frames}");
                        last_report = Instant::now();
                    }
                }
                Err(ffmpeg_next::Error::Other { .. }) | Err(ffmpeg_next::Error::Eof) => break,
                Err(err) => return Err(err).context("receive H264"),
            }
        }
    }
    Ok(())
}

fn build_video_decoder() -> Result<decoder::Video> {
    let codec = decoder::find(codec::Id::H264).context("decoder H264 no disponible")?;
    let mut context = codec::Context::new_with_codec(codec);
    context.set_time_base((1, 1_000_000));
    context.decoder().video().context("abrir decoder H264")
}

struct Scaler {
    key: (format::Pixel, u32, u32),
    context: software::scaling::Context,
}

fn spawn_audio(
    rx: Receiver<MediaPacket>,
    sink: AudioSink,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        if let Err(err) = audio_loop(rx, sink, stop, &status) {
            set_status(&status, format!("audio: {err}"));
        }
    })
}

fn audio_loop(
    rx: Receiver<MediaPacket>,
    sink: AudioSink,
    stop: Arc<AtomicBool>,
    status: &Arc<Mutex<String>>,
) -> Result<()> {
    let mut decoder: Option<decoder::Audio> = None;
    let mut resampler: Option<Resampler> = None;
    let mut generation = 0_u64;
    let mut decoded = frame::Audio::empty();
    let mut chunks = 0_u64;
    let mut samples_total = 0_u64;
    let mut last_report = Instant::now();
    let mut last_underrun = 0_u64;
    let mut last_underrun_parts = [0_u64; 3];
    let mut last_dropped = 0_u64;
    let mut last_callbacks = 0_u64;
    let mut last_catchup_callbacks = 0_u64;
    let _ = status;

    while !stop.load(Ordering::Relaxed) {
        let media = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(media) => media,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        if media.generation != generation {
            generation = media.generation;
            decoder = None;
            resampler = None;
            sink.reset();
        }
        let header = match AdtsHeader::parse(&media.payload) {
            Ok(header) => header,
            Err(err) => {
                eprintln!("ADTS: {err}");
                continue;
            }
        };
        if decoder.is_none() {
            decoder = Some(build_audio_decoder(&header)?);
        }
        let raw = header.raw_payload(&media.payload);
        let mut packet = Packet::copy(raw);
        packet.set_pts(Some(media.pts_us));
        packet.set_dts(Some(media.pts_us));
        decoder
            .as_mut()
            .expect("audio")
            .send_packet(&packet)
            .context("send AAC")?;

        loop {
            match decoder.as_mut().expect("audio").receive_frame(&mut decoded) {
                Ok(()) => {
                    let key = (decoded.format(), decoded.channel_layout(), decoded.rate());
                    if resampler
                        .as_ref()
                        .map(|value| value.key != key)
                        .unwrap_or(true)
                    {
                        let layout = if sink.format().channels == 1 {
                            ChannelLayout::MONO
                        } else {
                            ChannelLayout::STEREO
                        };
                        let context = software::resampling::Context::get(
                            decoded.format(),
                            decoded.channel_layout(),
                            decoded.rate(),
                            format::Sample::F32(ffmpeg_next::format::sample::Type::Packed),
                            layout,
                            sink.format().sample_rate,
                        )
                        .context("crear resampler")?;
                        resampler = Some(Resampler {
                            key,
                            output_layout: layout,
                            context,
                        });
                    }
                    let resampler = resampler.as_mut().expect("resampler");
                    let output_samples = decoded
                        .samples()
                        .saturating_mul(sink.format().sample_rate as usize)
                        .checked_div(decoded.rate() as usize)
                        .unwrap_or(decoded.samples())
                        .saturating_add(256);
                    let mut output = frame::Audio::new(
                        format::Sample::F32(ffmpeg_next::format::sample::Type::Packed),
                        output_samples,
                        resampler.output_layout,
                    );
                    resampler
                        .context
                        .run(&decoded, &mut output)
                        .context("resample AAC")?;
                    let plane = output.plane::<f32>(0);
                    let output_channels = usize::from(output.channels().min(2));
                    let count = output
                        .samples()
                        .saturating_mul(output_channels)
                        .min(plane.len());
                    let samples = &plane[..count];
                    let chunk_pts = decoded.timestamp().unwrap_or(media.pts_us);
                    sink.push(chunk_pts, samples);
                    let (events, lost) = sink.take_events();
                    for event in events {
                        eprintln!("audio-event: {event}");
                    }
                    if lost > 0 {
                        eprintln!("audio-event: {lost} eventos perdidos (cola llena)");
                    }
                    chunks += 1;
                    samples_total += samples.len() as u64;
                    if last_report.elapsed() >= Duration::from_secs(5) {
                        let stats = sink.stats();
                        let sample_rate = sink.format().sample_rate.max(1) as f64;
                        let underrun_delta = stats.underrun_frames.saturating_sub(last_underrun);
                        let underrun_parts = [
                            stats.underrun_empty_frames,
                            stats.underrun_wait_frames,
                            stats.underrun_wsola_frames,
                        ];
                        let part_ms = |index: usize| {
                            underrun_parts[index].saturating_sub(last_underrun_parts[index]) as f64
                                * 1000.0
                                / sample_rate
                        };
                        let dropped_delta = stats.dropped_frames.saturating_sub(last_dropped);
                        let callbacks_delta = stats.callbacks.saturating_sub(last_callbacks);
                        let catchup_delta = stats
                            .catchup_callbacks
                            .saturating_sub(last_catchup_callbacks);
                        let catchup_pct = if callbacks_delta > 0 {
                            catchup_delta as f64 * 100.0 / callbacks_delta as f64
                        } else {
                            0.0
                        };
                        eprintln!(
                            "audio: chunks={chunks} samples={samples_total} queue_ms={:.0} target_ms={:.0} elastic_ms={:.0} ema_ms={:.0} err_ms={} underrun_delta_ms={:.0} (empty={:.0} wait={:.0} wsola={:.0}) dropped_delta_ms={:.0} startup_dropped_ms={:.0} dropped_total_ms={:.0} rate={:.4} catchup={} catchup_pct={:.0} device_ms={:.0} seeks={}",
                            stats.queue_ms,
                            stats.target_ms,
                            stats.elastic_ms,
                            stats.queue_ema_ms,
                            stats.last_error_us / 1000,
                            underrun_delta as f64 * 1000.0 / sample_rate,
                            part_ms(0),
                            part_ms(1),
                            part_ms(2),
                            dropped_delta as f64 * 1000.0 / sample_rate,
                            stats.startup_dropped_frames as f64 * 1000.0 / sample_rate,
                            stats.dropped_frames as f64 * 1000.0 / sample_rate,
                            stats.step,
                            stats.catchup,
                            catchup_pct,
                            stats.device_delay_ms,
                            stats.seeks
                        );
                        last_underrun = stats.underrun_frames;
                        last_underrun_parts = underrun_parts;
                        last_dropped = stats.dropped_frames;
                        last_callbacks = stats.callbacks;
                        last_catchup_callbacks = stats.catchup_callbacks;
                        last_report = Instant::now();
                    }
                }
                Err(ffmpeg_next::Error::Other { .. }) | Err(ffmpeg_next::Error::Eof) => break,
                Err(err) => return Err(err).context("receive AAC"),
            }
        }
    }
    Ok(())
}

fn build_audio_decoder(header: &AdtsHeader) -> Result<decoder::Audio> {
    let codec = decoder::find(codec::Id::AAC).context("decoder AAC no disponible")?;
    let mut context = codec::Context::new_with_codec(codec);
    context.set_extradata(Some(header.audio_specific_config()));
    context.set_time_base((1, 1_000_000));
    context.decoder().audio().context("abrir decoder AAC")
}

struct Resampler {
    key: (format::Sample, ChannelLayout, u32),
    output_layout: ChannelLayout,
    context: software::resampling::Context,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_is_immediate_after_a_working_connection() {
        assert_eq!(retry_delay(0), Duration::ZERO);
        assert_eq!(retry_delay(1), Duration::from_millis(500));
        assert_eq!(retry_delay(2), Duration::from_secs(1));
        assert_eq!(retry_delay(3), Duration::from_secs(2));
        assert_eq!(retry_delay(30), Duration::from_secs(2));
    }

    #[test]
    fn classifies_disconnect_causes() {
        let timeout = cam_core::Error::Io(std::io::Error::from(std::io::ErrorKind::WouldBlock));
        assert_eq!(disconnect_cause(&timeout), "timeout de lectura");
        let eof = cam_core::Error::Io(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        assert_eq!(disconnect_cause(&eof), "la cámara cerró la conexión");
        let protocol = cam_core::Error::Protocol("x".into());
        assert_eq!(disconnect_cause(&protocol), "protocolo");
    }
}
