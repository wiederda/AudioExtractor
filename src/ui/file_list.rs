//! Ansicht „Dateien“: Dateiliste mit Status, Auswahl und Kontextmenü.

use eframe::egui;
use egui::{Align, Layout, RichText};

use crate::app::state::{FileStatus, JobStatus, NavView};
use crate::app::AudioExtractorApp;
use crate::media::streams::format_duration;
use crate::ui;

enum FileAction {
    Select(u64),
    Remove(u64),
    Retry(u64),
    Reveal(u64),
    OpenTracks(u64),
}

pub fn show(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.heading("Dateien");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("📁 Ordner hinzufügen").clicked() {
                app.add_folder_dialog();
            }
            if ui.button("➕ Dateien hinzufügen").clicked() {
                app.add_files_dialog();
            }
        });
    });
    ui.label(
        RichText::new(
            "Videodateien per Drag & Drop oder über die Schaltflächen hinzufügen. Eine Datei auswählen, um Details zu sehen; die Spurauswahl erfolgt in der Ansicht „Audiospuren“.",
        )
        .small()
        .weak(),
    );
    ui.add_space(4.0);

    if app.files.is_empty() {
        ui::empty_state(
            ui,
            "Noch keine Dateien",
            "Füge Videodateien hinzu – per Drag & Drop, über „Dateien hinzufügen“ oder „Ordner hinzufügen“.",
        );
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            if ui.button("➕ Dateien hinzufügen").clicked() {
                app.add_files_dialog();
            }
        });
        return;
    }

    let ready = app
        .files
        .iter()
        .filter(|file| file.status == FileStatus::Ready)
        .count();
    let failed = app
        .files
        .iter()
        .filter(|file| file.status == FileStatus::Failed)
        .count();
    let missing = app
        .files
        .iter()
        .filter(|file| file.status == FileStatus::Missing)
        .count();
    let waiting = app
        .files
        .iter()
        .filter(|file| matches!(file.status, FileStatus::Queued | FileStatus::Probing))
        .count();
    let mut summary = format!("{} Datei(en) · {ready} analysiert", app.files.len());
    if waiting > 0 {
        summary.push_str(&format!(" · {waiting} in Analyse"));
    }
    if failed > 0 {
        summary.push_str(&format!(" · {failed} fehlgeschlagen"));
    }
    if missing > 0 {
        summary.push_str(&format!(" · {missing} fehlen"));
    }
    ui.label(RichText::new(summary).weak());
    ui.add_space(6.0);

    let mut actions: Vec<FileAction> = Vec::new();
    let ffmpeg_available = app.ffmpeg.environment.active.is_some();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for file in &app.files {
                let selected = app.selected_file_id == Some(file.id);
                let fill = if selected {
                    ui.visuals().selection.bg_fill.gamma_multiply(0.35)
                } else {
                    ui.visuals().faint_bg_color
                };
                let frame = egui::Frame::new()
                    .fill(fill)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(12, 8));
                let response = frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let icon = match file.status {
                            FileStatus::Queued => "⏳",
                            FileStatus::Probing => "🔍",
                            FileStatus::Ready => "✅",
                            FileStatus::Failed => "⚠",
                            FileStatus::Missing => "❓",
                        };
                        ui.label(icon);
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .selectable_label(
                                        selected,
                                        RichText::new(file.file_name()).strong(),
                                    )
                                    .clicked()
                                {
                                    actions.push(FileAction::Select(file.id));
                                }
                                if file.status == FileStatus::Ready {
                                    ui.label(
                                        RichText::new(format!(
                                            "· {} Spur(en), {} ausgewählt",
                                            file.tracks().len(),
                                            file.selected_count()
                                        ))
                                        .small(),
                                    );
                                    if let Some(media) = &file.media {
                                        ui.label(
                                            RichText::new(format!("· {}", media.container_label()))
                                                .small()
                                                .weak(),
                                        );
                                    }
                                    if let Some(duration) = file.total_duration() {
                                        ui.label(
                                            RichText::new(format!(
                                                "· {}",
                                                format_duration(duration)
                                            ))
                                            .small()
                                            .weak(),
                                        );
                                    }
                                } else {
                                    ui.label(
                                        RichText::new(format!("· {}", file.status.label()))
                                            .small()
                                            .weak(),
                                    );
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(file.path.display().to_string())
                                        .small()
                                        .weak(),
                                )
                                .truncate(),
                            );
                            match file.status {
                                FileStatus::Failed | FileStatus::Missing => {
                                    if let Some(error) = &file.error {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(error)
                                                    .small()
                                                    .color(ui.visuals().error_fg_color),
                                            )
                                            .wrap(),
                                        );
                                    }
                                }
                                FileStatus::Probing => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            RichText::new("Audiospuren werden analysiert …")
                                                .small(),
                                        );
                                    });
                                }
                                FileStatus::Queued => {
                                    if !ffmpeg_available {
                                        ui.label(
                                            RichText::new(
                                                "FFmpeg ist nicht verfügbar – die Analyse wartet.",
                                            )
                                            .small()
                                            .color(ui.visuals().warn_fg_color),
                                        );
                                    }
                                }
                                FileStatus::Ready => {}
                            }
                            // Laufenden Auftrag dieser Datei anzeigen.
                            if let Some(running) = app.jobs.iter().find(|entry| {
                                entry.job.file_id == file.id && entry.status == JobStatus::Running
                            }) {
                                let text = match running.progress.percent {
                                    Some(percent) => format!("{percent:.0} %"),
                                    None => "läuft …".to_owned(),
                                };
                                ui.add_space(2.0);
                                ui.add(
                                    egui::ProgressBar::new(running.fraction())
                                        .desired_width(ui.available_width().min(440.0))
                                        .text(text),
                                );
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button("Entfernen")
                                .on_hover_text("Datei aus der Liste entfernen (die Datei selbst bleibt erhalten)")
                                .clicked()
                            {
                                actions.push(FileAction::Remove(file.id));
                            }
                            if file.status == FileStatus::Ready
                                && ui
                                    .button("Spuren")
                                    .on_hover_text("Audiospuren dieser Datei anzeigen und auswählen")
                                    .clicked()
                            {
                                actions.push(FileAction::OpenTracks(file.id));
                            }
                            if matches!(file.status, FileStatus::Missing | FileStatus::Failed)
                                && ui.button("Erneut prüfen").clicked()
                            {
                                actions.push(FileAction::Retry(file.id));
                            }
                        });
                    });
                });
                let id = file.id;
                response.response.context_menu(|ui| {
                    if ui.button("Audiospuren anzeigen").clicked() {
                        actions.push(FileAction::OpenTracks(id));
                        ui.close();
                    }
                    if ui.button("Im Ordner anzeigen").clicked() {
                        actions.push(FileAction::Reveal(id));
                        ui.close();
                    }
                    if ui.button("Erneut analysieren").clicked() {
                        actions.push(FileAction::Retry(id));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Aus Liste entfernen").clicked() {
                        actions.push(FileAction::Remove(id));
                        ui.close();
                    }
                });
                ui.add_space(6.0);
            }
        });

    for action in actions {
        match action {
            FileAction::Select(id) => {
                if app.selected_file_id != Some(id) {
                    app.selected_file_id = Some(id);
                    app.language_filter.clear();
                }
            }
            FileAction::Remove(id) => app.request_remove_file(id),
            FileAction::Retry(id) => app.retry_file(id),
            FileAction::Reveal(id) => {
                let directory = app
                    .files
                    .iter()
                    .find(|file| file.id == id)
                    .map(|file| file.directory());
                if let Some(directory) = directory {
                    app.open_directory(&directory);
                }
            }
            FileAction::OpenTracks(id) => {
                app.selected_file_id = Some(id);
                app.language_filter.clear();
                app.active_view = NavView::Tracks;
            }
        }
    }
}
