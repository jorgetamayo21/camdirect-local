mod app;
mod audio;
mod pipeline;
mod ptz_worker;
mod settings;
mod stretch;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 540.0])
            .with_min_inner_size([480.0, 270.0]),
        ..Default::default()
    };
    eframe::run_native(
        "CamDirect Local",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
