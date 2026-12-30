//! Ansicht „Audiospuren“: Spuren der ausgewählten Datei prüfen und auswählen.

use eframe::egui;
use egui::RichText;

use crate::app::state::{FileStatus, NavView};
use crate::app::AudioExtractorApp;
use crate::media::streams::{language_name, recommended_track_index, short_language_code};
use crate::ui;

pub fn show(app: &mut AudioExtractorApp, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.heading("Audiospuren");
    ui.label(
        RichText::new(
            "Datei auswählen, Spuren prüfen und die gewünschten Audiospuren auswählen. Jede ausgewählte Spur ergibt eine eigene Ausgabedatei.",
        )
        .small()
        .weak(),
    );
    ui.add_space(6.0);

    // Dateiauswahl
    let previous = app.selected_file_id;
    let selected_label = app
        .selected_file()
        .map(|file| file.file_name())
        .unwrap_or_else(|| "Keine Datei ausgewählt".to_owned());
    ui.horizontal_wrapped(|ui| {
        ui.label("Datei:");
        egui::ComboBox::from_id_salt("ae_tracks_file")
            .selected_text(selected_label)
            .width(360.0)
            .show_ui(ui, |ui| {
                for file in &app.files {
                    let label = match file.status {
                        FileStatus::Ready => {
                            format!("{} ({} Spuren)", file.file_name(), file.tracks().len())
                        }
                        _ => format!("{} [{}]", file.file_name(), file.status.label()),
                    };
                    ui.selectable_value(&mut app.selected_file_id, Some(file.id), label);
                }
            });
    });
    if app.selected_file_id != previous {
        app.language_filter.clear();
    }

    ui.horizontal_wrapped(|ui| {
        let can_toggle = app.can_toggle_selection();
        if ui
            .add_enabled(can_toggle, egui::Button::new("Alle auswählen"))
            .clicked()
        {
            app.set_all_tracks_selected(true);
        }
        if ui
            .add_enabled(can_toggle, egui::Button::new("Keine auswählen"))
            .clicked()
        {
            app.set_all_tracks_selected(false);
        }
        let can_transfer = app.can_transfer_selection();
        if ui
            .add_enabled(
                can_transfer,
                egui::Button::new("Auswahl auf andere Dateien übertragen"),
            )
            .on_disabled_hover_text(
                "Benötigt eine ausgewählte, analysierte Datei und mindestens eine weitere analysierte Datei mit Audiospuren.",
            )
            .clicked()
        {
            app.transfer_selection_to_others();
        }
    });
    ui.add_space(6.0);

    let Some(index) = app.selected_file_index() else {
        ui::empty_state(
            ui,
            "Keine Datei ausgewählt",
            "Füge in der Ansicht „Dateien“ Videodateien hinzu oder wähle eine Datei aus.",
        );
        return;
    };
    let status = app.files[index].status;
    let file_id = app.files[index].id;

    match status {
        FileStatus::Queued => {
            let ffmpeg_missing = app.ffmpeg.environment.active.is_none();
            ui::empty_state(
                ui,
                "Analyse ausstehend",
                if ffmpeg_missing {
                    "FFmpeg ist nicht verfügbar. Bitte zuerst in der FFmpeg-Verwaltung installieren."
                } else {
                    "Die Datei wird gleich analysiert …"
                },
            );
            if ffmpeg_missing {
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    if ui.button("Zur FFmpeg-Verwaltung").clicked() {
                        app.active_view = NavView::Ffmpeg;
                    }
                });
            }
            return;
        }
        FileStatus::Probing => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Audiospuren werden analysiert …");
            });
            return;
        }
        FileStatus::Failed | FileStatus::Missing => {
            let error = app.files[index]
                .error
                .clone()
                .unwrap_or_else(|| "Die Datei konnte nicht analysiert werden.".to_owned());
            ui.colored_label(ui.visuals().error_fg_color, &error);
            ui.add_space(8.0);
            if ui.button("Erneut prüfen").clicked() {
                app.retry_file(file_id);
            }
            return;
        }
        FileStatus::Ready => {}
    }

    let (summary, recommended, languages) = {
        let file = &app.files[index];
        let summary = match &file.media {
            Some(media) => format!(
                "{} · {} · {} Spur(en), {} ausgewählt",
                media.container_label(),
                media.duration_label(),
                file.tracks().len(),
                file.selected_count()
            ),
            None => String::new(),
        };
        let mut languages: Vec<(String, String)> = Vec::new();
        for track in file.tracks() {
            let (key, label) = match track.language_code() {
                Some(code) => (
                    code.clone(),
                    format!(
                        "{} ({})",
                        language_name(&code),
                        short_language_code(&code).to_ascii_uppercase()
                    ),
                ),
                None => ("__none__".to_owned(), "Ohne Sprachangabe".to_owned()),
            };
            if !languages.iter().any(|(existing, _)| *existing == key) {
                languages.push((key, label));
            }
        }
        (summary, recommended_track_index(file.tracks()), languages)
    };
    if !app.language_filter.is_empty()
        && !languages
            .iter()
            .any(|(key, _)| *key == app.language_filter)
    {
        app.language_filter.clear();
    }
    ui.label(RichText::new(summary).weak());
    ui.add_space(4.0);

    // Empfehlung für die deutsche Spur (ohne andere Spuren auszuschließen).
    if let Some(recommended_index) = recommended {
        let recommended_track = app.files[index]
            .tracks()
            .iter()
            .find(|track| track.index == recommended_index)
            .cloned();
        if let Some(track) = recommended_track {
            let mut choose_recommended = false;
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "⭐ Empfohlen: Spur {} – Deutsch ({})",
                                track.ordinal + 1,
                                track.codec
                            ))
                            .strong(),
                        );
                        ui.label(
                            RichText::new(
                                "Alle Spuren bleiben standardmäßig ausgewählt; die Empfehlung schließt keine Spur aus.",
                            )
                            .small()
                            .weak(),
                        );
                        if ui.button("Nur empfohlene Spur auswählen").clicked() {
                            choose_recommended = true;
                        }
                    });
                });
            if choose_recommended {
                app.select_recommended_only();
            }
        }
    }

    // Sprachfilter
    ui.horizontal_wrapped(|ui| {
        ui.label("Sprachfilter:");
        let current_label = if app.language_filter.is_empty() {
            "Alle Sprachen".to_owned()
        } else {
            languages
                .iter()
                .find(|(key, _)| *key == app.language_filter)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| "Alle Sprachen".to_owned())
        };
        egui::ComboBox::from_id_salt("ae_language_filter")
            .selected_text(current_label)
            .width(230.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut app.language_filter, String::new(), "Alle Sprachen");
                for (key, label) in &languages {
                    ui.selectable_value(&mut app.language_filter, key.clone(), label.clone());
                }
            });
        if !app.language_filter.is_empty() && ui.button("Filter zurücksetzen").clicked() {
            app.language_filter.clear();
        }
    });
    ui.add_space(6.0);

    // Spurentabelle
    let filter = app.language_filter.clone();
    let mut changed = false;
    let mut visible_tracks = 0usize;
    {
        let file = &mut app.files[index];
        let tracks = file.tracks_mut();
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("ae_track_grid")
                    .num_columns(9)
                    .striped(true)
                    .spacing([16.0, 8.0])
                    .show(ui, |ui| {
                        for header in [
                            "",
                            "Spur",
                            "Sprache",
                            "Codec",
                            "Kanäle",
                            "Abtastrate",
                            "Dauer",
                            "Bitrate",
                            "Metadaten",
                        ] {
                            ui.strong(header);
                        }
                        ui.end_row();
                        for track in tracks.iter_mut() {
                            let key = track
                                .language_code()
                                .unwrap_or_else(|| "__none__".to_owned());
                            if !filter.is_empty() && key != filter {
                                continue;
                            }
                            visible_tracks += 1;
                            if ui.checkbox(&mut track.selected, "").changed() {
                                changed = true;
                            }
                            ui.horizontal(|ui| {
                                ui.label(format!("{}", track.ordinal + 1));
                                if let Some(title) = track
                                    .title
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|title| !title.is_empty())
                                {
                                    ui.label(RichText::new(title).weak());
                                }
                                if recommended == Some(track.index) {
                                    ui.label(
                                        RichText::new("⭐ Empfohlen")
                                            .small()
                                            .color(ui.visuals().hyperlink_color),
                                    );
                                }
                            });
                            ui.label(track.language_label());
                            let codec = match track.profile.as_deref() {
                                Some(profile) if !profile.trim().is_empty() => {
                                    format!("{} ({})", track.codec, profile)
                                }
                                _ => track.codec.clone(),
                            };
                            ui.label(codec);
                            ui.label(track.channels_label());
                            ui.label(track.sample_rate_label());
                            ui.label(track.duration_label());
                            ui.label(track.bitrate_label());
                            ui.add(egui::Label::new(track.metadata_summary()).truncate());
                            ui.end_row();
                        }
                    });
            });
    }
    if changed {
        app.mark_session_dirty();
    }
    if visible_tracks == 0 {
        ui.label("Für den gewählten Sprachfilter sind keine Spuren vorhanden.");
    } else {
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Hinweis: Änderungen an der Auswahl werden automatisch in der Sitzung gespeichert. „Auswahl auf andere Dateien übertragen“ gleicht zuerst über die Sprache und ersatzweise über die Spurnummer ab.",
            )
            .small()
            .weak(),
        );
    }
}
