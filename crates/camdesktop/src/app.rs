use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use cam_core::Axis;
use eframe::egui;

use crate::audio::{self, AudioOutput};
use crate::pipeline::{Pipeline, VideoFrame};
use crate::ptz_worker::{Command, PtzWorker};
use crate::settings::{AppConfig, config_exists};

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoldSource {
    Pointer,
    Keyboard,
}

fn key_for_axis(axis: Axis) -> egui::Key {
    match axis {
        Axis::Up => egui::Key::ArrowUp,
        Axis::Down => egui::Key::ArrowDown,
        Axis::Left => egui::Key::ArrowLeft,
        Axis::Right => egui::Key::ArrowRight,
    }
}

pub struct App {
    config: Option<AppConfig>,
    draft: AppConfig,
    settings_open: bool,
    settings_error: Option<String>,
    audio_devices: Vec<String>,
    audio: Option<AudioOutput>,
    pipeline: Option<Pipeline>,
    ptz: Option<PtzWorker>,
    queue: VecDeque<VideoFrame>,
    texture: Option<egui::TextureHandle>,
    generation: u64,
    note: Option<String>,
    ptz_speed: u8,
    held_axis: Option<Axis>,
    held_refresh: Option<std::time::Instant>,
    held_source: Option<HoldSource>,
    last_display_age_ms: u128,
    last_av_skew_ms: i64,
    displayed_frames: u64,
    last_display_report: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        if let Err(err) = ffmpeg_next::init() {
            eprintln!("ffmpeg: {err}");
        }

        let audio_devices = audio::output_devices();
        let (loaded, load_error) = match AppConfig::load() {
            Ok(config) => (config, None),
            Err(err) => (None, Some(err.to_string())),
        };
        let settings_open = !config_exists() || loaded.is_none();
        let draft = loaded.clone().unwrap_or_else(AppConfig::default_value);

        let mut app = Self {
            config: None,
            draft,
            settings_open,
            settings_error: load_error,
            audio_devices,
            audio: None,
            pipeline: None,
            ptz: None,
            queue: VecDeque::new(),
            texture: None,
            generation: 0,
            note: None,
            ptz_speed: 20,
            held_axis: None,
            held_refresh: None,
            held_source: None,
            last_display_age_ms: 0,
            last_av_skew_ms: 0,
            displayed_frames: 0,
            last_display_report: Instant::now(),
        };
        if let Some(config) = loaded {
            app.start_runtime(config);
        }
        app
    }

    fn start_runtime(&mut self, config: AppConfig) {
        self.held_axis = None;
        self.held_refresh = None;
        self.held_source = None;
        self.pipeline = None;
        self.ptz = None;
        self.audio = None;
        self.queue.clear();
        self.texture = None;
        self.generation = 0;
        self.last_display_age_ms = 0;
        self.last_av_skew_ms = 0;
        self.displayed_frames = 0;
        self.last_display_report = Instant::now();

        let (audio, note) = if config.audio_enabled {
            match AudioOutput::new(config.audio_device.as_deref()) {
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
            }
        } else {
            (None, Some("audio deshabilitado".to_string()))
        };

        let sink = audio.as_ref().map(|value| value.sink.clone());
        self.pipeline = Some(Pipeline::start(config.camera.clone(), sink));
        self.ptz = Some(PtzWorker::new(&config.camera));
        self.ptz_speed = config.ptz_speed;
        self.audio = audio;
        self.note = note;
        self.config = Some(config);
        self.settings_error = None;
    }

    fn status(&self) -> String {
        if self.config.is_none() {
            return "sin configuración".to_string();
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

    fn open_settings(&mut self) {
        self.stop_motion();
        self.draft = self.config.clone().unwrap_or_else(AppConfig::default_value);
        self.audio_devices = audio::output_devices();
        self.settings_error = None;
        self.settings_open = true;
    }

    fn save_settings(&mut self) {
        let config = self.draft.clone();
        if let Err(err) = config.validate() {
            self.settings_error = Some(err.to_string());
            return;
        }
        if let Err(err) = config.save() {
            self.settings_error = Some(err.to_string());
            return;
        }
        self.start_runtime(config);
        self.settings_open = false;
    }

    fn toggle_stream(&mut self) {
        let Some(mut config) = self.config.clone() else {
            return;
        };
        config.camera.stream = if config.camera.stream == 11 { 12 } else { 11 };
        if let Err(err) = config.save() {
            self.settings_error = Some(err.to_string());
        } else {
            self.start_runtime(config);
        }
    }

    fn send_ptz(&self, command: Command) {
        if let Some(ptz) = &self.ptz {
            ptz.send(command);
        }
    }

    fn stop_motion(&mut self) {
        if self.held_axis.is_some() {
            self.send_ptz(Command::Stop(self.ptz_speed));
            self.held_axis = None;
            self.held_refresh = None;
            self.held_source = None;
        }
    }

    fn pump(&mut self, ctx: &egui::Context) {
        let mut incoming = Vec::new();
        let mut fallback = false;
        if let Some(pipeline) = &self.pipeline {
            let generation = pipeline.generation.load(Ordering::Relaxed);
            if generation != self.generation {
                // El audio lo resetea el hilo de audio al recibir el primer
                // paquete de la nueva generación, en orden con los datos. Un
                // reset desde aquí depende del repintado de la UI y puede
                // vaciar la cola con el audio nuevo ya sonando.
                self.generation = generation;
                self.queue.clear();
            }
            while pipeline.fallback_rx.try_recv().is_ok() {
                fallback = true;
            }
            while let Ok(frame) = pipeline.video_rx.try_recv() {
                incoming.push(frame);
            }
        }
        if fallback
            && let Some(mut config) = self.config.clone()
            && config.camera.stream == 11
        {
            config.camera.stream = 12;
            self.start_runtime(config);
            self.note = Some("Principal inestable: usando Substream".to_string());
            return;
        }
        for frame in incoming {
            self.queue.push_back(frame);
            while self.queue.len() > 24 {
                self.queue.pop_front();
            }
        }

        let audio_target = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sink.audible_pts_us(Instant::now()));
        if let Some(target) = audio_target {
            while self
                .queue
                .front()
                .is_some_and(|frame| frame.pts_us.saturating_add(500_000) < target)
            {
                self.queue.pop_front();
            }
            let index = self
                .queue
                .iter()
                .rposition(|frame| frame.pts_us <= target.saturating_add(20_000));
            if let Some(frame) = index.and_then(|index| {
                let frame = self.queue.remove(index)?;
                self.queue.drain(..index);
                Some(frame)
            }) {
                self.last_av_skew_ms = frame.pts_us.saturating_sub(target) / 1000;
                self.last_display_age_ms = frame.received_at.elapsed().as_millis();
                self.displayed_frames = self.displayed_frames.saturating_add(1);
                self.set_frame(ctx, frame);
            }
        } else if let Some(frame) = self.queue.pop_back() {
            self.queue.clear();
            self.last_av_skew_ms = 0;
            self.last_display_age_ms = frame.received_at.elapsed().as_millis();
            self.displayed_frames = self.displayed_frames.saturating_add(1);
            self.set_frame(ctx, frame);
        }

        if self.last_display_report.elapsed() >= Duration::from_secs(5) {
            let seconds = self.last_display_report.elapsed().as_secs_f64();
            eprintln!(
                "display: fps={:.1} age_ms={} queue={} av_skew_ms={}",
                self.displayed_frames as f64 / seconds.max(0.001),
                self.last_display_age_ms,
                self.queue.len(),
                self.last_av_skew_ms
            );
            self.displayed_frames = 0;
            self.last_display_report = Instant::now();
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

    fn video_area(&mut self, ui: &mut egui::Ui) {
        if let Some(texture) = &self.texture {
            let size = fit_size(ui.available_size(), 16.0 / 9.0);
            ui.centered_and_justified(|ui| {
                ui.add(egui::Image::new((texture.id(), size)));
            });
        } else {
            let message = if self.config.is_some() {
                "Conectando..."
            } else {
                "Configurá la cámara en Ajustes"
            };
            ui.centered_and_justified(|ui| {
                ui.label(message);
            });
        }
    }

    fn axis_button(&mut self, ui: &mut egui::Ui, label: &str, axis: Axis) {
        let response = ui.add(
            egui::Button::new(label)
                .min_size(egui::vec2(40.0, 32.0))
                .sense(egui::Sense::click_and_drag()),
        );
        if response.is_pointer_button_down_on() && self.held_axis.is_none() {
            self.send_ptz(Command::Start(axis, self.ptz_speed));
            self.held_axis = Some(axis);
            self.held_refresh = Some(std::time::Instant::now());
            self.held_source = Some(HoldSource::Pointer);
        }
    }

    fn ptz_ui(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.heading("PTZ");
            ui.add_space(4.0);
            if self.held_axis.is_none() && !self.settings_open && ui.input(|input| input.focused) {
                for axis in [Axis::Up, Axis::Down, Axis::Left, Axis::Right] {
                    let key = key_for_axis(axis);
                    if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key)) {
                        self.send_ptz(Command::Start(axis, self.ptz_speed));
                        self.held_axis = Some(axis);
                        self.held_refresh = Some(std::time::Instant::now());
                        self.held_source = Some(HoldSource::Keyboard);
                        break;
                    }
                }
            }
            ui.vertical_centered(|ui| {
                egui::Grid::new("ptz_cross")
                    .spacing([4.0, 4.0])
                    .show(ui, |ui| {
                        ui.allocate_space(egui::vec2(40.0, 34.0));
                        self.axis_button(ui, "↑", Axis::Up);
                        ui.allocate_space(egui::vec2(40.0, 34.0));
                        ui.end_row();

                        self.axis_button(ui, "←", Axis::Left);
                        let stop = ui
                            .add(egui::Button::new("■").min_size(egui::vec2(40.0, 34.0)))
                            .on_hover_text("Detener movimiento PTZ (no corta el vídeo)");
                        if stop.clicked() {
                            self.stop_motion();
                            self.send_ptz(Command::Stop(self.ptz_speed));
                        }
                        self.axis_button(ui, "→", Axis::Right);
                        ui.end_row();

                        ui.allocate_space(egui::vec2(40.0, 34.0));
                        self.axis_button(ui, "↓", Axis::Down);
                        ui.allocate_space(egui::vec2(40.0, 34.0));
                        ui.end_row();
                    });
            });
            ui.label(
                egui::RichText::new(
                    "Mantené una flecha o usá el teclado (↑↓←→); al soltar se detiene.",
                )
                .small(),
            );

            if ui
                .add_sized(
                    [ui.available_width(), 28.0],
                    egui::Button::new("Giro continuo"),
                )
                .on_hover_text("Giro horizontal continuo; se detiene con ■")
                .clicked()
            {
                self.send_ptz(Command::Auto(self.ptz_speed));
            }
            ui.add(
                egui::Slider::new(&mut self.ptz_speed, 1..=63)
                    .text("Velocidad")
                    .clamping(egui::SliderClamping::Always),
            );

            if let Some(axis) = self.held_axis {
                let still_held = match self.held_source {
                    Some(HoldSource::Pointer) => ui.input(|input| input.pointer.primary_down()),
                    Some(HoldSource::Keyboard) => {
                        !self.settings_open
                            && !ui.ctx().egui_wants_keyboard_input()
                            && ui.input(|input| input.focused && input.key_down(key_for_axis(axis)))
                    }
                    None => false,
                };
                if still_held {
                    let now = std::time::Instant::now();
                    let refresh = self.held_refresh.unwrap_or(now);
                    if now.duration_since(refresh) >= Duration::from_millis(700) {
                        self.send_ptz(Command::Start(axis, self.ptz_speed));
                        self.held_refresh = Some(now);
                    }
                } else {
                    self.send_ptz(Command::Stop(self.ptz_speed));
                    self.held_axis = None;
                    self.held_refresh = None;
                    self.held_source = None;
                }
            }

            ui.separator();
            ui.label("Presets");
            let presets = self
                .config
                .as_ref()
                .map(|config| config.presets.clone())
                .unwrap_or_default();
            if presets.is_empty() {
                ui.label("Sin presets");
            }
            for preset in presets {
                ui.horizontal(|ui| {
                    let label = format!("{} {}", preset.number, preset.label);
                    ui.label(label);
                    if ui.small_button("Ir").clicked() {
                        self.send_ptz(Command::Goto(preset.number));
                    }
                    if ui.small_button("Set").clicked() {
                        self.send_ptz(Command::Set(preset.number));
                    }
                    if ui.small_button("Borrar").clicked() {
                        self.send_ptz(Command::Clear(preset.number));
                    }
                });
            }

            if let Some(error) = self.ptz.as_ref().and_then(|ptz| ptz.error()) {
                ui.colored_label(egui::Color32::from_rgb(240, 100, 100), error);
            }
        });
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Ajustes")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("camera_settings")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("IP");
                        ui.text_edit_singleline(&mut self.draft.camera.host);
                        ui.end_row();

                        ui.label("Puerto");
                        ui.add(egui::DragValue::new(&mut self.draft.camera.port).range(1..=65535));
                        ui.end_row();

                        ui.label("Usuario");
                        ui.text_edit_singleline(&mut self.draft.camera.username);
                        ui.end_row();

                        ui.label("Contraseña");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.draft.camera.password)
                                .password(true),
                        );
                        ui.end_row();

                        ui.label("Stream");
                        egui::ComboBox::from_id_salt("stream")
                            .selected_text(if self.draft.camera.stream == 11 {
                                "Principal 1280x720"
                            } else {
                                "Substream 640x360"
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.draft.camera.stream,
                                    12,
                                    "Substream 640x360",
                                );
                                ui.selectable_value(
                                    &mut self.draft.camera.stream,
                                    11,
                                    "Principal 1280x720",
                                );
                            });
                        ui.end_row();

                        ui.label("Audio");
                        ui.checkbox(&mut self.draft.audio_enabled, "Habilitado");
                        ui.end_row();

                        ui.label("Dispositivo");
                        let selected = self
                            .draft
                            .audio_device
                            .clone()
                            .unwrap_or_else(|| "Predeterminado".to_string());
                        egui::ComboBox::from_id_salt("audio_device")
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.draft.audio_device,
                                    None,
                                    "Predeterminado",
                                );
                                for device in self.audio_devices.clone() {
                                    ui.selectable_value(
                                        &mut self.draft.audio_device,
                                        Some(device.clone()),
                                        device,
                                    );
                                }
                            });
                        ui.end_row();

                        ui.label("Velocidad PTZ");
                        ui.add(egui::Slider::new(&mut self.draft.ptz_speed, 1..=63));
                        ui.end_row();
                    });

                ui.separator();
                ui.label("Presets");
                let mut remove = None;
                for (index, preset) in self.draft.presets.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut preset.number).range(1..=255));
                        ui.text_edit_singleline(&mut preset.label);
                        if ui.small_button("×").clicked() {
                            remove = Some(index);
                        }
                    });
                }
                if let Some(index) = remove {
                    self.draft.presets.remove(index);
                }
                if ui.button("Agregar preset").clicked() {
                    let next = (1..=255).find(|number| {
                        !self
                            .draft
                            .presets
                            .iter()
                            .any(|preset| preset.number == *number)
                    });
                    if let Some(number) = next {
                        self.draft.presets.push(crate::settings::Preset {
                            number,
                            label: format!("Preset {number}"),
                        });
                    }
                }

                if let Some(error) = &self.settings_error {
                    ui.colored_label(egui::Color32::from_rgb(240, 100, 100), error);
                }
                ui.horizontal(|ui| {
                    if ui.button("Guardar").clicked() {
                        self.save_settings();
                    }
                    if ui.button("Cancelar").clicked() {
                        self.stop_motion();
                        self.settings_open = false;
                        self.settings_error = None;
                    }
                });
            });
        if !open {
            self.stop_motion();
            self.settings_open = false;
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
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Ajustes").clicked() {
                            self.open_settings();
                        }
                        let label = self
                            .config
                            .as_ref()
                            .map(|config| {
                                if config.camera.stream == 11 {
                                    "Principal 720p"
                                } else {
                                    "Substream 360p"
                                }
                            })
                            .unwrap_or("—");
                        if ui.button(label).clicked() {
                            self.toggle_stream();
                        }
                    });
                });
                ui.add_space(6.0);

                let available = ui.available_size();
                let side_width = 250.0_f32.min((available.x * 0.45).max(180.0));
                let video_width = (available.x - side_width - 12.0).max(120.0);
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(video_width, available.y),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            self.video_area(ui);
                        },
                    );
                    ui.separator();
                    ui.allocate_ui_with_layout(
                        egui::vec2(side_width, available.y),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    self.ptz_ui(ui);
                                });
                        },
                    );
                });
            });

        self.settings_window(&ctx);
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
