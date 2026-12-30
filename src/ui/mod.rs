//! Oberfläche der Anwendung (egui/eframe).

use eframe::egui;
pub mod audio_tracks;
pub mod file_list;
pub mod main_window;
pub mod progress;
pub mod settings;

/// Einheitliches modales Fenster mit abgedunkeltem Hintergrund.
pub(crate) fn modal(id: &str, _ctx: &egui::Context) -> egui::Modal {
    egui::Modal::new(egui::Id::unique(id)).backdrop_color(egui::Color32::from_black_alpha(150))
}

/// Kurzer Hinweistext, der in leeren Ansichten mittig angezeigt wird.
pub(crate) fn empty_state(ui: &mut egui::Ui, title: &str, text: &str) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        ui.heading(title);
        ui.add_space(6.0);
        ui.label(egui::RichText::new(text).weak());
    });
}

