use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use cam_core::config::CameraConfig;
use eframe::egui;

use crate::audio::AudioOutput;
use crate::pipeline::{Pipeline, VideoFrame};

pub struct App {
    pipeline: Option<Pipeline>,
    audio: Option<AudioOutput>,
    queue: VecDeque<VideoFrame>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
    note: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        if let Err(err) = ffmpeg_next::init() {
            eprintln!("ffmpeg: {err}");
        }
        let env_path = std::env::var("CAM_ENV")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                PathBuf::from(home).join(".config/wifi_cam.env")
            });

        let (audio, note) = match AudioOutput::new() {
            Ok(audio) => {
                let format = audio.sink.format();
                (
                    Some(audio),
                    Some(format!(
                        "audio {} Hz {} ch",
                        format.sample_rate, format.channels
                    )),
                )
            }
            Err(err) => {
                eprintln!("audio: {err}");
                (None, Some(format!("audio no disponible: {err}")))
            }
        };

        let (pipeline, error) = match CameraConfig::from_env_file(&env_path) {
            Ok(config) => {
                let sink = audio.as_ref().map(|value| value.sink.clone());
                (Some(Pipeline::start(config, sink)), None)
            }
            Err(err) => (None, Some(format!("config: {err}"))),
        };

        Self {
            pipeline,
            audio,
            queue: VecDeque::new(),
            texture: None,
            error,
            note,
        }
    }

    fn status(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        if let Some(pipeline) = &self.pipeline {
            return pipeline
                .status
                .lock()
                .map(|value| value.clone())
                .unwrap_or_else(|_| "estado desconocido".to_string());
        }
        "iniciando".to_string()
    }

    fn pump(&mut self, ctx: &egui::Context) {
        let mut incoming = Vec::new();
        if let Some(pipeline) = &self.pipeline {
            while let Ok(frame) = pipeline.video_rx.try_recv() {
                incoming.push(frame);
            }
        }
        for frame in incoming {
            self.queue.push_back(frame);
            while self.queue.len() > 24 {
                self.queue.pop_front();
            }
        }

        let target = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sink.clock().pts_us());
        if let Some(target) = target {
            while self
                .queue
                .front()
                .map(|frame| frame.pts_us.saturating_add(200_000) < target)
                .unwrap_or(false)
            {
                self.queue.pop_front();
            }
            let index = self
                .queue
                .iter()
                .rposition(|frame| frame.pts_us <= target.saturating_add(80_000));
            if let Some(frame) = index.and_then(|index| self.queue.remove(index)) {
                self.set_frame(ctx, frame);
            }
        } else if let Some(frame) = self.queue.pop_back() {
            self.queue.clear();
            self.set_frame(ctx, frame);
        }
    }

    fn set_frame(&mut self, ctx: &egui::Context, frame: VideoFrame) {
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.rgba,
        );
        match &mut self.texture {
            Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.texture =
                    Some(ctx.load_texture("camera", image, egui::TextureOptions::LINEAR));
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(16));
        self.pump(&ctx);

        egui::Frame::default()
            .fill(egui::Color32::BLACK)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("CamDirect Local").strong());
                    ui.separator();
                    ui.label(self.status());
                    if let Some(note) = &self.note {
                        ui.separator();
                        ui.label(note);
                    }
                });

                let available = ui.available_size();
                if let Some(texture) = &self.texture {
                    let size = fit_size(available, 16.0 / 9.0);
                    ui.centered_and_justified(|ui| {
                        ui.add(egui::Image::new((texture.id(), size)));
                    });
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(if self.error.is_some() {
                            "Error de configuración"
                        } else {
                            "Conectando..."
                        });
                    });
                }
            });
    }
}

fn fit_size(available: egui::Vec2, aspect: f32) -> egui::Vec2 {
    let mut width = available.x.max(1.0);
    let mut height = width / aspect;
    if height > available.y.max(1.0) {
        height = available.y.max(1.0);
        width = height * aspect;
    }
    egui::vec2(width.max(1.0), height.max(1.0))
}
