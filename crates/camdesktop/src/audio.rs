use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};

const UNSET_PTS: i64 = i64::MIN;

#[derive(Debug, Clone, Copy)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug)]
pub struct AudioClock {
    base_pts_us: AtomicI64,
    played_frames: AtomicU64,
    sample_rate: u32,
}

impl AudioClock {
    fn new(sample_rate: u32) -> Self {
        Self {
            base_pts_us: AtomicI64::new(UNSET_PTS),
            played_frames: AtomicU64::new(0),
            sample_rate,
        }
    }

    pub fn mark_start(&self, pts_us: i64) {
        let _ = self.base_pts_us.compare_exchange(
            UNSET_PTS,
            pts_us,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }

    fn add_frames(&self, frames: u64) {
        self.played_frames.fetch_add(frames, Ordering::Relaxed);
    }

    fn reset(&self) {
        self.base_pts_us.store(UNSET_PTS, Ordering::Relaxed);
        self.played_frames.store(0, Ordering::Relaxed);
    }

    pub fn pts_us(&self) -> Option<i64> {
        let base = self.base_pts_us.load(Ordering::Relaxed);
        if base == UNSET_PTS {
            return None;
        }
        let played = self.played_frames.load(Ordering::Relaxed);
        let offset = played
            .saturating_mul(1_000_000)
            .checked_div(u64::from(self.sample_rate))
            .unwrap_or(0);
        Some(base.saturating_add(offset as i64))
    }
}

#[derive(Clone)]
pub struct AudioSink {
    buffer: Arc<Mutex<VecDeque<f32>>>,
    clock: Arc<AudioClock>,
    format: AudioFormat,
    max_samples: usize,
}

impl AudioSink {
    pub fn format(&self) -> AudioFormat {
        self.format
    }

    pub fn clock(&self) -> Arc<AudioClock> {
        Arc::clone(&self.clock)
    }

    pub fn mark_start(&self, pts_us: i64) {
        self.clock.mark_start(pts_us);
    }

    pub fn reset(&self) {
        let mut buffer = self.buffer.lock().unwrap_or_else(|err| err.into_inner());
        buffer.clear();
        self.clock.reset();
    }

    pub fn resync(&self, pts_us: i64) {
        let mut buffer = self.buffer.lock().unwrap_or_else(|err| err.into_inner());
        buffer.clear();
        self.clock.reset();
        self.clock.mark_start(pts_us);
    }

    pub fn push(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let mut buffer = self.buffer.lock().unwrap_or_else(|err| err.into_inner());
        if samples.len() >= self.max_samples {
            buffer.clear();
            buffer.extend(samples[samples.len() - self.max_samples..].iter().copied());
            return;
        }
        let overflow = buffer
            .len()
            .saturating_add(samples.len())
            .saturating_sub(self.max_samples);
        if overflow > 0 {
            buffer.drain(..overflow);
        }
        buffer.extend(samples.iter().copied());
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
        let max_samples = (sample_rate as usize * usize::from(channels) / 2).max(1);
        let buffer = Arc::new(Mutex::new(VecDeque::with_capacity(max_samples)));
        let clock = Arc::new(AudioClock::new(sample_rate));
        let sink = AudioSink {
            buffer: Arc::clone(&buffer),
            clock: Arc::clone(&clock),
            format: AudioFormat {
                sample_rate,
                channels,
            },
            max_samples,
        };
        let error_callback = |err| eprintln!("audio: {err}");
        let stream = match sample_format {
            SampleFormat::F32 => {
                let buffer = Arc::clone(&buffer);
                let clock = Arc::clone(&clock);
                device.build_output_stream(
                    &config,
                    move |data: &mut [f32], _| fill_f32(data, &buffer, &clock, channels),
                    error_callback,
                    None,
                )?
            }
            SampleFormat::I16 => {
                let buffer = Arc::clone(&buffer);
                let clock = Arc::clone(&clock);
                device.build_output_stream(
                    &config,
                    move |data: &mut [i16], _| fill_i16(data, &buffer, &clock, channels),
                    error_callback,
                    None,
                )?
            }
            SampleFormat::U16 => {
                let buffer = Arc::clone(&buffer);
                let clock = Arc::clone(&clock);
                device.build_output_stream(
                    &config,
                    move |data: &mut [u16], _| fill_u16(data, &buffer, &clock, channels),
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

pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    match host.output_devices() {
        Ok(devices) => devices.filter_map(|device| device.name().ok()).collect(),
        Err(_) => Vec::new(),
    }
}

fn take_samples(
    data_len: usize,
    buffer: &Mutex<VecDeque<f32>>,
    clock: &AudioClock,
    channels: u16,
) -> (Vec<f32>, usize) {
    let mut queue = buffer.lock().unwrap_or_else(|err| err.into_inner());
    let count = data_len.min(queue.len());
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        samples.push(queue.pop_front().unwrap_or(0.0));
    }
    clock.add_frames((count / usize::from(channels).max(1)) as u64);
    (samples, count)
}

fn fill_f32(data: &mut [f32], buffer: &Mutex<VecDeque<f32>>, clock: &AudioClock, channels: u16) {
    let (samples, count) = take_samples(data.len(), buffer, clock, channels);
    data[..count].copy_from_slice(&samples);
    for sample in &mut data[count..] {
        *sample = 0.0;
    }
}

fn fill_i16(data: &mut [i16], buffer: &Mutex<VecDeque<f32>>, clock: &AudioClock, channels: u16) {
    let (samples, count) = take_samples(data.len(), buffer, clock, channels);
    for (target, sample) in data.iter_mut().zip(samples.iter()) {
        *target = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
    }
    for sample in &mut data[count..] {
        *sample = 0;
    }
}

fn fill_u16(data: &mut [u16], buffer: &Mutex<VecDeque<f32>>, clock: &AudioClock, channels: u16) {
    let (samples, count) = take_samples(data.len(), buffer, clock, channels);
    for (target, sample) in data.iter_mut().zip(samples.iter()) {
        let value = sample.clamp(-1.0, 1.0) * 0.5 + 0.5;
        *target = (value * f32::from(u16::MAX)) as u16;
    }
    for sample in &mut data[count..] {
        *sample = u16::MAX / 2;
    }
}
